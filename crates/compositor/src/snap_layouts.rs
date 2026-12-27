//! Menú flotante Snap Layouts estilo Windows 11 al pasar el cursor sobre el botón de maximizar.
//!
//! Mantiene intacto el ajuste por arrastre a bordes de pantalla y añade un popover translúcido
//! con las 6 plantillas de distribución de Windows 11 al hacer hover sobre el botón de maximizar
//! (tanto en barras SSD como en controles semáforo CSD compatibles).

use std::f64::consts::FRAC_PI_2;
use std::time::{Duration, Instant};

use cairo::{Context, Format, ImageSurface, LinearGradient, Operator};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
        },
    },
    desktop::{Space, Window},
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Physical, Point, Rectangle, Size},
    wayland::seat::WaylandFocus,
};

use malus_de_common::popup_arrow::{half_base, outline_on_side, Side};

use crate::cc_glass::{Glass, MenuGlass};
use crate::state::{
    is_browser_window, is_gnome_window, window_uses_ssd, SnapMode, ARROW_OUTLINE_POINTS,
};

/// Retardo de reposo sobre el botón de maximizar antes de abrir el menú: un segundo, para que no
/// aparezca al pasar el cursor de camino a maximizar o cerrar la ventana.
pub const HOVER_OPEN_DELAY: Duration = Duration::from_millis(1000);

/// Margen de gracia antes de cerrar al salir del botón y del menú flotante.
pub const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(260);

/// Duración de la animación de entrada del menú flotante.
pub const OPEN_ANIM_DURATION: Duration = Duration::from_millis(140);

const SQUIRCLE_EXPONENT: f64 = 4.2;
const SQUIRCLE_SEGMENTS: usize = 24;
pub const POPUP_CORNER_RADIUS: f64 = 22.0;

/// Dimensiones de la cola curva estilo macOS Tahoe: las mismas de los menús contextuales del Dock
/// (`CONTEXT_MENU_TAIL_W/H` en `dock/src/main.rs`) y de la flecha de los menús de Branches.
pub const POPUP_TAIL_WIDTH: f64 = 28.0;
pub const POPUP_TAIL_HEIGHT: f64 = 11.0;
pub const POPUP_TAIL_SLOT: f64 = 11.0;
/// Redondeo de la punta de la cola (el mismo del Dock y de Branches).
const TAIL_TIP_ROUNDNESS: f64 = 2.4;
const POPUP_ANCHOR_GAP: i32 = 4;

const POPUP_PADDING: f64 = 14.0;
const CARD_WIDTH: f64 = 82.0;
const CARD_HEIGHT: f64 = 54.0;
const CARD_GAP: f64 = 10.0;
const ZONE_GAP: f64 = 3.5;
const ZONE_RADIUS: f64 = 4.5;

const SSD_MAX_HALF_W: f64 = 10.0;
const SSD_MAX_HALF_H: f64 = 11.0;
/// Zona de hover del botón verde en ventanas CSD de GNOME (libadwaita).
const CSD_MAX_MIN_X: f64 = 59.0;
const CSD_MAX_MAX_X: f64 = 84.0;
/// (Los `+ 6` de las anclas: el botón verde se corrió 6 px al separar los botones 23 px.)
/// Ancla del globo en ventanas GNOME con semáforo a la izquierda: original (62, 15),
/// ajuste manual de 5 px hacia abajo.
const GNOME_LEFT_ANCHOR_X: i32 = 62 + 6;
const GNOME_LEFT_ANCHOR_Y: i32 = 15 + 5;
/// Desplazamiento manual sólo del globo (la cola sigue en el ancla) para TODAS las ventanas CSD
/// con semáforo a la izquierda (Branches, Ajustes, Terminal, Firefox…): negativo = izquierda.
const LEFT_CSD_BUBBLE_DX: i32 = -5;
/// Desplazamiento del delta (ancla) para esas mismas ventanas, salvo VS Code/Antigravity, que usan
/// `VSCODE_ANCHOR_EXTRA_DX`. Mover el ancla arrastra también el globo, así que el globo queda en
/// `LEFT_CSD_ANCHOR_DX + LEFT_CSD_BUBBLE_DX` respecto a su posición centrada.
const LEFT_CSD_ANCHOR_DX: i32 = -5;
/// Corrección extra sólo para VS Code y Antigravity (barra de título más delgada): positivo = derecha.
const VSCODE_BUBBLE_EXTRA_DX: i32 = 4;
/// Corrección del ancla (flecha + globo juntos) sólo para VS Code y Antigravity: positivo = derecha.
const VSCODE_ANCHOR_EXTRA_DX: i32 = 3;
/// Corrección del ancla (delta + globo) sólo para Brave: positivo = derecha.
const BRAVE_ANCHOR_EXTRA_DX: i32 = 17;
/// Corrección vertical del globo (y su delta) sólo para Firefox: negativo = arriba.
const FIREFOX_ANCHOR_EXTRA_DY: i32 = -5;
/// Corrección horizontal del globo (y su delta) sólo para Firefox: negativo = izquierda.
const FIREFOX_ANCHOR_EXTRA_DX: i32 = -2;
/// Ancla del globo en CSD no-GNOME (Brave, Branches…): coordenadas originales (56, 13)
/// con ajuste manual de 5 px a la izquierda y 3 px hacia abajo.
const CSD_OTHER_ANCHOR_X: i32 = 56 - 5 + 6;
const CSD_OTHER_ANCHOR_Y: i32 = 13 + 3;
/// Navegadores Chromium/Brave con CSD propia: sus botones no siguen la métrica GTK, así que
/// tienen zona de hover y ancla propias. AJUSTE MANUAL: medir con el log `[snap-calib]`
/// (`RUST_LOG=malus_de_compositor=trace`).
const BROWSER_MAX_MIN_X: f64 = 59.0;
const BROWSER_MAX_MAX_X: f64 = 84.0;
const BROWSER_ANCHOR_X: i32 = GNOME_LEFT_ANCHOR_X;
const BROWSER_ANCHOR_Y: i32 = GNOME_LEFT_ANCHOR_Y;
const CSD_MAX_MIN_Y: f64 = 7.0;
const CSD_MAX_MAX_Y: f64 = 34.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutZoneSpec {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub mode: SnapMode,
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutCardSpec {
    pub zones: &'static [LayoutZoneSpec],
}

/// Las 6 plantillas estándar de Snap Layouts de Windows 11 (3 columnas × 2 filas):
/// 1. 50/50 | 2. 67/33 | 3. 33/33/33
/// 4. 50 + 2 cuartos | 5. 4 cuartos (2×2) | 6. 25/50/25
pub const WINDOWS_LAYOUT_CARDS: [LayoutCardSpec; 6] = [
    // 0: Mitad izquierda / Mitad derecha (50 / 50)
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 0.5,
                y1: 1.0,
                mode: SnapMode::LeftHalf,
            },
            LayoutZoneSpec {
                x0: 0.5,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::RightHalf,
            },
        ],
    },
    // 1: Dos tercios izquierda / Un tercio derecha (67 / 33)
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 2.0 / 3.0,
                y1: 1.0,
                mode: SnapMode::LeftTwoThirds,
            },
            LayoutZoneSpec {
                x0: 2.0 / 3.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::RightOneThird,
            },
        ],
    },
    // 2: Tres columnas iguales (33 / 33 / 33)
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 1.0 / 3.0,
                y1: 1.0,
                mode: SnapMode::LeftThird,
            },
            LayoutZoneSpec {
                x0: 1.0 / 3.0,
                y0: 0.0,
                x1: 2.0 / 3.0,
                y1: 1.0,
                mode: SnapMode::CenterThird,
            },
            LayoutZoneSpec {
                x0: 2.0 / 3.0,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::RightThird,
            },
        ],
    },
    // 3: Mitad izquierda + 2 cuartos apilados a la derecha
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 0.5,
                y1: 1.0,
                mode: SnapMode::LeftHalf,
            },
            LayoutZoneSpec {
                x0: 0.5,
                y0: 0.0,
                x1: 1.0,
                y1: 0.5,
                mode: SnapMode::TopRightQuarter,
            },
            LayoutZoneSpec {
                x0: 0.5,
                y0: 0.5,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::BottomRightQuarter,
            },
        ],
    },
    // 4: Cuadrícula 2×2 (4 cuartos iguales)
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 0.5,
                y1: 0.5,
                mode: SnapMode::TopLeftQuarter,
            },
            LayoutZoneSpec {
                x0: 0.5,
                y0: 0.0,
                x1: 1.0,
                y1: 0.5,
                mode: SnapMode::TopRightQuarter,
            },
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.5,
                x1: 0.5,
                y1: 1.0,
                mode: SnapMode::BottomLeftQuarter,
            },
            LayoutZoneSpec {
                x0: 0.5,
                y0: 0.5,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::BottomRightQuarter,
            },
        ],
    },
    // 5: Centro prioritario (25 / 50 / 25)
    LayoutCardSpec {
        zones: &[
            LayoutZoneSpec {
                x0: 0.0,
                y0: 0.0,
                x1: 0.25,
                y1: 1.0,
                mode: SnapMode::LeftQuarter,
            },
            LayoutZoneSpec {
                x0: 0.25,
                y0: 0.0,
                x1: 0.75,
                y1: 1.0,
                mode: SnapMode::CenterHalf,
            },
            LayoutZoneSpec {
                x0: 0.75,
                y0: 0.0,
                x1: 1.0,
                y1: 1.0,
                mode: SnapMode::RightQuarter,
            },
        ],
    },
];

const NARROW_CARD_INDICES: [usize; 4] = [0, 1, 3, 4];
const WIDE_CARD_INDICES: [usize; 6] = [0, 1, 2, 3, 4, 5];

pub fn active_card_indices(usable_width: i32) -> &'static [usize] {
    if usable_width < 1024 {
        &NARROW_CARD_INDICES
    } else {
        &WIDE_CARD_INDICES
    }
}

/// Resuelve el `SnapMode` de una sección dentro de la cuadrícula de tarjetas del menú.
pub fn mode_for_zone(usable_width: i32, slot_idx: usize, zone_idx: usize) -> Option<SnapMode> {
    let cards = active_card_indices(usable_width);
    let &card_id = cards.get(slot_idx)?;
    WINDOWS_LAYOUT_CARDS[card_id]
        .zones
        .get(zone_idx)
        .map(|z| z.mode)
}

/// Calcula el rectángulo de previsualización en escritorio para una sección del menú.
pub fn preview_rect_for_zone(
    usable_zone: Rectangle<i32, Logical>,
    slot_idx: usize,
    zone_idx: usize,
) -> Option<Rectangle<i32, Logical>> {
    let mode = mode_for_zone(usable_zone.size.w, slot_idx, zone_idx)?;
    crate::grabs::preview_for_snap(mode, usable_zone)
}

#[derive(Debug, Clone)]
pub struct MaximizeButtonTarget {
    pub window: Window,
    pub surface: WlSurface,
    pub anchor_rect: Rectangle<i32, Logical>,
    /// Desplazamiento horizontal del globo respecto a su posición centrada en el ancla
    /// (la cola sigue apuntando al ancla).
    pub bubble_dx: i32,
}

#[derive(Debug, Clone)]
struct HoverCandidate {
    window: Window,
    surface: WlSurface,
    anchor_rect: Rectangle<i32, Logical>,
    bubble_dx: i32,
    started_at: Instant,
}

#[derive(Debug, Clone)]
struct ActiveSnapPopup {
    window: Window,
    surface: WlSurface,
    output_name: String,
    anchor_rect: Rectangle<i32, Logical>,
    card_rect: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
    opened_at: Instant,
    hovered_zone: Option<(usize, usize)>,
    pointer_outside_since: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RenderCacheKey {
    phys_w: i32,
    phys_h: i32,
    scale_milli: i32,
    glass_milli: i32,
    is_dark: bool,
    hovered_zone: Option<(usize, usize)>,
    card_count: usize,
    tail_on_top: bool,
    tail_center_x_tenths: i32,
    gpu_glass: bool,
}

#[derive(Debug)]
pub enum SnapLayoutClickResult {
    Ignored,
    Consumed,
    Snap { window: Window, mode: SnapMode },
}

pub struct SnapLayoutsState {
    candidate: Option<HoverCandidate>,
    active: Option<ActiveSnapPopup>,
    closed_dirty: bool,
    last_pointer: Option<Point<f64, Logical>>,
    cache_key: Option<RenderCacheKey>,
    render_buffer: Option<MemoryRenderBuffer>,
    render_buffer_size: (i32, i32),
    mask_buffer: Vec<u8>,
    mask_size: (i32, i32),
}

impl Default for SnapLayoutsState {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapLayoutsState {
    pub fn new() -> Self {
        Self {
            candidate: None,
            active: None,
            closed_dirty: false,
            last_pointer: None,
            cache_key: None,
            render_buffer: None,
            render_buffer_size: (0, 0),
            mask_buffer: Vec::new(),
            mask_size: (0, 0),
        }
    }

    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn has_pending_hover(&self) -> bool {
        self.candidate.is_some()
    }

    pub fn close(&mut self) {
        self.candidate = None;
        if self.active.take().is_some() {
            self.closed_dirty = true;
        }
    }

    pub fn take_closed_dirty(&mut self) -> bool {
        std::mem::take(&mut self.closed_dirty)
    }

    pub fn should_render_on_output(&self, output_name: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|p| p.output_name == output_name)
    }

    /// Indica si la cola del globo apunta hacia arriba (burbuja debajo del botón maximizar)
    /// o hacia abajo (si la burbuja se volteó encima por cercanía al borde inferior).
    pub fn active_tail_on_top(&self) -> bool {
        self.active
            .as_ref()
            .is_none_or(|p| is_tail_on_top(p.anchor_rect, p.card_rect))
    }

    /// Devuelve el rectángulo de previsualización (estilo Aero Snap) en coordenadas lógicas globales
    /// para la sección actualmente bajo el cursor dentro del menú en este monitor.
    pub fn hovered_preview_rect(&self, output_name: &str) -> Option<Rectangle<i32, Logical>> {
        let active = self.active.as_ref()?;
        if active.output_name != output_name {
            return None;
        }
        let (slot_idx, zone_idx) = active.hovered_zone?;
        preview_rect_for_zone(active.usable_zone, slot_idx, zone_idx)
    }

    /// Devuelve `true` si el punto está dentro de la tarjeta activa del menú flotante.
    pub fn contains_point(&self, point: Point<f64, Logical>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|p| p.card_rect.to_f64().contains(point))
    }

    /// Actualiza la detección de hover sobre botones de maximizar y sobre el popup abierto.
    pub fn update_pointer_motion(
        &mut self,
        space: &Space<Window>,
        point: Point<f64, Logical>,
        occluded: bool,
        buttons_right: bool,
        now: Instant,
    ) {
        self.last_pointer = Some(point);
        if occluded {
            self.candidate = None;
            if let Some(ref mut active) = self.active {
                if active.pointer_outside_since.is_none() {
                    active.pointer_outside_since = Some(now);
                }
            }
            return;
        }

        let hovered_btn = detect_maximize_button_under(space, point, buttons_right);

        if let Some(ref mut active) = self.active {
            // Si el usuario pasó el cursor al botón de maximizar de OTRA ventana (fuera del popup actual),
            // cerramos el actual y comenzamos la espera en la nueva ventana.
            if !active.card_rect.to_f64().contains(point) {
                if let Some(ref target) = hovered_btn {
                    if target.surface != active.surface {
                        self.active = None;
                        self.closed_dirty = true;
                        self.candidate = Some(HoverCandidate {
                            window: target.window.clone(),
                            surface: target.surface.clone(),
                            anchor_rect: target.anchor_rect,
                            bubble_dx: target.bubble_dx,
                            started_at: now,
                        });
                        return;
                    }
                }
            }

            let in_keepalive = is_pointer_in_keepalive(active.anchor_rect, active.card_rect, point);
            if in_keepalive {
                active.pointer_outside_since = None;
                let tail_on_top = is_tail_on_top(active.anchor_rect, active.card_rect);
                active.hovered_zone = hit_test_popup_zone(
                    active.card_rect,
                    active.usable_zone.size.w,
                    tail_on_top,
                    point,
                );
            } else {
                active.hovered_zone = None;
                if active.pointer_outside_since.is_none() {
                    active.pointer_outside_since = Some(now);
                }
            }
            self.candidate = None;
            return;
        }

        match hovered_btn {
            Some(target) => {
                let keep_existing = self
                    .candidate
                    .as_ref()
                    .is_some_and(|c| c.surface == target.surface);
                if keep_existing {
                    if let Some(ref mut c) = self.candidate {
                        c.anchor_rect = target.anchor_rect;
                        c.bubble_dx = target.bubble_dx;
                    }
                } else {
                    self.candidate = Some(HoverCandidate {
                        window: target.window,
                        surface: target.surface,
                        anchor_rect: target.anchor_rect,
                        bubble_dx: target.bubble_dx,
                        started_at: now,
                    });
                }
            }
            None => {
                let keep_jitter = self.candidate.as_ref().is_some_and(|cand| {
                    let hysteresis = Rectangle::new(
                        Point::from((cand.anchor_rect.loc.x - 4, cand.anchor_rect.loc.y - 4)),
                        Size::from((cand.anchor_rect.size.w + 8, cand.anchor_rect.size.h + 8)),
                    );
                    hysteresis.to_f64().contains(point)
                });
                if !keep_jitter {
                    self.candidate = None;
                }
            }
        }
    }

    /// Avanza temporizadores de apertura/cierre por hover y valida que la ventana siga viva y mapeada.
    pub fn tick<F>(&mut self, space: &Space<Window>, now: Instant, resolve_output: F)
    where
        F: Fn(&Window, Point<i32, Logical>) -> Option<(String, Rectangle<i32, Logical>)>,
    {
        if let Some(ref active) = self.active {
            let still_valid = active.surface.alive()
                && space.element_location(&active.window).is_some()
                && !is_window_fullscreen(&active.window);
            let expired = active
                .pointer_outside_since
                .is_some_and(|t| now.saturating_duration_since(t) >= HOVER_CLOSE_DELAY);
            if !still_valid || expired {
                self.active = None;
                self.closed_dirty = true;
            }
        }

        if self.active.is_some() {
            return;
        }

        if let Some(cand) = self.candidate.clone() {
            if !cand.surface.alive() || space.element_location(&cand.window).is_none() {
                self.candidate = None;
                return;
            }
            if now.saturating_duration_since(cand.started_at) >= HOVER_OPEN_DELAY {
                let anchor_center = Point::from((
                    cand.anchor_rect.loc.x + cand.anchor_rect.size.w / 2,
                    cand.anchor_rect.loc.y + cand.anchor_rect.size.h / 2,
                ));
                if let Some((output_name, usable_zone)) =
                    resolve_output(&cand.window, anchor_center)
                {
                    let mut card_rect = compute_popup_rect(cand.anchor_rect, usable_zone);
                    card_rect.loc.x += cand.bubble_dx;
                    tracing::info!(
                        "[snap-calib] globo abierto: app_id={:?} ssd={} anchor={:?} bubble_dx={} card={:?}",
                        cand.window
                            .wl_surface()
                            .and_then(|s| crate::state::toplevel_info(&s).0),
                        window_uses_ssd(&cand.window),
                        cand.anchor_rect,
                        cand.bubble_dx,
                        card_rect
                    );
                    let tail_on_top = is_tail_on_top(cand.anchor_rect, card_rect);
                    let hovered_zone = self.last_pointer.and_then(|pt| {
                        hit_test_popup_zone(card_rect, usable_zone.size.w, tail_on_top, pt)
                    });
                    self.active = Some(ActiveSnapPopup {
                        window: cand.window,
                        surface: cand.surface,
                        output_name,
                        anchor_rect: cand.anchor_rect,
                        card_rect,
                        usable_zone,
                        opened_at: now,
                        hovered_zone,
                        pointer_outside_since: None,
                    });
                    self.candidate = None;
                }
            }
        }
    }

    pub fn handle_pointer_button(
        &mut self,
        point: Point<f64, Logical>,
        button_code: u32,
        is_pressed: bool,
    ) -> SnapLayoutClickResult {
        let Some(ref mut active) = self.active else {
            return SnapLayoutClickResult::Ignored;
        };

        if !active.card_rect.to_f64().contains(point) {
            if is_pressed {
                self.close();
            }
            return SnapLayoutClickResult::Ignored;
        }

        if !is_pressed || button_code != 0x110 {
            return SnapLayoutClickResult::Consumed;
        }

        let tail_on_top = is_tail_on_top(active.anchor_rect, active.card_rect);
        if let Some((slot_idx, zone_idx)) = hit_test_popup_zone(
            active.card_rect,
            active.usable_zone.size.w,
            tail_on_top,
            point,
        ) {
            if let Some(mode) = mode_for_zone(active.usable_zone.size.w, slot_idx, zone_idx) {
                let target_window = active.window.clone();
                self.close();
                return SnapLayoutClickResult::Snap {
                    window: target_window,
                    mode,
                };
            }
        }

        SnapLayoutClickResult::Consumed
    }

    pub fn handle_escape(&mut self) -> bool {
        if self.active.is_some() {
            self.close();
            true
        } else {
            false
        }
    }

    /// Cristal del último [`Self::prepare_frame`] en la salida, con su pico y su sombra, si lo dibuja la GPU.
    pub fn glass(
        &self,
        rect: Rectangle<i32, Physical>,
        scale: f64,
        alpha: f32,
        is_dark: bool,
    ) -> Option<Glass> {
        let active = self.active.as_ref()?;
        self.cache_key.as_ref().filter(|key| key.gpu_glass)?;
        Some(Glass::Menu(bubble_glass(
            rect,
            is_tail_on_top(active.anchor_rect, active.card_rect),
            compute_tail_center_x(active.anchor_rect, active.card_rect),
            scale,
            alpha,
            is_dark,
        )))
    }

    /// Prepara el buffer visual Cairo + máscara de desenfoque acrílico en coordenadas locales al monitor.
    /// Con `gpu_glass`, el cuerpo del globo lo pone el shader (ver [`Self::glass`]) y no hay máscara.
    pub fn prepare_frame(
        &mut self,
        output_name: &str,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        is_dark: bool,
        gpu_glass: bool,
    ) -> Option<(Rectangle<i32, Physical>, Option<&[u8]>, (i32, i32), f32)> {
        let active = self.active.as_ref()?;
        if active.output_name != output_name {
            return None;
        }

        let card_rect = active.card_rect;
        let tail_on_top = is_tail_on_top(active.anchor_rect, card_rect);
        let tail_center_x = compute_tail_center_x(active.anchor_rect, card_rect);
        let local_card = localize_popup_rect(card_rect, output_geo);
        let card_phys_rect: Rectangle<i32, Physical> = local_card.to_physical_precise_round(scale);
        let phys_w = card_phys_rect.size.w.max(2);
        let phys_h = card_phys_rect.size.h.max(2);
        let cards = active_card_indices(active.usable_zone.size.w);

        let elapsed = active.opened_at.elapsed().as_secs_f32();
        let t = (elapsed / OPEN_ANIM_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        let alpha = 1.0 - (1.0 - t).powi(3);

        let glass_scale = malus_de_common::config::current_liquid_glass_scale();
        let key = RenderCacheKey {
            phys_w,
            phys_h,
            scale_milli: (scale * 1000.0).round() as i32,
            glass_milli: (glass_scale * 1000.0).round() as i32,
            is_dark,
            hovered_zone: active.hovered_zone,
            card_count: cards.len(),
            tail_on_top,
            tail_center_x_tenths: (tail_center_x * 10.0).round() as i32,
            gpu_glass,
        };

        let needs_rebuild = self.cache_key.as_ref() != Some(&key)
            || self.render_buffer.is_none()
            || self.mask_size != (phys_w, phys_h);

        if needs_rebuild {
            self.rebuild_buffers(
                phys_w,
                phys_h,
                card_rect.size,
                scale,
                is_dark,
                cards,
                active.hovered_zone,
                tail_on_top,
                tail_center_x,
                gpu_glass,
            )?;
            self.cache_key = Some(key);
        }

        Some((
            card_phys_rect,
            (!gpu_glass).then_some(self.mask_buffer.as_slice()),
            self.mask_size,
            alpha,
        ))
    }

    pub fn create_render_element(
        &self,
        renderer: &mut GlesRenderer,
        card_loc_phys: Point<i32, Physical>,
        alpha: f32,
    ) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let buf = self.render_buffer.as_ref()?;
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            card_loc_phys.to_f64(),
            buf,
            Some(alpha),
            None,
            None,
            Kind::Unspecified,
        )
        .ok()
    }

    #[allow(clippy::too_many_arguments)]
    fn rebuild_buffers(
        &mut self,
        phys_w: i32,
        phys_h: i32,
        card_size_log: Size<i32, Logical>,
        scale: f64,
        is_dark: bool,
        cards: &[usize],
        hovered_zone: Option<(usize, usize)>,
        tail_on_top: bool,
        tail_center_x: f64,
        gpu_glass: bool,
    ) -> Option<()> {
        let mut surface = ImageSurface::create(Format::ARgb32, phys_w, phys_h).ok()?;

        let cw = card_size_log.w as f64;
        let ch = card_size_log.h as f64;
        let bx = 0.0;
        let by = if tail_on_top { POPUP_TAIL_SLOT } else { 0.0 };
        let bw = cw.max(24.0);
        let bh = (ch - POPUP_TAIL_SLOT).max(24.0);
        let tail_spec = Some((tail_on_top, tail_center_x, POPUP_TAIL_WIDTH, POPUP_TAIL_HEIGHT));

        {
            let ctx = Context::new(&surface).ok()?;
            ctx.scale(scale, scale);
            ctx.set_operator(Operator::Source);
            ctx.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            let _ = ctx.paint();
            ctx.set_operator(Operator::Over);

            if !gpu_glass {
                draw_bubble_body(&ctx, (bx, by, bw, bh), (cw, ch), tail_on_top, tail_center_x, is_dark);
            }

            // Dibujar cada tarjeta de diseño (3×2 o 2×2) dentro del cuerpo del globo
            let cols = if cards.len() <= 4 { 2 } else { 3 };
            for (slot_idx, &card_id) in cards.iter().enumerate() {
                let col = (slot_idx % cols) as f64;
                let row = (slot_idx / cols) as f64;
                let card_x = POPUP_PADDING + col * (CARD_WIDTH + CARD_GAP);
                let card_y = by + POPUP_PADDING + row * (CARD_HEIGHT + CARD_GAP);

                let card = &WINDOWS_LAYOUT_CARDS[card_id];
                for (zone_idx, zone) in card.zones.iter().enumerate() {
                    let zx = card_x + zone.x0 * CARD_WIDTH + ZONE_GAP * 0.5;
                    let zy = card_y + zone.y0 * CARD_HEIGHT + ZONE_GAP * 0.5;
                    let zw = ((zone.x1 - zone.x0) * CARD_WIDTH - ZONE_GAP).max(4.0);
                    let zh = ((zone.y1 - zone.y0) * CARD_HEIGHT - ZONE_GAP).max(4.0);
                    let is_hovered = hovered_zone == Some((slot_idx, zone_idx));

                    crate::screenshot_ui::path_squircle_rect(&ctx, zx, zy, zw, zh, ZONE_RADIUS);
                    if is_hovered {
                        let (ar, ag, ab) = malus_de_common::config::load_accent_color();
                        let sel_grad = LinearGradient::new(zx, zy, zx, zy + zh);
                        sel_grad.add_color_stop_rgba(
                            0.0,
                            (ar * 1.12).min(1.0),
                            (ag * 1.12).min(1.0),
                            (ab * 1.12).min(1.0),
                            0.96,
                        );
                        sel_grad.add_color_stop_rgba(
                            1.0,
                            ar * 0.86,
                            ag * 0.86,
                            ab * 0.86,
                            0.96,
                        );
                        let _ = ctx.set_source(&sel_grad);
                        let _ = ctx.fill_preserve();
                        ctx.set_line_width(1.1);
                        ctx.set_source_rgba(1.0, 1.0, 1.0, 0.55);
                        let _ = ctx.stroke();
                    } else {
                        if is_dark {
                            ctx.set_source_rgba(1.0, 1.0, 1.0, 0.13);
                        } else {
                            ctx.set_source_rgba(0.08, 0.10, 0.14, 0.10);
                        }
                        let _ = ctx.fill_preserve();
                        ctx.set_line_width(1.0);
                        if is_dark {
                            ctx.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                        } else {
                            ctx.set_source_rgba(0.08, 0.10, 0.14, 0.22);
                        }
                        let _ = ctx.stroke();
                    }
                }
            }
        }

        self.mask_buffer.clear();
        if !gpu_glass {
            let mut mask_surface = ImageSurface::create(Format::ARgb32, phys_w, phys_h).ok()?;
            let mctx = Context::new(&mask_surface).ok()?;
            mctx.scale(scale, scale);
            // Máscara exacta del globo con su rabillo para que el blur acrílico lo cubra entero
            build_tahoe_speech_bubble_path(
                &mctx,
                bx,
                by,
                bw,
                bh,
                POPUP_CORNER_RADIUS,
                tail_spec,
            );
            mctx.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            let _ = mctx.fill();
            drop(mctx);
            mask_surface.flush();
            self.mask_buffer.extend_from_slice(&mask_surface.data().ok()?);
        }
        self.mask_size = (phys_w, phys_h);
        surface.flush();

        let data = surface.data().ok()?;
        if self.render_buffer.is_none() || self.render_buffer_size != (phys_w, phys_h) {
            self.render_buffer = Some(MemoryRenderBuffer::new(
                Fourcc::Argb8888,
                Size::from((phys_w, phys_h)),
                1,
                smithay::utils::Transform::Normal,
                None,
            ));
            self.render_buffer_size = (phys_w, phys_h);
        }
        if let Some(ref mut buf) = self.render_buffer {
            let mut rctx = buf.render();
            let _ = rctx.draw(|dst| {
                if dst.len() == data.len() {
                    dst.copy_from_slice(&data);
                }
                Result::<_, ()>::Ok(vec![Rectangle::from_size((phys_w, phys_h).into())])
            });
        }

        Some(())
    }
}

/// Cristal del globo que ocupa `rect` (cuerpo y franja del pico).
fn bubble_glass(
    rect: Rectangle<i32, Physical>,
    tail_on_top: bool,
    tail_center_x: f64,
    scale: f64,
    alpha: f32,
    dark: bool,
) -> MenuGlass {
    let body = shadow_body_rect(rect, tail_on_top, scale);
    let (w, h) = (body.size.w as f64 / scale, body.size.h as f64 / scale);
    let tip = half_base(POPUP_TAIL_WIDTH, POPUP_TAIL_HEIGHT, w, POPUP_CORNER_RADIUS).map(|half| {
        let side = if tail_on_top { Side::Top } else { Side::Bottom };
        let points = outline_on_side(side, tail_center_x, half, POPUP_TAIL_HEIGHT, (w, h), 6);
        let mut tip = [[0.0; 2]; ARROW_OUTLINE_POINTS];
        for (dst, (x, y)) in tip.iter_mut().zip(points) {
            *dst = [(x * scale) as f32, (y * scale) as f32];
        }
        tip
    });
    MenuGlass {
        rect: body,
        radius: (POPUP_CORNER_RADIUS * scale) as f32,
        tip,
        scale: scale as f32,
        dark,
        opacity: malus_de_common::config::current_liquid_glass_scale() as f32,
        shadow: 1.0,
        alpha,
    }
}

/// Relleno, reflejo y borde del globo, para cuando no hay cristal de la GPU.
fn draw_bubble_body(
    ctx: &Context,
    (bx, by, bw, bh): (f64, f64, f64, f64),
    (cw, ch): (f64, f64),
    tail_on_top: bool,
    tail_center_x: f64,
    is_dark: bool,
) {
    let tail_spec = Some((tail_on_top, tail_center_x, POPUP_TAIL_WIDTH, POPUP_TAIL_HEIGHT));
    // 1. Relleno translúcido Liquid Glass estilo macOS Tahoe (idéntico a los menús del Dock)
    let glass_scale = malus_de_common::config::current_liquid_glass_scale();
    build_tahoe_speech_bubble_path(
        ctx,
        bx,
        by,
        bw,
        bh,
        POPUP_CORNER_RADIUS,
        tail_spec,
    );
    let bg_grad = LinearGradient::new(0.0, 0.0, 0.0, ch);
    if is_dark {
        let top_a = malus_de_common::config::scaled_liquid_glass_alpha(
            0.76,
            glass_scale,
            0.28,
            0.94,
        );
        let bot_a = malus_de_common::config::scaled_liquid_glass_alpha(
            0.82,
            glass_scale,
            0.34,
            0.96,
        );
        bg_grad.add_color_stop_rgba(0.0, 0.19, 0.20, 0.24, top_a);
        bg_grad.add_color_stop_rgba(1.0, 0.13, 0.14, 0.17, bot_a);
    } else {
        let top_a = malus_de_common::config::scaled_liquid_glass_alpha(
            0.80,
            glass_scale,
            0.30,
            0.95,
        );
        let bot_a = malus_de_common::config::scaled_liquid_glass_alpha(
            0.74,
            glass_scale,
            0.26,
            0.93,
        );
        bg_grad.add_color_stop_rgba(0.0, 0.97, 0.96, 0.98, top_a);
        bg_grad.add_color_stop_rgba(1.0, 0.92, 0.91, 0.94, bot_a);
    }
    let _ = ctx.set_source(&bg_grad);
    let _ = ctx.fill();

    // 2. Reflejo especular curvo de 4 capas estilo Tahoe recortado al globo completo
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let effective_r = POPUP_CORNER_RADIUS.min(bw * 0.5).min(bh * 0.5);
    let curve_span = (effective_r * 0.92).max(16.0).min(bh * 0.44);
    let top_stop = (curve_span / bh).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = ctx.save();
    build_tahoe_speech_bubble_path(
        ctx,
        bx,
        by,
        bw,
        bh,
        POPUP_CORNER_RADIUS,
        tail_spec,
    );
    let _ = ctx.clip();

    if !reduce_transparency {
        let sheen = LinearGradient::new(bx, by, bx, by + bh);
        let (ts, bs) = if is_dark { (0.055, 0.03) } else { (0.12, 0.06) };
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = ctx.set_source(&sheen);
        ctx.rectangle(0.0, 0.0, cw, ch);
        let _ = ctx.fill();
    }

    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark { (0.14, 0.08) } else { (0.22, 0.14) }
    } else if is_dark {
        (0.24, 0.15)
    } else {
        (0.34, 0.22)
    };
    let feather_layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];
    for (inset, line_width, mult) in feather_layers {
        let iw = bw - inset * 2.0;
        let ih = bh - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        let inner_tail = Some((
            tail_on_top,
            tail_center_x,
            (POPUP_TAIL_WIDTH - inset * 0.8).max(8.0),
            POPUP_TAIL_HEIGHT,
        ));
        build_tahoe_speech_bubble_path(
            ctx,
            bx + inset,
            by + inset,
            iw,
            ih,
            (effective_r - inset).max(1.0),
            inner_tail,
        );
        let grad = LinearGradient::new(bx, by, bx, by + bh);
        let tp = (top_peak * mult).min(1.0);
        let bp = (bot_peak * mult).min(1.0);
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(
            bot_stop + (1.0 - bot_stop) * 0.28,
            1.0,
            1.0,
            1.0,
            bp * 0.15,
        );
        grad.add_color_stop_rgba(
            bot_stop + (1.0 - bot_stop) * 0.65,
            1.0,
            1.0,
            1.0,
            bp * 0.65,
        );
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        ctx.set_line_width(line_width);
        let _ = ctx.set_source(&grad);
        let _ = ctx.stroke();
    }

    // Borde hairline siguiendo también la silueta exacta de la cola
    build_tahoe_speech_bubble_path(
        ctx,
        bx + 0.5,
        by + 0.5,
        (bw - 1.0).max(2.0),
        (bh - 1.0).max(2.0),
        (POPUP_CORNER_RADIUS - 0.5).max(1.0),
        tail_spec,
    );
    ctx.set_line_width(1.0);
    if is_dark {
        ctx.set_source_rgba(1.0, 1.0, 1.0, 0.16);
    } else {
        ctx.set_source_rgba(1.0, 1.0, 1.0, 0.62);
    }
    let _ = ctx.stroke();
    let _ = ctx.restore();
}

pub fn compute_popup_size(usable_width: i32) -> Size<i32, Logical> {
    let cards = active_card_indices(usable_width);
    let cols = if cards.len() <= 4 { 2.0 } else { 3.0 };
    let w = (POPUP_PADDING * 2.0 + cols * CARD_WIDTH + (cols - 1.0) * CARD_GAP).round() as i32;
    let body_h = POPUP_PADDING * 2.0 + 2.0 * CARD_HEIGHT + CARD_GAP;
    let h = (body_h + POPUP_TAIL_SLOT).round() as i32;
    Size::from((w, h))
}

pub fn is_tail_on_top(
    anchor_rect: Rectangle<i32, Logical>,
    card_rect: Rectangle<i32, Logical>,
) -> bool {
    card_rect.loc.y >= anchor_rect.loc.y
}

pub fn compute_tail_center_x(
    anchor_rect: Rectangle<i32, Logical>,
    card_rect: Rectangle<i32, Logical>,
) -> f64 {
    let bw = card_rect.size.w.max(24) as f64;
    let r = POPUP_CORNER_RADIUS.min(bw * 0.5);
    let half = (POPUP_TAIL_WIDTH * 0.5).min((bw * 0.5 - r).max(0.0));
    let min_cx = (r + half + 2.0).min(bw * 0.5);
    let max_cx = (bw - r - half - 2.0).max(bw * 0.5);
    let anchor_center_x = anchor_rect.loc.x as f64 + anchor_rect.size.w as f64 * 0.5;
    (anchor_center_x - card_rect.loc.x as f64).clamp(min_cx, max_cx)
}

/// Rectángulo del cuerpo del globo (excluyendo la franja de 10 px reservada para el rabillo)
/// para proyectar la sombra GPU alineada al cuerpo redondeado.
pub fn shadow_body_rect(
    snap_rect: Rectangle<i32, Physical>,
    tail_on_top: bool,
    scale: f64,
) -> Rectangle<i32, Physical> {
    let tail_px = (POPUP_TAIL_SLOT * scale.max(1.0)).round() as i32;
    let mut body = snap_rect;
    if tail_on_top {
        body.loc.y += tail_px;
    }
    body.size.h = (body.size.h - tail_px).max(1);
    body
}

pub fn localize_popup_rect(
    card_rect: Rectangle<i32, Logical>,
    output_geo: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    Rectangle::new(
        Point::from((
            card_rect.loc.x - output_geo.loc.x,
            card_rect.loc.y - output_geo.loc.y,
        )),
        card_rect.size,
    )
}

pub fn compute_popup_rect(
    anchor_rect: Rectangle<i32, Logical>,
    usable_zone: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let size = compute_popup_size(usable_zone.size.w);
    let margin = 8;
    let min_x = usable_zone.loc.x + margin;
    let max_x = (usable_zone.loc.x + usable_zone.size.w - size.w - margin).max(min_x);
    let anchor_center_x = anchor_rect.loc.x + anchor_rect.size.w / 2;
    let x = (anchor_center_x - size.w / 2).clamp(min_x, max_x);

    let below_y = anchor_rect.loc.y + anchor_rect.size.h + POPUP_ANCHOR_GAP;
    let max_y = usable_zone.loc.y + usable_zone.size.h - size.h - margin;
    let y = if below_y <= max_y {
        below_y
    } else {
        (anchor_rect.loc.y - size.h - POPUP_ANCHOR_GAP).max(usable_zone.loc.y + margin)
    };

    Rectangle::new(Point::from((x, y)), size)
}

pub fn hit_test_popup_zone(
    card_rect: Rectangle<i32, Logical>,
    usable_width: i32,
    tail_on_top: bool,
    point: Point<f64, Logical>,
) -> Option<(usize, usize)> {
    let body_y = if tail_on_top { POPUP_TAIL_SLOT } else { 0.0 };
    let lx = point.x - card_rect.loc.x as f64;
    let ly = point.y - card_rect.loc.y as f64 - body_y;
    let body_h = (card_rect.size.h as f64 - POPUP_TAIL_SLOT).max(0.0);
    if lx < 0.0 || ly < 0.0 || lx > card_rect.size.w as f64 || ly > body_h {
        return None;
    }

    let cards = active_card_indices(usable_width);
    let cols = if cards.len() <= 4 { 2 } else { 3 };
    for (slot_idx, &card_id) in cards.iter().enumerate() {
        let col = (slot_idx % cols) as f64;
        let row = (slot_idx / cols) as f64;
        let card_x = POPUP_PADDING + col * (CARD_WIDTH + CARD_GAP);
        let card_y = POPUP_PADDING + row * (CARD_HEIGHT + CARD_GAP);

        if lx < card_x || lx > card_x + CARD_WIDTH || ly < card_y || ly > card_y + CARD_HEIGHT {
            continue;
        }

        let card = &WINDOWS_LAYOUT_CARDS[card_id];
        for (zone_idx, zone) in card.zones.iter().enumerate() {
            let zx = card_x + zone.x0 * CARD_WIDTH;
            let zy = card_y + zone.y0 * CARD_HEIGHT;
            let zw = (zone.x1 - zone.x0) * CARD_WIDTH;
            let zh = (zone.y1 - zone.y0) * CARD_HEIGHT;
            if lx >= zx && lx <= zx + zw && ly >= zy && ly <= zy + zh {
                return Some((slot_idx, zone_idx));
            }
        }
    }

    None
}

fn is_pointer_in_keepalive(
    anchor_rect: Rectangle<i32, Logical>,
    card_rect: Rectangle<i32, Logical>,
    point: Point<f64, Logical>,
) -> bool {
    let pad = 6.0;
    let card_expanded = Rectangle::new(
        Point::from((card_rect.loc.x as f64 - pad, card_rect.loc.y as f64 - pad)),
        Size::from((
            card_rect.size.w as f64 + pad * 2.0,
            card_rect.size.h as f64 + pad * 2.0,
        )),
    );
    if card_expanded.contains(point) {
        return true;
    }

    let anchor_expanded = Rectangle::new(
        Point::from((
            anchor_rect.loc.x as f64 - pad,
            anchor_rect.loc.y as f64 - pad,
        )),
        Size::from((
            anchor_rect.size.w as f64 + pad * 2.0,
            anchor_rect.size.h as f64 + pad * 2.0,
        )),
    );
    if anchor_expanded.contains(point) {
        return true;
    }

    // Puente continuo entre el botón de maximizar y el menú para evitar cierres
    // al deslizar el cursor en diagonal hacia alguna de las tarjetas.
    let bridge_left = (card_rect.loc.x as f64).min(anchor_rect.loc.x as f64 - 16.0);
    let bridge_right = (card_rect.loc.x as f64 + card_rect.size.w as f64)
        .max(anchor_rect.loc.x as f64 + anchor_rect.size.w as f64 + 16.0);
    let bridge_top = anchor_rect.loc.y.min(card_rect.loc.y + card_rect.size.h) as f64;
    let bridge_bottom = (anchor_rect.loc.y + anchor_rect.size.h).max(card_rect.loc.y) as f64;

    point.x >= bridge_left
        && point.x <= bridge_right
        && point.y >= bridge_top
        && point.y <= bridge_bottom
}

fn is_window_fullscreen(window: &Window) -> bool {
    window
        .toplevel()
        .is_some_and(|t| t.current_state().states.contains(XdgState::Fullscreen))
}

/// Ventanas no redimensionables (p. ej. «Acerca de este equipo»): el cliente fija
/// `min_size == max_size`. Como en macOS, su botón de maximizar está deshabilitado y no deben
/// mostrar el menú de distribuciones.
pub(crate) fn window_is_fixed_size(window: &Window) -> bool {
    let Some(surf) = window.wl_surface() else {
        return false;
    };
    smithay::wayland::compositor::with_states(&surf, |states| {
        let mut guard = states
            .cached_state
            .get::<smithay::wayland::shell::xdg::SurfaceCachedState>();
        let cur = guard.current();
        is_fixed_size(cur.min_size, cur.max_size)
    })
}

fn is_fixed_size(min: Size<i32, Logical>, max: Size<i32, Logical>) -> bool {
    min.w > 0 && min.h > 0 && min == max
}

fn detect_maximize_button_under(
    space: &Space<Window>,
    point: Point<f64, Logical>,
    buttons_right: bool,
) -> Option<MaximizeButtonTarget> {
    for window in space.elements().rev() {
        let Some(loc) = space.element_location(window) else {
            continue;
        };
        let geo = window.geometry();
        if geo.size.w <= 0 || geo.size.h <= 0 {
            continue;
        }
        let Some(surf) = window.wl_surface() else {
            continue;
        };
        let is_top_level_app = window.toplevel().is_some_and(|t| t.parent().is_none())
            && geo.size.w >= 260
            && geo.size.h >= 140
            && !is_window_fullscreen(window)
            && !window_is_fixed_size(window);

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
                if is_top_level_app {
                    let (_, _, max_x) = crate::ssd::button_positions(tb_w, buttons_right);
                    let cx = tb_x + max_x;
                    let cy = tb_y + crate::ssd::BTN_Y;
                    if (point.x - cx).abs() <= SSD_MAX_HALF_W
                        && (point.y - cy).abs() <= SSD_MAX_HALF_H
                    {
                        return Some(MaximizeButtonTarget {
                            window: window.clone(),
                            surface: surf.into_owned(),
                            anchor_rect: Rectangle::new(
                                Point::from((
                                    loc.x + (max_x - 7.0).round() as i32,
                                    loc.y - crate::ssd::SSD_TITLEBAR_HEIGHT + 12,
                                )),
                                Size::from((14, 14)),
                            ),
                            bubble_dx: vscode_extra_dx(window),
                        });
                    }
                }
                return None;
            }
        }

        let body_rect = Rectangle::new(loc, geo.size).to_f64();
        if body_rect.contains(point) {
            if is_top_level_app && !window_uses_ssd(window) {
                let lx = point.x - loc.x as f64;
                let ly = point.y - loc.y as f64;
                if buttons_right {
                    let rx = geo.size.w as f64 - lx;
                    if (29.0..=62.0).contains(&rx)
                        && (CSD_MAX_MIN_Y..=CSD_MAX_MAX_Y).contains(&ly)
                    {
                        let (ax, ay) = if is_gnome_window(window) {
                            (loc.x + geo.size.w - 52, loc.y + 15)
                        } else {
                            (loc.x + geo.size.w - 50, loc.y + 13)
                        };
                        return Some(MaximizeButtonTarget {
                            window: window.clone(),
                            surface: surf.into_owned(),
                            anchor_rect: Rectangle::new(
                                Point::from((ax, ay)),
                                Size::from((14, 14)),
                            ),
                            bubble_dx: vscode_extra_dx(window),
                        });
                    }
                } else {
                    let browser = is_browser_window(window);
                    if browser && lx < 160.0 && ly < 50.0 {
                        log_snap_calibration(lx, ly);
                    }
                    let (min_x, max_x) = if browser {
                        (BROWSER_MAX_MIN_X, BROWSER_MAX_MAX_X)
                    } else {
                        (CSD_MAX_MIN_X, CSD_MAX_MAX_X)
                    };
                    if !((min_x..=max_x).contains(&lx)
                        && (CSD_MAX_MIN_Y..=CSD_MAX_MAX_Y).contains(&ly))
                    {
                        return None;
                    }
                    let (ax, ay) = if browser {
                        (loc.x + BROWSER_ANCHOR_X, loc.y + BROWSER_ANCHOR_Y)
                    } else if is_gnome_window(window) {
                        (loc.x + GNOME_LEFT_ANCHOR_X, loc.y + GNOME_LEFT_ANCHOR_Y)
                    } else {
                        (loc.x + CSD_OTHER_ANCHOR_X, loc.y + CSD_OTHER_ANCHOR_Y)
                    };
                    let ax = ax
                        + if is_vscode_like_window(window) {
                            VSCODE_ANCHOR_EXTRA_DX
                        } else if window_app_id_contains(window, "brave") {
                            LEFT_CSD_ANCHOR_DX + BRAVE_ANCHOR_EXTRA_DX
                        } else if window_app_id_contains(window, "firefox") {
                            LEFT_CSD_ANCHOR_DX + FIREFOX_ANCHOR_EXTRA_DX
                        } else {
                            LEFT_CSD_ANCHOR_DX
                        };
                    let ay = ay
                        + if window_app_id_contains(window, "firefox") { FIREFOX_ANCHOR_EXTRA_DY } else { 0 };
                    let anchor_rect = Rectangle::new(Point::from((ax, ay)), Size::from((14, 14)));
                    let bubble_dx = LEFT_CSD_BUBBLE_DX + vscode_extra_dx(window);
                    return Some(MaximizeButtonTarget {
                        window: window.clone(),
                        surface: surf.into_owned(),
                        anchor_rect,
                        bubble_dx,
                    });
                }
            }
            return None;
        }
    }
    None
}

fn vscode_extra_dx(window: &Window) -> i32 {
    if is_vscode_like_window(window) {
        VSCODE_BUBBLE_EXTRA_DX
    } else {
        0
    }
}

fn window_app_id_contains(window: &Window, needle: &str) -> bool {
    window
        .wl_surface()
        .and_then(|s| crate::state::toplevel_info(&s).0)
        .is_some_and(|id| id.to_lowercase().contains(needle))
}

/// VS Code y derivados (Antigravity, Code - OSS, VSCodium), identificados por `app_id`.
fn is_vscode_like_window(window: &Window) -> bool {
    let Some(surface) = window.wl_surface() else {
        return false;
    };
    let (app_id, _) = crate::state::toplevel_info(&surface);
    app_id.is_some_and(|id| {
        let id = id.to_lowercase();
        id == "code"
            || id.contains("vscode")
            || id.contains("code-oss")
            || id.contains("vscodium")
            || id.contains("antigravity")
    })
}

/// Registra la posición local del cursor sobre la barra de un navegador (sólo cuando cambia de
/// píxel) para calibrar `BROWSER_*` a mano.
fn log_snap_calibration(lx: f64, ly: f64) {
    use std::cell::Cell;
    thread_local!(static LAST: Cell<(i32, i32)> = const { Cell::new((i32::MIN, i32::MIN)) });
    let cur = (lx.round() as i32, ly.round() as i32);
    if LAST.with(|l| l.replace(cur)) != cur {
        tracing::trace!("[snap-calib] navegador: cursor local x={} y={}", cur.0, cur.1);
    }
}

fn append_cairo_squircle_arc(
    ctx: &Context,
    cx: f64,
    cy: f64,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) {
    let power = 2.0 / SQUIRCLE_EXPONENT;
    for step in 1..=SQUIRCLE_SEGMENTS {
        let fraction = step as f64 / SQUIRCLE_SEGMENTS as f64;
        let angle = start_angle + (end_angle - start_angle) * fraction;
        let x = angle.cos().signum() * angle.cos().abs().powf(power);
        let y = angle.sin().signum() * angle.sin().abs().powf(power);
        ctx.line_to(cx + radius * x, cy + radius * y);
    }
}

/// Añade al trazado una cola con el perfil de la flecha de Branches y de los menús del Dock:
/// flancos cóncavos que se funden con el borde y punta redondeada. `(cx, cy)` es el centro de la
/// base sobre el borde, `du` la dirección en que avanza el trazado a lo largo del borde y `dn` la
/// dirección hacia fuera. Empieza con un `line_to` hasta el inicio de la base.
fn append_tahoe_tail(
    ctx: &Context,
    (cx, cy): (f64, f64),
    du: (f64, f64),
    dn: (f64, f64),
    half: f64,
    th: f64,
) {
    let tip = TAIL_TIP_ROUNDNESS.min(half * 0.5);
    let p = |u: f64, n: f64| (cx + du.0 * u + dn.0 * n, cy + du.1 * u + dn.1 * n);
    let (x, y) = p(-half, 0.0);
    ctx.line_to(x, y);
    let curve = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
        let (a, b, c) = (p(a.0, a.1), p(b.0, b.1), p(c.0, c.1));
        ctx.curve_to(a.0, a.1, b.0, b.1, c.0, c.1);
    };
    curve(
        (-half * 0.52, 0.0),
        (-half * 0.34, th - tip * 1.1),
        (-tip, th - tip * 0.62),
    );
    curve((-tip * 0.45, th), (tip * 0.45, th), (tip, th - tip * 0.62));
    curve(
        (half * 0.34, th - tip * 1.1),
        (half * 0.52, 0.0),
        (half, 0.0),
    );
}

/// Traza un globo de texto estilo macOS Tahoe con esquinas squircle (`n = 4.2`) y cola orgánica
/// curva en el borde superior (apuntando al botón maximizar) o en el borde inferior si se voltea.
fn build_tahoe_speech_bubble_path(
    ctx: &Context,
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    radius: f64,
    tail: Option<(bool, f64, f64, f64)>,
) {
    let r = radius.min(bw * 0.5).min(bh * 0.5).max(1.0);
    let right = bx + bw;
    let bottom = by + bh;

    ctx.new_sub_path();
    ctx.move_to(bx + r, by);

    // Borde superior: izquierda -> derecha (con cola apuntando hacia arriba si `tail_on_top`)
    if let Some((true, center_x, tw, th)) = tail {
        let half = (tw * 0.5).min((bw * 0.5 - r).max(0.0));
        if half >= 4.0 && th >= 2.0 {
            let min_cx = (bx + r + half).min(bx + bw * 0.5);
            let max_cx = (right - r - half).max(bx + bw * 0.5);
            let cx = center_x.clamp(min_cx, max_cx);
            append_tahoe_tail(ctx, (cx, by), (1.0, 0.0), (0.0, -1.0), half, th);
        }
    }
    ctx.line_to(right - r, by);

    // Esquina superior derecha
    append_cairo_squircle_arc(ctx, right - r, by + r, r, -FRAC_PI_2, 0.0);
    ctx.line_to(right, bottom - r);

    // Esquina inferior derecha
    append_cairo_squircle_arc(ctx, right - r, bottom - r, r, 0.0, FRAC_PI_2);

    // Borde inferior: derecha -> izquierda (con cola apuntando hacia abajo si el globo se volteó)
    if let Some((false, center_x, tw, th)) = tail {
        let half = (tw * 0.5).min((bw * 0.5 - r).max(0.0));
        if half >= 4.0 && th >= 2.0 {
            let min_cx = (bx + r + half).min(bx + bw * 0.5);
            let max_cx = (right - r - half).max(bx + bw * 0.5);
            let cx = center_x.clamp(min_cx, max_cx);
            append_tahoe_tail(ctx, (cx, bottom), (-1.0, 0.0), (0.0, 1.0), half, th);
        }
    }
    ctx.line_to(bx + r, bottom);

    // Esquina inferior izquierda
    append_cairo_squircle_arc(ctx, bx + r, bottom - r, r, FRAC_PI_2, std::f64::consts::PI);
    ctx.line_to(bx, by + r);

    // Esquina superior izquierda
    append_cairo_squircle_arc(
        ctx,
        bx + r,
        by + r,
        r,
        std::f64::consts::PI,
        3.0 * FRAC_PI_2,
    );
    ctx.close_path();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_size_requires_equal_nonzero_bounds() {
        let sz = |w, h| Size::<i32, Logical>::from((w, h));
        assert!(is_fixed_size(sz(330, 480), sz(330, 480)));
        assert!(!is_fixed_size(sz(330, 480), sz(0, 0)));
        assert!(!is_fixed_size(sz(0, 0), sz(0, 0)));
        assert!(!is_fixed_size(sz(200, 100), sz(800, 600)));
    }

    #[test]
    fn windows_layout_cards_contain_expected_sections() {
        assert_eq!(WINDOWS_LAYOUT_CARDS.len(), 6);
        assert_eq!(WINDOWS_LAYOUT_CARDS[0].zones.len(), 2); // 50/50
        assert_eq!(WINDOWS_LAYOUT_CARDS[1].zones.len(), 2); // 67/33
        assert_eq!(WINDOWS_LAYOUT_CARDS[2].zones.len(), 3); // 33/33/33
        assert_eq!(WINDOWS_LAYOUT_CARDS[3].zones.len(), 3); // 50 + 2 quarters
        assert_eq!(WINDOWS_LAYOUT_CARDS[4].zones.len(), 4); // 4 quarters
        assert_eq!(WINDOWS_LAYOUT_CARDS[5].zones.len(), 3); // 25/50/25

        assert_eq!(active_card_indices(1920).len(), 6);
        assert_eq!(active_card_indices(800).len(), 4);
    }

    #[test]
    fn hit_test_popup_zone_maps_all_six_cards() {
        let usable = Rectangle::new((0, 32).into(), (1920, 1000).into());
        let anchor = Rectangle::new((200, 100).into(), (18, 18).into());
        let rect = compute_popup_rect(anchor, usable);
        let tail_on_top = is_tail_on_top(anchor, rect);
        assert!(tail_on_top);

        // Tarjeta 0 (Mitad izq / der)
        let card0_left = Point::from((
            rect.loc.x as f64 + POPUP_PADDING + 10.0,
            rect.loc.y as f64 + POPUP_TAIL_SLOT + POPUP_PADDING + 20.0,
        ));
        assert_eq!(
            hit_test_popup_zone(rect, usable.size.w, tail_on_top, card0_left),
            Some((0, 0))
        );

        // Tarjeta 4 (Cuadrícula 2×2 -> cuarto inferior derecho)
        let col1_x =
            rect.loc.x as f64 + POPUP_PADDING + (CARD_WIDTH + CARD_GAP) + CARD_WIDTH * 0.75;
        let row1_y = rect.loc.y as f64
            + POPUP_TAIL_SLOT
            + POPUP_PADDING
            + (CARD_HEIGHT + CARD_GAP)
            + CARD_HEIGHT * 0.75;
        assert_eq!(
            hit_test_popup_zone(rect, usable.size.w, tail_on_top, Point::from((col1_x, row1_y))),
            Some((4, 3))
        );

        // Tarjeta 5 (25 / 50 / 25 -> centro ancho)
        let col2_x =
            rect.loc.x as f64 + POPUP_PADDING + 2.0 * (CARD_WIDTH + CARD_GAP) + CARD_WIDTH * 0.5;
        assert_eq!(
            hit_test_popup_zone(rect, usable.size.w, tail_on_top, Point::from((col2_x, row1_y))),
            Some((5, 1))
        );
    }

    #[test]
    fn compute_popup_rect_clamps_to_screen_edges_and_flips_when_near_bottom() {
        let usable = Rectangle::new((0, 32).into(), (1280, 720).into());
        let near_bottom = Rectangle::new((1250, 720).into(), (14, 14).into());
        let rect = compute_popup_rect(near_bottom, usable);

        assert!(rect.loc.x + rect.size.w <= usable.loc.x + usable.size.w - 8);
        assert!(rect.loc.y < near_bottom.loc.y);
        assert!(!is_tail_on_top(near_bottom, rect));
        let tail_x = compute_tail_center_x(near_bottom, rect);
        assert!(tail_x > rect.size.w as f64 * 0.5);
        assert!(tail_x < rect.size.w as f64);
    }

    #[test]
    fn compute_popup_rect_centers_directly_below_maximize_button_and_localizes() {
        let output_geo = Rectangle::new((0, 420).into(), (2304, 1296).into());
        let usable = Rectangle::new((0, 456).into(), (2304, 1260).into());
        let anchor = Rectangle::new((340, 740).into(), (14, 14).into());
        let card_rect = compute_popup_rect(anchor, usable);

        assert_eq!(
            card_rect.loc.x + card_rect.size.w / 2,
            anchor.loc.x + anchor.size.w / 2
        );
        assert_eq!(card_rect.loc.y, anchor.loc.y + anchor.size.h + POPUP_ANCHOR_GAP);
        assert!(is_tail_on_top(anchor, card_rect));
        assert!((compute_tail_center_x(anchor, card_rect) - card_rect.size.w as f64 * 0.5).abs() <= 1.0);

        let local_card = localize_popup_rect(card_rect, output_geo);
        assert_eq!(local_card.loc.y, card_rect.loc.y - 420);
    }

    #[test]
    fn preview_rect_for_zone_matches_manual_aero_snap_preview() {
        let usable = Rectangle::new((0, 32).into(), (1920, 1000).into());

        let left_half = preview_rect_for_zone(usable, 0, 0);
        assert_eq!(
            left_half,
            crate::grabs::preview_for_snap(SnapMode::LeftHalf, usable)
        );

        let bottom_right = preview_rect_for_zone(usable, 4, 3);
        assert_eq!(
            bottom_right,
            crate::grabs::preview_for_snap(SnapMode::BottomRightQuarter, usable)
        );

        let center_half = preview_rect_for_zone(usable, 5, 1);
        assert_eq!(
            center_half,
            crate::grabs::preview_for_snap(SnapMode::CenterHalf, usable)
        );
        assert_eq!(preview_rect_for_zone(usable, 99, 0), None);
    }
    #[test]
    fn gpu_glass_draws_the_bubble_with_its_tail() {
        let size = compute_popup_size(1920);
        let rect = Rectangle::new((100, 50).into(), (size.w, size.h).into());
        let slot = POPUP_TAIL_SLOT as i32;
        for on_top in [true, false] {
            let glass = bubble_glass(rect, on_top, 90.0, 1.0, 0.5, true);
            assert_eq!(glass.rect.loc.y, if on_top { 50 + slot } else { 50 });
            assert_eq!(glass.rect.size, Size::from((size.w, size.h - slot)));
            let apex = glass.tip.unwrap()[ARROW_OUTLINE_POINTS / 2];
            assert!((apex[0] - 90.0).abs() < 1e-3);
            // La punta cae dentro de la franja reservada, fuera del cuerpo.
            let out = if on_top { -apex[1] } else { apex[1] - glass.rect.size.h as f32 };
            assert!(out > 10.0 && out <= POPUP_TAIL_SLOT as f32, "{apex:?}");
        }

        let mut state = SnapLayoutsState::new();
        let cards = active_card_indices(1920);
        let mut rebuild = |gpu_glass| {
            state
                .rebuild_buffers(size.w, size.h, size, 1.0, true, cards, None, true, 90.0, gpu_glass)
                .unwrap();
            let mut corner = 0;
            let _ = state.render_buffer.as_mut().unwrap().render().draw(|px| {
                corner = px[((size.w * (slot + 7) + size.w / 2) * 4 + 3) as usize];
                Ok::<_, ()>(Vec::new())
            });
            (corner, state.mask_buffer.is_empty())
        };
        assert_eq!(rebuild(true), (0, true));
        let (body, no_mask) = rebuild(false);
        assert!(body > 0 && !no_mask);
    }
}

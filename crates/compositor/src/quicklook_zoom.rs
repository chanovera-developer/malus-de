//! Zoom de apertura y cierre de Quick Look al estilo macOS.
//!
//! Al abrirse, la ventana de Quick Look se amplía desde el icono del archivo (en el escritorio o
//! en Branches) hasta su tamaño final mientras aparece; al cerrarse se encoge de vuelta hacia el
//! icono mientras se desvanece. Sin icono conocido, crece o se encoge levemente desde su centro.
//! La escala es uniforme: la tarjeta conserva sus proporciones y su squircle.

use std::time::{Duration, Instant};

pub const OPEN_DURATION: Duration = Duration::from_millis(300);
pub const CLOSE_DURATION: Duration = Duration::from_millis(240);
/// Tiempo máximo entre el aviso de apertura del cliente y el mapeo de la ventana.
pub const PENDING_OPEN_TTL: Duration = Duration::from_secs(4);
/// Escala inicial/final cuando no hay icono de origen.
const NO_SOURCE_SCALE: f64 = 0.86;

/// Rectángulo en coordenadas lógicas globales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl ZRect {
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// Estado visual de un fotograma: escala uniforme, centro y opacidad de la ventana.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomFrame {
    pub k: f64,
    pub cx: f64,
    pub cy: f64,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoomPhase {
    Opening,
    Shown,
    Closing { from: ZoomFrame, target: Option<ZRect> },
    Hidden,
}

#[derive(Debug, Clone, Copy)]
pub struct QuickLookZoom {
    pub phase: ZoomPhase,
    pub start: Instant,
    /// Icono desde el que se abrió (destino por defecto del cierre).
    pub origin: Option<ZRect>,
}

#[derive(Debug, Clone, Copy)]
pub struct PendingQuickLookOpen {
    pub pid: i32,
    pub source: Option<ZRect>,
    pub at: Instant,
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Fotograma de reposo: la ventana en su sitio, a tamaño completo y opaca.
pub fn rest_frame(final_rect: ZRect) -> ZoomFrame {
    let (cx, cy) = final_rect.center();
    ZoomFrame { k: 1.0, cx, cy, alpha: 1.0 }
}

/// Fotograma con la ventana encajada en el icono (o levemente encogida en su centro), invisible.
pub fn icon_frame(final_rect: ZRect, icon: Option<ZRect>) -> ZoomFrame {
    match icon.filter(|r| r.w >= 1.0 && r.h >= 1.0) {
        Some(icon) => {
            let k = (icon.w / final_rect.w.max(1.0))
                .min(icon.h / final_rect.h.max(1.0))
                .clamp(0.02, 1.0);
            let (cx, cy) = icon.center();
            ZoomFrame { k, cx, cy, alpha: 0.0 }
        }
        None => {
            let (cx, cy) = final_rect.center();
            ZoomFrame { k: NO_SOURCE_SCALE, cx, cy, alpha: 0.0 }
        }
    }
}

/// Progreso normalizado (0..=1) de una fase que empezó en `start`.
pub fn progress(start: Instant, now: Instant, duration: Duration) -> f64 {
    (now.saturating_duration_since(start).as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0)
}

/// Apertura: despegue rápido desde el icono y frenado suave (ease-out); la opacidad sube en la
/// primera parte del recorrido, de modo que el contenido "sale" del icono.
pub fn open_frame(final_rect: ZRect, icon: Option<ZRect>, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let from = icon_frame(final_rect, icon);
    let to = rest_frame(final_rect);
    let e = 1.0 - (1.0 - t).powi(4);
    let fade_end = if icon.is_some() { 0.35 } else { 0.6 };
    ZoomFrame {
        k: lerp(from.k, to.k, e),
        cx: lerp(from.cx, to.cx, e),
        cy: lerp(from.cy, to.cy, e),
        alpha: smoothstep(0.0, fade_end, t) as f32,
    }
}

/// Cierre: aceleración suave hacia el icono (ease-in-out) y desvanecido en la parte final.
pub fn close_frame(final_rect: ZRect, from: ZoomFrame, icon: Option<ZRect>, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let to = icon_frame(final_rect, icon);
    let e = if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    };
    let fade = if icon.is_some() {
        smoothstep(0.45, 1.0, t)
    } else {
        smoothstep(0.0, 1.0, t)
    };
    ZoomFrame {
        k: lerp(from.k, to.k, e),
        cx: lerp(from.cx, to.cx, e),
        cy: lerp(from.cy, to.cy, e),
        alpha: (from.alpha as f64 * (1.0 - fade)) as f32,
    }
}

/// Rectángulo que ocupa la ventana en un fotograma.
pub fn frame_rect(final_rect: ZRect, frame: ZoomFrame) -> ZRect {
    let w = final_rect.w * frame.k;
    let h = final_rect.h * frame.k;
    ZRect { x: frame.cx - w / 2.0, y: frame.cy - h / 2.0, w, h }
}

impl QuickLookZoom {
    pub fn opening(origin: Option<ZRect>, now: Instant) -> Self {
        Self { phase: ZoomPhase::Opening, start: now, origin }
    }

    /// Fotograma actual, o `None` cuando la ventana está en reposo (sin transformar).
    pub fn frame(&self, final_rect: ZRect, now: Instant) -> Option<ZoomFrame> {
        match self.phase {
            ZoomPhase::Opening => {
                let t = progress(self.start, now, OPEN_DURATION);
                (t < 1.0).then(|| open_frame(final_rect, self.origin, t))
            }
            ZoomPhase::Shown => None,
            ZoomPhase::Closing { from, target } => {
                let t = progress(self.start, now, CLOSE_DURATION);
                let mut frame = close_frame(final_rect, from, target, t);
                if t >= 1.0 {
                    frame.alpha = 0.0;
                }
                Some(frame)
            }
            ZoomPhase::Hidden => Some(ZoomFrame { alpha: 0.0, ..icon_frame(final_rect, self.origin) }),
        }
    }

    /// Avanza las fases terminadas: apertura → reposo, cierre → oculta.
    pub fn advance(&mut self, now: Instant) {
        match self.phase {
            ZoomPhase::Opening if progress(self.start, now, OPEN_DURATION) >= 1.0 => {
                self.phase = ZoomPhase::Shown;
            }
            ZoomPhase::Closing { .. } if progress(self.start, now, CLOSE_DURATION) >= 1.0 => {
                self.phase = ZoomPhase::Hidden;
            }
            _ => {}
        }
    }

    pub fn is_animating(&self) -> bool {
        matches!(self.phase, ZoomPhase::Opening | ZoomPhase::Closing { .. })
    }

    /// Empieza el cierre desde el fotograma visible ahora mismo (aunque siga abriéndose).
    pub fn begin_close(&mut self, final_rect: ZRect, target: Option<ZRect>, now: Instant) {
        if self.phase == ZoomPhase::Hidden {
            return;
        }
        let from = self.frame(final_rect, now).unwrap_or(rest_frame(final_rect));
        self.phase = ZoomPhase::Closing { from, target };
        self.start = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FINAL: ZRect = ZRect { x: 400.0, y: 200.0, w: 800.0, h: 600.0 };
    const ICON: ZRect = ZRect { x: 40.0, y: 60.0, w: 64.0, h: 64.0 };

    #[test]
    fn open_starts_inside_the_icon_and_ends_at_rest() {
        let start = open_frame(FINAL, Some(ICON), 0.0);
        let r = frame_rect(FINAL, start);
        assert!((r.center().0 - ICON.center().0).abs() < 1e-6);
        assert!(r.w <= ICON.w + 1e-6 && r.h <= ICON.h + 1e-6);
        assert_eq!(start.alpha, 0.0);
        assert_eq!(open_frame(FINAL, Some(ICON), 1.0), rest_frame(FINAL));
    }

    #[test]
    fn close_ends_at_the_icon_fully_transparent() {
        let end = close_frame(FINAL, rest_frame(FINAL), Some(ICON), 1.0);
        let r = frame_rect(FINAL, end);
        assert!((r.center().1 - ICON.center().1).abs() < 1e-6);
        assert_eq!(end.alpha, 0.0);
    }

    #[test]
    fn without_source_it_scales_around_the_window_center() {
        let f = open_frame(FINAL, None, 0.0);
        assert_eq!((f.cx, f.cy), FINAL.center());
        assert!((f.k - NO_SOURCE_SCALE).abs() < 1e-9);
    }

    #[test]
    fn phases_advance_and_closing_mid_open_starts_from_current_frame() {
        let t0 = Instant::now();
        let mut z = QuickLookZoom::opening(Some(ICON), t0);
        let mid = t0 + OPEN_DURATION / 2;
        let visible = z.frame(FINAL, mid).unwrap();
        z.begin_close(FINAL, None, mid);
        assert_eq!(z.frame(FINAL, mid).unwrap(), visible);
        z.advance(mid + CLOSE_DURATION);
        assert_eq!(z.phase, ZoomPhase::Hidden);
        assert!(!z.is_animating());
        assert_eq!(z.frame(FINAL, mid + CLOSE_DURATION).unwrap().alpha, 0.0);

        let mut z = QuickLookZoom::opening(None, t0);
        z.advance(t0 + OPEN_DURATION);
        assert_eq!(z.phase, ZoomPhase::Shown);
        assert!(z.frame(FINAL, t0 + OPEN_DURATION).is_none());
    }
}

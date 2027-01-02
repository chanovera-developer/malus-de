//! Zoom de apertura y cierre de Quick Look al estilo macOS.
//!
//! Al abrirse, la ventana de Quick Look se amplía desde el icono del archivo (en el escritorio o
//! en Branches) hasta su tamaño final mientras aparece; al cerrarse se encoge de vuelta hacia el
//! icono mientras se desvanece. Sin icono conocido, crece o se encoge levemente desde su centro.
//! La escala es uniforme: la tarjeta conserva sus proporciones y su squircle.
//!
//! El mismo mecanismo anima los modales (ADR 0021) con su propio perfil ([`ZoomProfile::Modal`]):
//! un zoom corto desde su centro, de 0,96 a 1, con fundido. El aviso de vaciar el basurero entra con
//! el rebote de las alertas de macOS ([`ZoomProfile::Alert`]) y se va de golpe.

use std::time::{Duration, Instant};

pub const OPEN_DURATION: Duration = Duration::from_millis(300);
pub const CLOSE_DURATION: Duration = Duration::from_millis(240);
/// Tiempo máximo entre el aviso de apertura del cliente y el mapeo de la ventana.
pub const PENDING_OPEN_TTL: Duration = Duration::from_secs(4);
/// Escala inicial/final cuando no hay icono de origen.
const NO_SOURCE_SCALE: f64 = 0.86;

/// Modales (ADR 0021, secciones 3 y 4): apertura ease-out y cierre ease-in, más cortos.
pub const MODAL_OPEN_DURATION: Duration = Duration::from_millis(180);
pub const MODAL_CLOSE_DURATION: Duration = Duration::from_millis(malus_de_common::ipc::MODAL_CLOSE_MS);
const MODAL_SCALE: f64 = 0.96;
/// Parte de la apertura en la que la opacidad llega a 1.
const MODAL_FADE_END: f64 = 0.6;

/// «Editar controles»: ventana grande, cuyo cierre de modal no se nota porque se vuelve transparente
/// antes de encogerse. El suyo encoge desde el principio y se desvanece después.
pub const GALLERY_CLOSE_DURATION: Duration = Duration::from_millis(malus_de_common::ipc::GALLERY_CLOSE_MS);
const GALLERY_CLOSE_SCALE: f64 = 0.92;
/// Parte del cierre en la que empieza a desvanecerse.
const GALLERY_FADE_START: f64 = 0.2;

/// Alertas de macOS, medidas en una grabación: crecen desde muy pequeñas, se pasan de tamaño y se
/// asientan, mientras la opacidad sube todo el rato.
pub const ALERT_OPEN_DURATION: Duration = Duration::from_millis(300);
/// Escala y opacidad del primer fotograma.
const ALERT_SCALE: f64 = 0.2;
const ALERT_ALPHA: f64 = 0.22;
/// Escala máxima y en qué parte de la apertura llega: entre los fotogramas 8 y 9 de 18.
const ALERT_PEAK_SCALE: f64 = 1.19;
const ALERT_PEAK_AT: f64 = 8.5 / 18.0;

/// Apertura de ventanas normales de aplicaciones: entrada ágil con frenado suave (ease-out
/// cuártico), ligera elevación vertical y solidificación rápida en el primer tramo.
pub const APP_OPEN_DURATION: Duration = Duration::from_millis(240);
const APP_OPEN_SCALE: f64 = 0.88;
const APP_OPEN_Y_OFFSET: f64 = 14.0;
const APP_OPEN_FADE_END: f64 = 0.55;

/// Tipo de animación: Quick Look (desde el icono; también el panel Abrir/Guardar, desde su
/// centro), apertura de aplicación normal o modal estándar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomProfile {
    QuickLook,
    /// Ventana principal de aplicación recién abierta: crece desde 0,88 → 1 con elevación sutil.
    AppOpen,
    Modal,
    /// Aviso con rebote. Al cerrarse desaparece sin animación.
    Alert,
    /// «Editar controles»: se abre como un modal y tiene su propio cierre.
    Gallery,
}

impl ZoomProfile {
    pub fn open_duration(self) -> Duration {
        match self {
            Self::QuickLook => OPEN_DURATION,
            Self::AppOpen => APP_OPEN_DURATION,
            Self::Modal | Self::Gallery => MODAL_OPEN_DURATION,
            Self::Alert => ALERT_OPEN_DURATION,
        }
    }

    pub fn close_duration(self) -> Duration {
        match self {
            Self::QuickLook | Self::AppOpen => CLOSE_DURATION,
            Self::Modal | Self::Alert => MODAL_CLOSE_DURATION,
            Self::Gallery => GALLERY_CLOSE_DURATION,
        }
    }

    /// Modal, de cualquier tipo: se anima desde su centro cada vez que aparece.
    pub fn is_modal(self) -> bool {
        matches!(self, Self::Modal | Self::Alert | Self::Gallery)
    }
}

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
    pub profile: ZoomProfile,
    /// «Reducir movimiento» al abrirse: el modal solo se funde, sin escala.
    pub reduced_motion: bool,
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

/// Apertura de una ventana de aplicación normal: crece de 0,88 a 1 con frenado cuártico
/// (`1 − (1 − t)⁴`), sube 14 px lógicos hasta asentarse y alcanza opacidad total al 55 %.
pub fn app_open_frame(final_rect: ZRect, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let (cx, cy) = final_rect.center();
    let e = 1.0 - (1.0 - t).powi(4);
    ZoomFrame {
        k: lerp(APP_OPEN_SCALE, 1.0, e),
        cx,
        cy: cy + APP_OPEN_Y_OFFSET * (1.0 - e),
        alpha: smoothstep(0.0, APP_OPEN_FADE_END, t) as f32,
    }
}

/// Modal encogido en su centro e invisible: inicio de la apertura y final del cierre.
pub fn modal_hidden_frame(final_rect: ZRect) -> ZoomFrame {
    let (cx, cy) = final_rect.center();
    ZoomFrame { k: MODAL_SCALE, cx, cy, alpha: 0.0 }
}

/// Apertura de un modal: de 0,96 a 1 con frenado (`1 − (1 − t)³`); opaco al 60 % del recorrido.
pub fn modal_open_frame(final_rect: ZRect, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let (cx, cy) = final_rect.center();
    let e = 1.0 - (1.0 - t).powi(3);
    ZoomFrame { k: lerp(MODAL_SCALE, 1.0, e), cx, cy, alpha: smoothstep(0.0, MODAL_FADE_END, t) as f32 }
}

/// Apertura de una alerta: de 0,2 a 1,19 casi en la primera mitad y vuelta a 1 en el resto.
pub fn alert_open_frame(final_rect: ZRect, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let (cx, cy) = final_rect.center();
    let k = if t < ALERT_PEAK_AT {
        lerp(ALERT_SCALE, ALERT_PEAK_SCALE, (t / ALERT_PEAK_AT).powf(1.55))
    } else {
        lerp(1.0, ALERT_PEAK_SCALE, ((1.0 - t) / (1.0 - ALERT_PEAK_AT)).powf(1.65))
    };
    ZoomFrame { k, cx, cy, alpha: lerp(ALERT_ALPHA, 1.0, t) as f32 }
}

/// Cierre de un modal: la inversa, con aceleración (`t³`) desde el fotograma visible `from`.
pub fn modal_close_frame(final_rect: ZRect, from: ZoomFrame, t: f64) -> ZoomFrame {
    let t = t.clamp(0.0, 1.0);
    let to = modal_hidden_frame(final_rect);
    let e = t * t * t;
    ZoomFrame {
        k: lerp(from.k, to.k, e),
        cx: lerp(from.cx, to.cx, e),
        cy: lerp(from.cy, to.cy, e),
        alpha: (from.alpha as f64 * (1.0 - smoothstep(0.0, 1.0, t))) as f32,
    }
}

/// Cierre de «Editar controles»: se encoge con arranque y frenado suaves mientras todavía se ve.
pub fn gallery_close_frame(final_rect: ZRect, from: ZoomFrame, t: f64) -> ZoomFrame {
    let (cx, cy) = final_rect.center();
    let e = smoothstep(0.0, 1.0, t);
    ZoomFrame {
        k: lerp(from.k, GALLERY_CLOSE_SCALE, e),
        cx: lerp(from.cx, cx, e),
        cy: lerp(from.cy, cy, e),
        alpha: (from.alpha as f64 * (1.0 - smoothstep(GALLERY_FADE_START, 1.0, t))) as f32,
    }
}

/// «Reducir movimiento»: el mismo fotograma sin escala, solo con su opacidad.
pub fn without_motion(frame: ZoomFrame) -> ZoomFrame {
    ZoomFrame { k: 1.0, ..frame }
}

/// Rectángulo que ocupa la ventana en un fotograma.
pub fn frame_rect(final_rect: ZRect, frame: ZoomFrame) -> ZRect {
    let w = final_rect.w * frame.k;
    let h = final_rect.h * frame.k;
    ZRect { x: frame.cx - w / 2.0, y: frame.cy - h / 2.0, w, h }
}

impl QuickLookZoom {
    pub fn opening(origin: Option<ZRect>, now: Instant) -> Self {
        Self {
            phase: ZoomPhase::Opening,
            start: now,
            origin,
            profile: ZoomProfile::QuickLook,
            reduced_motion: false,
        }
    }

    /// Apertura estándar de un modal (ADR 0021); con `reduced_motion`, solo fundido.
    pub fn modal_opening(profile: ZoomProfile, now: Instant, reduced_motion: bool) -> Self {
        Self { phase: ZoomPhase::Opening, start: now, origin: None, profile, reduced_motion }
    }

    /// Apertura animada de una ventana de aplicación normal; con `reduced_motion`, solo fundido.
    pub fn app_opening(now: Instant, reduced_motion: bool) -> Self {
        Self {
            phase: ZoomPhase::Opening,
            start: now,
            origin: None,
            profile: ZoomProfile::AppOpen,
            reduced_motion,
        }
    }

    /// Fotograma actual, o `None` cuando la ventana está en reposo (sin transformar).
    pub fn frame(&self, final_rect: ZRect, now: Instant) -> Option<ZoomFrame> {
        let frame = self.frame_with_motion(final_rect, now);
        if self.reduced_motion {
            let (cx, cy) = final_rect.center();
            frame.map(|f| ZoomFrame { k: 1.0, cx, cy, alpha: f.alpha })
        } else {
            frame
        }
    }

    fn frame_with_motion(&self, final_rect: ZRect, now: Instant) -> Option<ZoomFrame> {
        let modal = self.profile.is_modal();
        match self.phase {
            ZoomPhase::Opening => {
                let t = progress(self.start, now, self.profile.open_duration());
                (t < 1.0).then(|| match self.profile {
                    ZoomProfile::QuickLook => open_frame(final_rect, self.origin, t),
                    ZoomProfile::AppOpen => app_open_frame(final_rect, t),
                    ZoomProfile::Modal | ZoomProfile::Gallery => modal_open_frame(final_rect, t),
                    ZoomProfile::Alert => alert_open_frame(final_rect, t),
                })
            }
            ZoomPhase::Shown => None,
            ZoomPhase::Closing { from, target } => {
                let t = progress(self.start, now, self.profile.close_duration());
                let mut frame = if self.profile == ZoomProfile::Gallery {
                    gallery_close_frame(final_rect, from, t)
                } else if modal {
                    modal_close_frame(final_rect, from, t)
                } else {
                    close_frame(final_rect, from, target, t)
                };
                if t >= 1.0 {
                    frame.alpha = 0.0;
                }
                Some(frame)
            }
            ZoomPhase::Hidden if modal => Some(modal_hidden_frame(final_rect)),
            ZoomPhase::Hidden => Some(ZoomFrame { alpha: 0.0, ..icon_frame(final_rect, self.origin) }),
        }
    }

    /// Avanza las fases terminadas: apertura → reposo, cierre → oculta.
    pub fn advance(&mut self, now: Instant) {
        match self.phase {
            ZoomPhase::Opening if progress(self.start, now, self.profile.open_duration()) >= 1.0 => {
                self.phase = ZoomPhase::Shown;
            }
            ZoomPhase::Closing { .. } if progress(self.start, now, self.profile.close_duration()) >= 1.0 => {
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
        // Un cierre en marcha no vuelve a empezar: el aviso de un proceso alcanza a todas sus
        // ventanas, también a la que ya se iba.
        if matches!(self.phase, ZoomPhase::Hidden | ZoomPhase::Closing { .. }) {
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
    fn a_close_under_way_does_not_start_again() {
        let t0 = Instant::now();
        let mut z = QuickLookZoom::opening(Some(ICON), t0);
        z.begin_close(FINAL, Some(ICON), t0 + OPEN_DURATION);
        let first = z.phase;
        z.begin_close(FINAL, None, t0 + OPEN_DURATION + CLOSE_DURATION / 2);
        assert_eq!(z.phase, first);
        assert_eq!(z.start, t0 + OPEN_DURATION);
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

    #[test]
    fn modal_opens_from_096_around_its_center() {
        let start = modal_open_frame(FINAL, 0.0);
        assert_eq!((start.cx, start.cy), FINAL.center());
        assert!((start.k - 0.96).abs() < 1e-9);
        assert_eq!(start.alpha, 0.0);
        // Mitad: ya casi a tamaño (frenado) y bastante visible.
        let mid = modal_open_frame(FINAL, 0.5);
        assert!(mid.k > 0.99 && mid.k < 1.0);
        assert!(mid.alpha > 0.7 && mid.alpha < 1.0);
        // Opaco al 60 % y en reposo al final.
        assert_eq!(modal_open_frame(FINAL, 0.6).alpha, 1.0);
        assert_eq!(modal_open_frame(FINAL, 1.0), rest_frame(FINAL));
    }

    /// Escala y opacidad medidas en la grabación de macOS, a 60 fotogramas por segundo.
    #[test]
    fn alert_follows_the_measured_bounce() {
        for (frame, k, alpha) in [
            (2.0, 0.31, 0.34), (4.0, 0.50, 0.42), (6.0, 0.76, 0.50), (8.0, 1.09, 0.62), (9.0, 1.19, 0.66),
            (10.0, 1.154, 0.71), (12.0, 1.10, 0.81), (14.0, 1.055, 0.89), (16.0, 1.016, 0.93),
        ] {
            let f = alert_open_frame(FINAL, frame / 18.0);
            assert!((f.k - k).abs() < 0.035, "fotograma {frame}: {}", f.k);
            assert!((f.alpha - alpha).abs() < 0.09, "fotograma {frame}: {}", f.alpha);
            assert_eq!((f.cx, f.cy), FINAL.center());
        }
        assert_eq!(alert_open_frame(FINAL, 1.0), rest_frame(FINAL));
        let z = QuickLookZoom::modal_opening(ZoomProfile::Alert, Instant::now(), true);
        assert_eq!(z.frame(FINAL, z.start + ALERT_OPEN_DURATION / 2).unwrap().k, 1.0);
    }

    #[test]
    fn modal_close_is_the_inverse_and_accelerates() {
        let rest = rest_frame(FINAL);
        // Ease-in: al principio apenas se mueve.
        let early = modal_close_frame(FINAL, rest, 0.25);
        assert!(early.k > 0.995);
        let end = modal_close_frame(FINAL, rest, 1.0);
        assert!((end.k - 0.96).abs() < 1e-9);
        assert_eq!((end.cx, end.cy), FINAL.center());
        assert_eq!(end.alpha, 0.0);
    }

    /// A mitad del cierre tiene que verse encogida: si ya es transparente, parece que no hay animación.
    #[test]
    fn gallery_shrinks_while_it_is_still_visible() {
        let t0 = Instant::now();
        let mut z = QuickLookZoom::modal_opening(ZoomProfile::Gallery, t0, false);
        assert_eq!(z.frame(FINAL, t0 + MODAL_OPEN_DURATION / 2).unwrap(), modal_open_frame(FINAL, 0.5));
        z.advance(t0 + MODAL_OPEN_DURATION);
        let t1 = t0 + MODAL_OPEN_DURATION * 2;
        z.begin_close(FINAL, None, t1);
        assert_eq!(z.frame(FINAL, t1).unwrap(), rest_frame(FINAL));
        let mid = z.frame(FINAL, t1 + GALLERY_CLOSE_DURATION / 2).unwrap();
        assert!(mid.k < 0.965 && mid.alpha > 0.65, "{mid:?}");
        z.advance(t1 + GALLERY_CLOSE_DURATION);
        assert_eq!(z.phase, ZoomPhase::Hidden);
        assert_eq!(z.frame(FINAL, t1 + GALLERY_CLOSE_DURATION).unwrap().alpha, 0.0);
    }

    #[test]
    fn reduced_motion_modal_only_fades() {
        let t0 = Instant::now();
        let z = QuickLookZoom::modal_opening(ZoomProfile::Modal, t0, true);
        let mid = z.frame(FINAL, t0 + MODAL_OPEN_DURATION / 2).unwrap();
        assert_eq!(mid.k, 1.0);
        assert_eq!((mid.cx, mid.cy), FINAL.center());
        assert!(mid.alpha > 0.0 && mid.alpha < 1.0);
    }

    #[test]
    fn modal_profile_uses_its_own_durations() {
        let t0 = Instant::now();
        let mut z = QuickLookZoom::modal_opening(ZoomProfile::Modal, t0, false);
        assert_eq!(z.profile, ZoomProfile::Modal);
        let mid = t0 + MODAL_OPEN_DURATION / 2;
        assert_eq!(z.frame(FINAL, mid).unwrap(), modal_open_frame(FINAL, 0.5));
        z.advance(t0 + MODAL_OPEN_DURATION);
        assert_eq!(z.phase, ZoomPhase::Shown);
        // Cierre desde una apertura a medias: parte del fotograma visible.
        let mut z = QuickLookZoom::modal_opening(ZoomProfile::Modal, t0, false);
        let visible = z.frame(FINAL, mid).unwrap();
        z.begin_close(FINAL, None, mid);
        assert_eq!(z.frame(FINAL, mid).unwrap(), visible);
        z.advance(mid + MODAL_CLOSE_DURATION);
        assert_eq!(z.phase, ZoomPhase::Hidden);
        assert_eq!(z.frame(FINAL, mid + MODAL_CLOSE_DURATION).unwrap().alpha, 0.0);
    }

    #[test]
    fn app_open_scales_rises_and_fades_into_rest() {
        assert!(!ZoomProfile::AppOpen.is_modal());
        let start = app_open_frame(FINAL, 0.0);
        assert!((start.k - APP_OPEN_SCALE).abs() < 1e-9);
        assert!((start.cx - FINAL.center().0).abs() < 1e-9);
        assert!((start.cy - (FINAL.center().1 + APP_OPEN_Y_OFFSET)).abs() < 1e-9);
        assert_eq!(start.alpha, 0.0);

        let mid = app_open_frame(FINAL, 0.3);
        assert!(mid.k > APP_OPEN_SCALE && mid.k < 1.0);
        assert!(mid.cy < FINAL.center().1 + APP_OPEN_Y_OFFSET && mid.cy > FINAL.center().1);
        assert!(mid.alpha > 0.0 && mid.alpha < 1.0);

        let opaque = app_open_frame(FINAL, APP_OPEN_FADE_END);
        assert_eq!(opaque.alpha, 1.0);
        assert_eq!(app_open_frame(FINAL, 1.0), rest_frame(FINAL));

        let t0 = Instant::now();
        let mut z = QuickLookZoom::app_opening(t0, false);
        assert!(z.is_animating());
        assert_eq!(z.frame(FINAL, t0 + APP_OPEN_DURATION / 2).unwrap(), app_open_frame(FINAL, 0.5));
        z.advance(t0 + APP_OPEN_DURATION);
        assert_eq!(z.phase, ZoomPhase::Shown);
        assert!(!z.is_animating());
        assert!(z.frame(FINAL, t0 + APP_OPEN_DURATION).is_none());
    }

    #[test]
    fn reduced_motion_app_open_only_fades() {
        let t0 = Instant::now();
        let z = QuickLookZoom::app_opening(t0, true);
        let early = z.frame(FINAL, t0 + APP_OPEN_DURATION / 4).unwrap();
        assert_eq!(early.k, 1.0);
        assert_eq!((early.cx, early.cy), FINAL.center());
        assert!(early.alpha > 0.0 && early.alpha < 1.0);
    }

    #[test]
    fn reduced_motion_quicklook_only_fades() {
        let t0 = Instant::now();
        let mut z = QuickLookZoom::opening(Some(ICON), t0);
        z.reduced_motion = true;
        let mid = z.frame(FINAL, t0 + OPEN_DURATION / 3).unwrap();
        assert_eq!(mid.k, 1.0);
        assert_eq!((mid.cx, mid.cy), FINAL.center());
        assert!(mid.alpha > 0.0 && mid.alpha <= 1.0);
    }
}

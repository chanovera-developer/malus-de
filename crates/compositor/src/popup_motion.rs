//! Animación de los globos y menús de cristal de las ventanas, medida en el Finder de macOS Tahoe: un
//! globo crece desde la punta de su pico y se encoge hacia ella; un menú sin pico aparece de golpe y al
//! cerrarse se desvanece.
//!
//! Al cerrarse, el cliente ya ha retirado su superficie: se sigue dibujando la última textura que mostró.

use crate::backend::PopupArrowDraw;
use smithay::backend::renderer::element::surface::{WaylandSurfaceRenderElement, WaylandSurfaceTexture};
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer, GlesTexture};
use smithay::utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const OPEN: Duration = Duration::from_millis(220);
const CLOSE_BUBBLE: Duration = Duration::from_millis(120);
const CLOSE_MENU: Duration = Duration::from_millis(150);
/// Lo que se espera a que el cliente diga dónde cae el pico antes de abrir un globo desde su centro.
const TIP_WAIT: Duration = Duration::from_millis(60);

/// Tamaño (desde el punto de anclaje) y opacidad de un globo en un fotograma.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub scale: f64,
    pub alpha: f32,
}

fn progress(elapsed: Duration, total: Duration) -> f64 {
    (elapsed.as_secs_f64() / total.as_secs_f64()).min(1.0)
}

/// Pose al abrirse; `None` cuando ya está en su sitio.
fn opening(elapsed: Duration, bubble: bool) -> Option<Pose> {
    if !bubble || elapsed >= OPEN {
        return None;
    }
    let k = 1.0 - (1.0 - progress(elapsed, OPEN)).powi(2);
    Some(Pose { scale: k, alpha: k as f32 })
}

/// Pose al cerrarse; `None` cuando ya no se ve.
fn closing(elapsed: Duration, bubble: bool) -> Option<Pose> {
    let total = if bubble { CLOSE_BUBBLE } else { CLOSE_MENU };
    if elapsed >= total {
        return None;
    }
    let t = progress(elapsed, total);
    Some(if bubble {
        let k = 1.0 - t * t;
        Pose { scale: k, alpha: k as f32 }
    } else {
        Pose { scale: 1.0, alpha: (1.0 - t) as f32 }
    })
}

/// `rect` a escala `k` alrededor de `anchor`.
fn scale_rect(rect: Rectangle<i32, Physical>, anchor: Point<f64, Physical>, k: f64) -> Rectangle<i32, Physical> {
    let at = |v: i32, a: f64| (a + (f64::from(v) - a) * k).round() as i32;
    let (x0, y0) = (at(rect.loc.x, anchor.x), at(rect.loc.y, anchor.y));
    let (x1, y1) = (at(rect.loc.x + rect.size.w, anchor.x), at(rect.loc.y + rect.size.h, anchor.y));
    Rectangle::new((x0, y0).into(), Size::from(((x1 - x0).max(1), (y1 - y0).max(1))))
}

/// Una superficie del globo, lista para dibujarse a otra escala.
#[derive(Debug, Clone)]
struct Piece {
    texture: GlesTexture,
    src: Rectangle<f64, Buffer>,
    dst: Rectangle<i32, Physical>,
    transform: Transform,
}

/// Lo último que mostró un globo.
#[derive(Debug, Clone)]
struct Shown {
    pieces: Vec<Piece>,
    body: Rectangle<i32, Physical>,
    arrow: PopupArrowDraw,
}

impl Shown {
    fn new(
        elems: &[WaylandSurfaceRenderElement<GlesRenderer>],
        body: Rectangle<i32, Physical>,
        arrow: PopupArrowDraw,
        scale: f64,
    ) -> Self {
        let pieces = elems
            .iter()
            .rev()
            .filter_map(|e| match e.texture() {
                WaylandSurfaceTexture::Texture(texture) => Some(Piece {
                    texture: texture.clone(),
                    src: e.src(),
                    dst: e.geometry(Scale::from(scale)),
                    transform: e.transform(),
                }),
                WaylandSurfaceTexture::SolidColor(_) => None,
            })
            .collect();
        Self { pieces, body, arrow }
    }

    fn is_bubble(&self) -> bool {
        is_bubble(&self.arrow)
    }

    /// La punta del pico; si no se sabe dónde cae, el centro del borde superior.
    fn anchor(&self) -> Point<f64, Physical> {
        let tip = self.arrow.outline.map(|o| o[o.len() / 2]);
        let [x, y] = tip.unwrap_or([self.body.size.w as f32 * 0.5, -(self.arrow.strip.size.h as f32)]);
        (f64::from(self.body.loc.x) + f64::from(x), f64::from(self.body.loc.y) + f64::from(y)).into()
    }
}

fn is_bubble(arrow: &PopupArrowDraw) -> bool {
    arrow.strip.size.h > 0
}

#[derive(Debug)]
struct Live {
    shown: Shown,
    /// Ventana a la que pertenece.
    root: Id,
    seen_at: Instant,
    /// Cuándo empezó a abrirse; `None` mientras se espera la posición del pico.
    opened_at: Option<Instant>,
    /// Ya se ha presentado en su sitio.
    settled: bool,
}

/// Un globo de cristal de este fotograma.
pub struct Popup<'a> {
    pub root: &'a Id,
    pub elems: &'a [WaylandSurfaceRenderElement<GlesRenderer>],
    pub body: Rectangle<i32, Physical>,
    pub arrow: PopupArrowDraw,
}

/// Globos de las ventanas de una pantalla que se abren o se cierran.
#[derive(Debug, Default)]
pub struct PopupMotion {
    live: HashMap<Id, Live>,
    closing: Vec<(Shown, Instant)>,
}

impl PopupMotion {
    /// Pone al día los globos abiertos. Los que ya no están pasan a cerrarse, salvo que haya
    /// desaparecido también su ventana (`has_window`).
    pub fn track<'a>(
        &mut self,
        now: Instant,
        scale: f64,
        popups: impl Iterator<Item = Popup<'a>>,
        has_window: impl Fn(&Id) -> bool,
    ) {
        let mut before = std::mem::take(&mut self.live);
        for popup in popups {
            let Some(id) = popup.elems.first().map(|e| e.id().clone()) else { continue };
            let shown = Shown::new(popup.elems, popup.body, popup.arrow, scale);
            let old = before.remove(&id);
            let seen_at = old.as_ref().map_or(now, |l| l.seen_at);
            let ready = !shown.is_bubble() || shown.arrow.outline.is_some() || now.duration_since(seen_at) >= TIP_WAIT;
            let live = Live {
                opened_at: old.as_ref().and_then(|l| l.opened_at).or(ready.then_some(now)),
                settled: old.as_ref().map_or(!shown.is_bubble(), |l| l.settled),
                shown,
                root: popup.root.clone(),
                seen_at,
            };
            self.live.insert(id, live);
        }
        let gone = before.into_values().filter(|l| has_window(&l.root) && l.opened_at.is_some());
        self.closing.extend(gone.map(|l| (l.shown, now)));
    }

    /// Hay que seguir dibujando fotogramas.
    pub fn is_animating(&self) -> bool {
        !self.closing.is_empty() || self.live.values().any(|l| !l.settled)
    }

    /// El fotograma de `now` ya va a la pantalla: olvida lo que haya terminado en él.
    pub fn presented(&mut self, now: Instant) {
        for live in self.live.values_mut() {
            live.settled |= live.opened_at.is_some_and(|t| opening(now.duration_since(t), live.shown.is_bubble()).is_none());
        }
        self.closing.retain(|(shown, at)| closing(now.duration_since(*at), shown.is_bubble()).is_some());
    }

    /// Si el globo de `elems` se está abriendo, cómo dibujarlo ahora.
    pub fn opening(&self, elems: &[WaylandSurfaceRenderElement<GlesRenderer>], now: Instant) -> Option<Drawn<'_>> {
        let live = self.live.get(elems.first()?.id()).filter(|l| !l.settled)?;
        let pose = match live.opened_at {
            Some(at) => opening(now.duration_since(at), live.shown.is_bubble())?,
            None => Pose { scale: 0.0, alpha: 0.0 },
        };
        Some(Drawn { shown: &live.shown, pose })
    }

    /// Los que se están cerrando, del más antiguo al más reciente.
    pub fn closing(&self, now: Instant) -> impl Iterator<Item = Drawn<'_>> {
        self.closing.iter().filter_map(move |(shown, at)| {
            closing(now.duration_since(*at), shown.is_bubble()).map(|pose| Drawn { shown, pose })
        })
    }
}

/// Un globo a mitad de su animación.
pub struct Drawn<'a> {
    shown: &'a Shown,
    pose: Pose,
}

impl Drawn<'_> {
    /// No se ve todavía.
    pub fn is_hidden(&self) -> bool {
        self.pose.alpha <= 0.01 || self.pose.scale <= 0.03
    }

    pub fn alpha(&self) -> f32 {
        self.pose.alpha
    }

    pub fn body(&self) -> Rectangle<i32, Physical> {
        scale_rect(self.shown.body, self.shown.anchor(), self.pose.scale)
    }

    pub fn radius(&self) -> f32 {
        let body = self.body();
        (self.shown.arrow.radius * self.pose.scale as f32).min(body.size.w.min(body.size.h) as f32 * 0.5)
    }

    pub fn outline(&self) -> Option<crate::state::ArrowOutline> {
        let k = self.pose.scale as f32;
        self.shown.arrow.outline.map(|o| o.map(|[x, y]| [x * k, y * k]))
    }

    /// Dibuja el contenido del globo (el cristal va antes).
    pub fn draw_content(&self, frame: &mut GlesFrame<'_, '_>) {
        let anchor = self.shown.anchor();
        for piece in &self.shown.pieces {
            let dst = scale_rect(piece.dst, anchor, self.pose.scale);
            let _ = frame.render_texture_from_to(
                &piece.texture,
                piece.src,
                dst,
                &[Rectangle::from_size(dst.size)],
                &[],
                piece.transform,
                self.pose.alpha,
                None,
                &[],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn a_bubble_grows_and_shrinks_like_in_finder() {
        // Ancho del globo de Compartir respecto al final, fotograma a fotograma (60 Hz).
        let measured = [0.11, 0.24, 0.37, 0.51, 0.62, 0.72, 0.80, 0.87, 0.91, 0.945, 0.97, 0.985];
        for (i, want) in measured.into_iter().enumerate() {
            let got = opening(Duration::from_secs_f64((i + 1) as f64 / 60.0), true).unwrap().scale;
            assert!((got - want).abs() < 0.06, "fotograma {}: {got:.2} y en Finder {want}", i + 1);
        }
        assert_eq!(opening(OPEN, true), None);
        let mut last = 1.0;
        for ms in (0..120).step_by(16) {
            let pose = closing(MS(ms), true).unwrap();
            assert!(pose.scale <= last && pose.scale > 0.0);
            last = pose.scale;
        }
        assert_eq!(closing(CLOSE_BUBBLE, true), None);
    }

    #[test]
    fn a_plain_menu_opens_at_once_and_only_fades_out() {
        assert_eq!(opening(MS(0), false), None);
        let half = closing(CLOSE_MENU / 2, false).unwrap();
        assert_eq!(half.scale, 1.0);
        assert!((half.alpha - 0.5).abs() < 0.01);
        assert_eq!(closing(CLOSE_MENU, false), None);
    }

    #[test]
    fn the_tip_stays_put_while_the_bubble_scales() {
        let body = Rectangle::new((100, 50).into(), (300, 400).into());
        let tip = Point::from((180.0, 35.0));
        let half = scale_rect(body, tip, 0.5);
        assert_eq!(half, Rectangle::new((140, 43).into(), (150, 200).into()));
        assert_eq!(scale_rect(body, tip, 1.0), body);
        assert_eq!(scale_rect(body, tip, 0.0).size, Size::from((1, 1)));
    }
}

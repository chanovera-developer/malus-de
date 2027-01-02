//! Animación de los globos y menús de cristal de las ventanas, medida en el Finder de macOS Tahoe: un
//! globo crece desde la punta de su pico y se encoge hacia ella; un menú sin pico (menús, menús
//! contextuales y desplegables) se abre con un leve zoom desde su borde superior y un fundido, y al
//! cerrarse se desvanece. Los menús del Dock salen de él y vuelven a él, como las carpetas.
//!
//! Al cerrarse, el cliente ya ha retirado su superficie: se sigue dibujando la última textura que mostró.

use crate::backend::{dock_stack_anim_state, PopupArrowDraw, DOCK_STACK_ANIM_DURATION_MS};
use malus_de_common::config::DockPosition;
use smithay::backend::renderer::element::surface::{WaylandSurfaceRenderElement, WaylandSurfaceTexture};
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer, GlesTexture};
use smithay::utils::{Buffer, Physical, Point, Rectangle, Scale, Size, Transform};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const OPEN: Duration = Duration::from_millis(220);
const CLOSE_BUBBLE: Duration = Duration::from_millis(120);
const CLOSE_MENU: Duration = Duration::from_millis(150);
/// Apertura de un menú sin pico: breve, para que no retrase a quien lo usa.
const OPEN_MENU: Duration = Duration::from_millis(170);
/// Escala con la que empieza a abrirse un menú.
const MENU_START_SCALE: f64 = 0.95;
/// Fracción de la apertura en la que el menú alcanza su opacidad completa.
const MENU_FADE_END: f64 = 0.55;
/// Lo que se espera a que el cliente diga dónde cae el pico antes de abrir un globo desde su centro.
const TIP_WAIT: Duration = Duration::from_millis(60);

/// Lo que tarda en abrirse o cerrarse un menú del Dock: lo mismo que una carpeta.
const DOCK: Duration = Duration::from_millis(DOCK_STACK_ANIM_DURATION_MS as u64);
/// Fracción de la apertura en la que un menú del Dock aún no se ve.
const DOCK_HIDDEN: f64 = 0.03;

/// Tamaño (desde el punto de anclaje) y opacidad de un globo en un fotograma.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub scale: f64,
    pub alpha: f32,
    /// Lo que se hunde hacia el Dock, en px lógicos.
    pub sink: f64,
}

/// Cómo se mueve un globo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Bubble,
    Menu,
    Dock,
}

fn progress(elapsed: Duration, total: Duration) -> f64 {
    (elapsed.as_secs_f64() / total.as_secs_f64()).min(1.0)
}

/// Pose al abrirse; `None` cuando ya está en su sitio.
fn opening(elapsed: Duration, style: Style) -> Option<Pose> {
    match style {
        Style::Bubble if elapsed < OPEN => {
            let k = 1.0 - (1.0 - progress(elapsed, OPEN)).powi(2);
            Some(Pose { scale: k, alpha: k as f32, sink: 0.0 })
        }
        Style::Menu if elapsed < OPEN_MENU => Some(menu_open_pose(progress(elapsed, OPEN_MENU))),
        Style::Dock if elapsed < DOCK => Some(dock_pose(progress(elapsed, DOCK))),
        _ => None,
    }
}

/// Un menú abierto en la fracción `t`: zoom con frenado cúbico desde `MENU_START_SCALE` y fundido.
fn menu_open_pose(t: f64) -> Pose {
    let k = 1.0 - (1.0 - t).powi(3);
    let a = (t / MENU_FADE_END).min(1.0);
    Pose {
        scale: MENU_START_SCALE + (1.0 - MENU_START_SCALE) * k,
        alpha: (a * a * (3.0 - 2.0 * a)) as f32,
        sink: 0.0,
    }
}

/// Pose al cerrarse; `None` cuando ya no se ve.
fn closing(elapsed: Duration, style: Style) -> Option<Pose> {
    let total = match style {
        Style::Bubble => CLOSE_BUBBLE,
        Style::Menu => CLOSE_MENU,
        Style::Dock => DOCK,
    };
    if elapsed >= total {
        return None;
    }
    let t = progress(elapsed, total);
    Some(match style {
        Style::Bubble => {
            let k = 1.0 - t * t;
            Pose { scale: k, alpha: k as f32, sink: 0.0 }
        }
        Style::Menu => Pose { scale: 1.0, alpha: (1.0 - t) as f32, sink: 0.0 },
        Style::Dock => dock_pose(1.0 - t),
    })
}

/// Un menú del Dock abierto en la fracción `t`, con la curva de las carpetas.
fn dock_pose(t: f64) -> Pose {
    let (scale, sink) = dock_stack_anim_state(t);
    Pose { scale, alpha: if t < DOCK_HIDDEN { 0.0 } else { 1.0 }, sink }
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
    /// Lado del Dock del que sale, si es suyo.
    dock: Option<DockPosition>,
    /// Escala de la pantalla.
    scale: f64,
    /// El compositor le da sombra, desenfoque y esquinas (no es un menú de cristal ni uno sin estilo).
    styled: bool,
}

impl Shown {
    fn new(popup: &Popup<'_>, scale: f64) -> Self {
        let pieces = popup
            .elems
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
        Self { pieces, body: popup.body, arrow: popup.arrow, dock: popup.dock, scale, styled: popup.styled }
    }

    fn style(&self) -> Style {
        match self.dock {
            Some(_) => Style::Dock,
            None if self.arrow.strip.size.h > 0 => Style::Bubble,
            None => Style::Menu,
        }
    }

    /// La punta del pico; si no se sabe dónde cae, el centro del borde superior. En los del Dock, el
    /// centro del borde que mira hacia él.
    fn anchor(&self) -> Point<f64, Physical> {
        if let Some(side) = self.dock {
            let (loc, size) = (self.body.loc.to_f64(), self.body.size.to_f64());
            return match side {
                DockPosition::Bottom => (loc.x + size.w * 0.5, loc.y + size.h),
                DockPosition::Left => (loc.x, loc.y + size.h * 0.5),
                DockPosition::Right => (loc.x + size.w, loc.y + size.h * 0.5),
            }
            .into();
        }
        let tip = self.arrow.outline.map(|o| o[o.len() / 2]);
        let [x, y] = tip.unwrap_or([self.body.size.w as f32 * 0.5, -(self.arrow.strip.size.h as f32)]);
        (f64::from(self.body.loc.x) + f64::from(x), f64::from(self.body.loc.y) + f64::from(y)).into()
    }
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

/// Un globo de este fotograma.
pub struct Popup<'a> {
    pub root: &'a Id,
    pub elems: &'a [WaylandSurfaceRenderElement<GlesRenderer>],
    pub body: Rectangle<i32, Physical>,
    pub arrow: PopupArrowDraw,
    /// Lado de la pantalla en el que está el Dock, si el globo es suyo.
    pub dock: Option<DockPosition>,
    /// Lleva los efectos del compositor (sombra, desenfoque y esquinas redondeadas).
    pub styled: bool,
}

/// Globos de una pantalla que se abren o se cierran.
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
            let shown = Shown::new(&popup, scale);
            let style = shown.style();
            let old = before.remove(&id);
            let seen_at = old.as_ref().map_or(now, |l| l.seen_at);
            let ready = style != Style::Bubble || shown.arrow.outline.is_some() || now.duration_since(seen_at) >= TIP_WAIT;
            let live = Live {
                opened_at: old.as_ref().and_then(|l| l.opened_at).or(ready.then_some(now)),
                settled: old.as_ref().is_some_and(|l| l.settled),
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
            live.settled |= live.opened_at.is_some_and(|t| opening(now.duration_since(t), live.shown.style()).is_none());
        }
        self.closing.retain(|(shown, at)| closing(now.duration_since(*at), shown.style()).is_some());
    }

    /// Si el globo de `elems` se está abriendo, cómo dibujarlo ahora.
    pub fn opening(&self, elems: &[WaylandSurfaceRenderElement<GlesRenderer>], now: Instant) -> Option<Drawn<'_>> {
        let live = self.live.get(elems.first()?.id()).filter(|l| !l.settled)?;
        let style = live.shown.style();
        let mut pose = match live.opened_at {
            Some(at) => opening(now.duration_since(at), style)?,
            None => Pose { scale: 0.0, alpha: 0.0, sink: 0.0 },
        };
        // «Reducir movimiento»: el menú solo se funde, sin zoom.
        if style == Style::Menu && crate::state::is_reduced_motion() {
            pose.scale = 1.0;
        }
        Some(Drawn { shown: &live.shown, pose })
    }

    /// Los que se están cerrando, del más antiguo al más reciente.
    pub fn closing(&self, now: Instant) -> impl Iterator<Item = Drawn<'_>> {
        self.closing.iter().filter_map(move |(shown, at)| {
            closing(now.duration_since(*at), shown.style()).map(|pose| Drawn { shown, pose })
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

    /// El cristal (relleno, filo y sombra) lo dibuja el compositor, no el cliente.
    pub fn has_glass(&self) -> bool {
        self.shown.arrow.glass
    }

    /// Un globo normal al que el compositor añade sombra, desenfoque y esquinas.
    pub fn is_styled(&self) -> bool {
        self.shown.styled
    }

    /// Intensidad de la sombra de un menú del Dock: crece con él.
    pub fn shadow(&self) -> f32 {
        ((self.pose.scale - 0.18) / 0.82).clamp(0.0, 1.0) as f32
    }

    pub fn body(&self) -> Rectangle<i32, Physical> {
        self.place(self.shown.body)
    }

    /// `rect` con el tamaño y en el sitio de este fotograma.
    fn place(&self, rect: Rectangle<i32, Physical>) -> Rectangle<i32, Physical> {
        let mut rect = scale_rect(rect, self.shown.anchor(), self.pose.scale);
        let sink = (self.pose.sink * self.shown.scale).round() as i32;
        match self.shown.dock {
            Some(DockPosition::Bottom) => rect.loc.y += sink,
            Some(DockPosition::Left) => rect.loc.x -= sink,
            Some(DockPosition::Right) => rect.loc.x += sink,
            None => {}
        }
        rect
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
        self.draw_content_clipped(frame, None, 0);
    }

    /// Igual que [`Drawn::draw_content`], recortando el cuerpo con esquinas de `radius` px si hay
    /// `shader` y el globo no lleva pico (la flecha sobresale del cuerpo y no se recorta).
    pub fn draw_content_clipped(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        shader: Option<&crate::window_corners::WindowSquircleShader>,
        radius: i32,
    ) {
        let body = self.body();
        let clip = shader.filter(|_| radius > 0 && self.shown.arrow.strip.size.h == 0);
        for piece in &self.shown.pieces {
            let dst = self.place(piece.dst);
            if let Some(shader) = clip {
                shader.apply_clip_to_frame(frame, dst.size, body.loc - dst.loc, body.size, radius);
            }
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
            if clip.is_some() {
                frame.clear_tex_program_override();
            }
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
            let got = opening(Duration::from_secs_f64((i + 1) as f64 / 60.0), Style::Bubble).unwrap().scale;
            assert!((got - want).abs() < 0.06, "fotograma {}: {got:.2} y en Finder {want}", i + 1);
        }
        assert_eq!(opening(OPEN, Style::Bubble), None);
        let mut last = 1.0;
        for ms in (0..120).step_by(16) {
            let pose = closing(MS(ms), Style::Bubble).unwrap();
            assert!(pose.scale <= last && pose.scale > 0.0);
            last = pose.scale;
        }
        assert_eq!(closing(CLOSE_BUBBLE, Style::Bubble), None);
    }

    #[test]
    fn a_plain_menu_zooms_and_fades_in_then_only_fades_out() {
        let start = opening(MS(0), Style::Menu).unwrap();
        assert!((start.scale - MENU_START_SCALE).abs() < 1e-9);
        assert_eq!(start.alpha, 0.0);
        let mut last = start;
        for ms in (16..170).step_by(16) {
            let pose = opening(MS(ms), Style::Menu).unwrap();
            assert!(pose.scale >= last.scale && pose.alpha >= last.alpha);
            assert!(pose.scale <= 1.0 && pose.alpha <= 1.0);
            last = pose;
        }
        let faded = opening(OPEN_MENU.mul_f64(MENU_FADE_END), Style::Menu).unwrap();
        assert_eq!(faded.alpha, 1.0);
        assert!(faded.scale > 0.99);
        assert_eq!(opening(OPEN_MENU, Style::Menu), None);
        let half = closing(CLOSE_MENU / 2, Style::Menu).unwrap();
        assert_eq!(half.scale, 1.0);
        assert!((half.alpha - 0.5).abs() < 0.01);
        assert_eq!(closing(CLOSE_MENU, Style::Menu), None);
    }

    #[test]
    fn a_dock_menu_moves_like_a_folder() {
        for ms in [16, 60, 120, 200] {
            let t = ms as f64 / DOCK_STACK_ANIM_DURATION_MS;
            let open = opening(MS(ms), Style::Dock).unwrap();
            assert_eq!((open.scale, open.sink), dock_stack_anim_state(t));
            // Se cierra por el mismo camino, al revés.
            let close = closing(DOCK - MS(ms), Style::Dock).unwrap();
            assert!((close.scale - open.scale).abs() < 1e-6 && (close.sink - open.sink).abs() < 1e-6);
        }
        assert_eq!(opening(MS(0), Style::Dock).unwrap().alpha, 0.0);
        assert_eq!(opening(DOCK, Style::Dock), None);
        assert_eq!(closing(DOCK, Style::Dock), None);
    }

    #[test]
    fn a_dock_menu_comes_out_of_its_side() {
        let body = Rectangle::new((500, 300).into(), (400, 200).into());
        for side in [DockPosition::Bottom, DockPosition::Left, DockPosition::Right] {
            let arrow = PopupArrowDraw {
                strip: Rectangle::new(body.loc, (0, 0).into()),
                radius: 44.0,
                outline: None,
                glass: true,
            };
            let shown = Shown { pieces: Vec::new(), body, arrow, dock: Some(side), scale: 2.0, styled: false };
            for t in [0.1, 0.5, 0.9] {
                let drawn = Drawn { shown: &shown, pose: dock_pose(t) };
                let (s, sink) = dock_stack_anim_state(t);
                let want = crate::backend::animate_dock_stack_blur_rect(body, s, sink * 2.0, side);
                let (got, near) = (drawn.body(), |a: i32, b: i32| (a - b).abs() <= 1);
                assert!(near(got.loc.x, want.loc.x) && near(got.loc.y, want.loc.y), "{side:?} {t}: {got:?} {want:?}");
                assert!(near(got.size.w, want.size.w) && near(got.size.h, want.size.h));
                assert!((drawn.radius() - 44.0 * s as f32).abs() < 0.01);
            }
        }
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

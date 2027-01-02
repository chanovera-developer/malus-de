//! Efecto de gelatina para capas flotantes arrastrables (teclado de accesibilidad en pantalla).
//!
//! Igual que los widgets del escritorio ([`super::tiles`]), deforma con la misma malla de Bézier
//! 4×4 tanto la tarjeta de cristal líquido (`cc_glass`) como el contenido GTK de la capa. Al estar
//! encima de cualquier ventana, guarda y restaura píxel a píxel el fondo tras el cristal antes de
//! dibujar la versión doblada.

use std::time::Instant;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::surface::{
    WaylandSurfaceRenderElement, WaylandSurfaceTexture,
};
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::{Offscreen, Texture};
use smithay::desktop::LayerMap;
use smithay::utils::{Logical, Physical, Rectangle, Size, Transform};

use super::{Mesh, Vec2, POINTS};
use crate::blur::GaussianBlur;
use crate::cc_glass::Scene;
use crate::stage_draw::{Painter, Quad};
use crate::state::MalusState;

pub const OSK_NAMESPACE: &str = "malus-onscreen-keyboard";

type Px = Rectangle<i32, Physical>;

/// Estado de gelatina de una capa flotante mientras se mueve o todavía vibra.
#[derive(Debug)]
pub(super) struct JellyOverlay {
    namespace: &'static str,
    output: String,
    rect: Rectangle<i32, Logical>,
    mesh: Mesh,
    held: bool,
    last_tick: Option<Instant>,
    glass: Option<GlesTexture>,
    bg: Option<GlesTexture>,
}

impl JellyOverlay {
    fn new(namespace: &'static str, output: &str, rect: Rectangle<i32, Logical>) -> Self {
        let mut mesh = Mesh::new((0.5, 0.5), rect.size.to_f64());
        mesh.pin = 0.0;
        Self {
            namespace,
            output: output.to_owned(),
            rect,
            mesh,
            held: false,
            last_tick: None,
            glass: None,
            bg: None,
        }
    }

    pub(super) fn is_moving(&self) -> bool {
        !self.mesh.is_still()
    }

    fn place(&mut self, output: &str, rect: Rectangle<i32, Logical>, grab: Option<Vec2>) {
        if let Some(grab) = grab.filter(|_| !self.held) {
            self.mesh.hold(grab, rect.size.to_f64());
        }
        self.held = grab.is_some();
        if self.output != output {
            self.output = output.to_owned();
        } else {
            let step = rect.loc - self.rect.loc;
            self.mesh.follow((f64::from(step.x), f64::from(step.y)));
        }
        self.rect = rect;
    }
}

impl MalusState {
    fn jelly_overlay_enabled(&self) -> bool {
        self.desktop_dock_cfg.jelly_windows
            && !self.expose.active
            && !crate::state::is_reduced_motion()
    }

    pub(super) fn tick_jelly_overlays(&mut self, now: Instant) {
        if !self.jelly_overlay_enabled() {
            self.jelly.overlays.clear();
            return;
        }
        let strength = self.desktop_dock_cfg.jelly_strength();
        let following = self.shelf.is_following();
        self.jelly.overlays.retain_mut(|ov| {
            ov.held &= following;
            let dt = ov
                .last_tick
                .map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
            ov.last_tick = Some(now);
            ov.mesh.advance(dt, ov.held, strength);
            if ov.mesh.is_still() {
                ov.mesh.rest();
                ov.last_tick = None;
                ov.glass = None;
                ov.bg = None;
            }
            true
        });
    }
}

/// Fotograma doblado del teclado en pantalla (cristal + teclas).
pub struct BentOverlay {
    element_id: Id,
    rect: Px,
    radius: f32,
    points: [[f32; 2]; POINTS],
    content: Quad,
    glass: Option<(Scene, GlesTexture, GlesTexture)>,
}

impl BentOverlay {
    pub fn holds(&self, id: &Id) -> bool {
        self.element_id == *id
    }

    pub fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        painter: &Painter,
        blur: Option<&mut GaussianBlur>,
        screen: Size<i32, Physical>,
    ) {
        let projection = *frame.projection();
        if let (Some((scene, glass_tex, bg_tex)), Some(blur)) = (&self.glass, blur) {
            let zone = scene.region(screen);
            if zone.size.w > 0 && zone.size.h > 0 {
                let _ = frame.with_context(|gl| unsafe {
                    crate::glass_cache::store_region(gl, bg_tex, zone);
                    blur.capture_background_region(gl, &projection, screen, zone);
                    blur.render_control_center(gl, &projection, screen, scene);
                    crate::glass_cache::store_region(gl, glass_tex, self.rect);
                    crate::glass_cache::restore_region(gl, bg_tex, zone);
                });
                let quad = Quad::cut_out(glass_tex.clone(), self.rect, self.points, self.radius);
                painter.paint(frame, &projection, screen, None, &quad);
            }
        }
        painter.paint(frame, &projection, screen, None, &self.content);
    }
}

fn ensure_tex(slot: &mut Option<GlesTexture>, renderer: &mut GlesRenderer, size: Size<i32, Physical>) -> Option<GlesTexture> {
    if size.w <= 0 || size.h <= 0 {
        return None;
    }
    let fits = slot.as_ref().is_some_and(|t| {
        let s = t.size();
        (s.w, s.h) == (size.w, size.h)
    });
    if !fits {
        *slot = renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into()).ok();
    }
    slot.clone()
}

/// Prepara la deformación de gelatina de `malus-onscreen-keyboard` en `output`, si se está moviendo.
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    state: &mut MalusState,
    renderer: &mut GlesRenderer,
    (output, layers, output_geo): (&str, &LayerMap, Rectangle<i32, Logical>),
    screen: Size<i32, Physical>,
    scale: f64,
    is_dark: bool,
    blur_has_glass: bool,
    upper: &[WaylandSurfaceRenderElement<GlesRenderer>],
) -> Option<BentOverlay> {
    if !state.jelly_overlay_enabled() {
        return None;
    }
    let layer = layers.layers().find(|l| l.namespace() == OSK_NAMESPACE)?;
    let geo = layers.layer_geometry(layer)?;
    if geo.size.w < 4 || geo.size.h < 4 {
        return None;
    }

    let grab = state.shelf.is_following().then(|| {
        let ptr = state.last_pointer_location.unwrap_or_default();
        let local_x = ptr.x - f64::from(output_geo.loc.x + geo.loc.x);
        let local_y = ptr.y - f64::from(output_geo.loc.y + geo.loc.y);
        (
            (local_x / f64::from(geo.size.w)).clamp(0.0, 1.0),
            (local_y / f64::from(geo.size.h)).clamp(0.0, 1.0),
        )
    });

    let known = state.jelly.overlays.iter().position(|o| o.namespace == OSK_NAMESPACE);
    let idx = known.unwrap_or_else(|| {
        state.jelly.overlays.push(JellyOverlay::new(OSK_NAMESPACE, output, geo));
        state.jelly.overlays.len() - 1
    });
    state.jelly.overlays[idx].place(output, geo, grab);

    if !state.jelly.overlays[idx].is_moving() || !state.stage.painter.is_ready(renderer) {
        return None;
    }

    let element_id = Id::from_wayland_resource(layer.wl_surface());
    let element = upper.iter().find(|e| *e.id() == element_id)?;
    let WaylandSurfaceTexture::Texture(sheet) = element.texture() else { return None };
    if element.transform() != Transform::Normal {
        return None;
    }

    let strength = state.desktop_dock_cfg.jelly_strength();
    let rect: Px = geo.to_f64().to_physical(scale).to_i32_round();
    let points = state.jelly.overlays[idx]
        .mesh
        .shape(geo.size.to_f64(), strength)
        .map(|(x, y)| [(x * scale) as f32, (y * scale) as f32]);

    let whole = element.geometry(scale.into());
    let (src, of) = (element.src(), sheet.size());
    let (kx, ky) = (
        src.size.w / f64::from(whole.size.w.max(1)),
        src.size.h / f64::from(whole.size.h.max(1)),
    );
    let crop = [
        ((src.loc.x + f64::from(rect.loc.x - whole.loc.x) * kx) / f64::from(of.w)) as f32,
        ((src.loc.y + f64::from(rect.loc.y - whole.loc.y) * ky) / f64::from(of.h)) as f32,
        (kx / f64::from(of.w)) as f32,
        (ky / f64::from(of.h)) as f32,
    ];

    let cards = state.banner_glass(layer.wl_surface()).map(|c| c.to_vec());
    let radius = cards
        .as_ref()
        .and_then(|c| c.first())
        .map_or((26.0 * scale) as f32, |r| r.radius * scale as f32);

    let glass = if blur_has_glass {
        cards.as_deref().and_then(|regions| {
            let scene = Scene::banners(&[(rect, regions)], screen, scale, is_dark)?;
            let zone = scene.region(screen);
            let ov = &mut state.jelly.overlays[idx];
            let glass_tex = ensure_tex(&mut ov.glass, renderer, rect.size)?;
            let bg_tex = ensure_tex(&mut ov.bg, renderer, zone.size)?;
            Some((scene, glass_tex, bg_tex))
        })
    } else {
        None
    };

    Some(BentOverlay {
        element_id,
        rect,
        radius,
        points,
        content: Quad::cropped(sheet.clone(), rect, points, crop, radius, 0.0, element.alpha()),
        glass,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (660, 240).into())
    }

    #[test]
    fn dragged_osk_bends_and_settles_after_release() {
        let mut ov = JellyOverlay::new(OSK_NAMESPACE, "eDP-1", rect(200, 400));
        ov.place("eDP-1", rect(200, 400), None);
        assert!(!ov.is_moving());

        for i in 1..=10 {
            ov.place("eDP-1", rect(200 + 24 * i, 400), Some((0.5, 0.1)));
            ov.mesh.advance(1.0 / 60.0, ov.held, 0.45);
        }
        assert!(ov.is_moving());
        let shape = ov.mesh.shape(rect(0, 0).size.to_f64(), 0.45);
        assert!(shape[POINTS - 1].0 < -3.0, "{shape:?}");

        for _ in 0..200 {
            ov.place("eDP-1", rect(440, 400), None);
            ov.mesh.advance(1.0 / 60.0, ov.held, 0.45);
        }
        assert!(!ov.is_moving());
    }
}

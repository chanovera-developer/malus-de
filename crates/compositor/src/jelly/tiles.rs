//! Los widgets del escritorio, también de gelatina al moverlos.
//!
//! Comparten la ventana del shell, así que no se pueden fotografiar uno a uno: su contenido se recorta de
//! esa ventana y su cristal se copia de la pantalla recién dibujado. Las dos imágenes se doblan igual.

use std::time::Instant;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::surface::{WaylandSurfaceRenderElement, WaylandSurfaceTexture};
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::gles::{GlesFrame, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::draw_render_elements;
use smithay::backend::renderer::{Offscreen, Texture};
use smithay::desktop::LayerMap;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size, Transform};

use super::{Mesh, Vec2, POINTS};
use crate::blur::GaussianBlur;
use crate::desktop_widgets::DeskTile;
use crate::stage_draw::{Painter, Quad};
use crate::state::MalusState;
use crate::wallpaper::CompositorWallpaper;

/// Lo que sobresale el «−» de un widget al editarlos, en píxeles lógicos.
const BADGE: i32 = 8;

type Px = Rectangle<i32, Physical>;

/// Un widget que se mueve o todavía vibra.
#[derive(Debug)]
pub(super) struct JellyTile {
    /// El del widget.
    id: u32,
    output: String,
    /// Dónde está en lo último que ha pintado el shell, relativo a su pantalla.
    rect: Rectangle<i32, Logical>,
    mesh: Mesh,
    held: bool,
    last_tick: Option<Instant>,
    /// Copia de su cristal.
    glass: Option<GlesTexture>,
}

impl JellyTile {
    fn new(id: u32, output: &str, rect: Rectangle<i32, Logical>) -> Self {
        let mut mesh = Mesh::new((0.5, 0.5), rect.size.to_f64());
        mesh.pin = 0.0;
        Self { id, output: output.to_owned(), rect, mesh, held: false, last_tick: None, glass: None }
    }

    pub(super) fn is_moving(&self) -> bool {
        !self.mesh.is_still()
    }

    /// El shell lo ha pintado en `rect` de la pantalla `output`; `grab` es por dónde lo lleva el puntero.
    fn place(&mut self, output: &str, rect: Rectangle<i32, Logical>, grab: Option<Vec2>) {
        if let Some(grab) = grab.filter(|_| !self.held) {
            self.mesh.hold(grab, rect.size.to_f64());
        }
        self.held = grab.is_some();
        if self.output != output {
            // Sigue vibrando en la otra, pero el cambio de coordenadas no es un tirón.
            self.output = output.to_owned();
        } else {
            let step = rect.loc - self.rect.loc;
            self.mesh.follow((f64::from(step.x), f64::from(step.y)));
        }
        self.rect = rect;
    }
}

impl MalusState {
    fn jelly_tiles_enabled(&self) -> bool {
        self.desktop_dock_cfg.jelly_windows && !self.expose.active && !crate::state::is_reduced_motion()
    }

    /// Avanza los muelles de los widgets.
    pub(super) fn tick_jelly_tiles(&mut self, now: Instant) {
        if !self.jelly_tiles_enabled() {
            self.jelly.tiles.clear();
            return;
        }
        let strength = self.desktop_dock_cfg.jelly_strength();
        let widgets = &self.desktop_widgets;
        self.jelly.tiles.retain_mut(|tile| {
            if !widgets.widgets(&tile.output).iter().any(|w| w.id == tile.id) {
                return false;
            }
            tile.held &= widgets.held(&tile.output).is_some_and(|h| h.id == tile.id);
            // Tras estar quieto, el tiempo empieza a contar en este fotograma.
            let dt = tile.last_tick.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
            tile.last_tick = Some(now);
            tile.mesh.advance(dt, tile.held, strength);
            if tile.mesh.is_still() {
                tile.mesh.rest();
                tile.last_tick = None;
                tile.glass = None;
            }
            true
        });
    }

    /// Sigue a los widgets de una pantalla. Va justo antes de dibujar: el shell puede haber pintado otro
    /// fotograma después de avanzar los muelles, y se recortaría donde estaban antes.
    fn follow_jelly_tiles(&mut self, output: &str, layers: &LayerMap) {
        if !self.jelly_tiles_enabled() || self.desktop_widgets.widgets(output).is_empty() {
            return;
        }
        let at = layers
            .layers()
            .find(|l| l.namespace() == crate::desktop_widgets::NAMESPACE)
            .and_then(|l| layers.layer_geometry(l))
            .map(|g| g.loc)
            .unwrap_or_default();
        let painted: Vec<_> = crate::desktop_widgets::input_spots(layers)
            .unwrap_or_default()
            .into_iter()
            .map(|r| Rectangle::new(r.loc + at, r.size))
            .collect();
        let held = self.desktop_widgets.held(output);
        for id in self.desktop_widgets.widgets(output).iter().map(|w| w.id) {
            let Some(rect) = self.desktop_widgets.shown_at(output, id, &painted) else { continue };
            let grab = held.filter(|h| h.id == id).map(|h| (h.grab[0], h.grab[1]));
            let known = self.jelly.tiles.iter().position(|t| t.id == id);
            // Al pasar de una pantalla a otra está un momento en las dos: vale la que lo lleva.
            if grab.is_none() && known.is_some_and(|i| self.jelly.tiles[i].held && self.jelly.tiles[i].output != output) {
                continue;
            }
            let i = known.unwrap_or_else(|| {
                self.jelly.tiles.push(JellyTile::new(id, output, rect));
                self.jelly.tiles.len() - 1
            });
            self.jelly.tiles[i].place(output, rect, grab);
        }
    }
}

struct BentTile {
    /// El de su cristal, si lo dibuja el compositor.
    glass: Option<(Id, GlesTexture)>,
    rect: Px,
    radius: f32,
    points: [[f32; 2]; POINTS],
    /// Su contenido, dentro de la ventana del shell.
    content: Quad,
    /// Lo que ocupa ese contenido, con el «−».
    spot: Px,
}

/// Los widgets deformados de una pantalla en un fotograma.
#[derive(Default)]
pub struct BentTiles {
    tiles: Vec<BentTile>,
    /// Dónde va la ventana del shell entre las capas de abajo.
    layer: usize,
}

/// Prepara los widgets que se doblan en este fotograma. `layers` es el mapa de capas de su pantalla, y `lower` son las capas de abajo, ya listas para dibujar.
pub fn prepare(
    state: &mut MalusState,
    renderer: &mut GlesRenderer,
    (output, layers): (&str, &LayerMap),
    layer: Option<&Id>,
    scale: f64,
    glass: &[DeskTile],
    lower: &[WaylandSurfaceRenderElement<GlesRenderer>],
) -> BentTiles {
    let mut bent = BentTiles::default();
    state.follow_jelly_tiles(output, layers);
    if !state.jelly.tiles.iter().any(|t| t.output == output && t.is_moving()) || !state.stage.painter.is_ready(renderer) {
        return bent;
    }
    let Some(at) = layer.and_then(|id| lower.iter().position(|e| e.id() == id)) else { return bent };
    let element = &lower[at];
    let WaylandSurfaceTexture::Texture(sheet) = element.texture() else { return bent };
    if element.transform() != Transform::Normal {
        return bent;
    }
    bent.layer = at;
    let whole = element.geometry(scale.into());
    let (src, of) = (element.src(), sheet.size());
    let badge = if state.widget_sheet.is_shown() { BADGE } else { 0 };
    let strength = state.desktop_dock_cfg.jelly_strength();
    for tile in state.jelly.tiles.iter_mut().filter(|t| t.output == output && t.is_moving()) {
        let rect: Px = tile.rect.to_f64().to_physical(scale).to_i32_round();
        let points = tile
            .mesh
            .shape(tile.rect.size.to_f64(), strength)
            .map(|(x, y)| [(x * scale) as f32, (y * scale) as f32]);
        // De los píxeles del widget a la imagen de la ventana entera.
        let (kx, ky) = (src.size.w / f64::from(whole.size.w.max(1)), src.size.h / f64::from(whole.size.h.max(1)));
        let crop = [
            ((src.loc.x + f64::from(rect.loc.x - whole.loc.x) * kx) / f64::from(of.w)) as f32,
            ((src.loc.y + f64::from(rect.loc.y - whole.loc.y) * ky) / f64::from(of.h)) as f32,
            (kx / f64::from(of.w)) as f32,
            (ky / f64::from(of.h)) as f32,
        ];
        let pad = (f64::from(badge) * scale).round() as i32;
        let spot = Rectangle::new(rect.loc - Point::from((pad, pad)), rect.size + Size::from((2 * pad, 2 * pad)));
        let widget = state.desktop_widgets.widgets(output).iter().find(|w| w.id == tile.id);
        let (index, radius) = (widget.and_then(|w| w.glass), widget.map_or(0.0, |w| w.radius * scale as f32));
        let own = index.and_then(|i| state.desktop_widgets.glass_id(output, i));
        let glass = own.and_then(|id| glass.iter().find(|g| g.id == id)).and_then(|g| {
            let size = g.scene.tiles[0].rect.size;
            // Mientras aparece mide menos que su sitio.
            if size != rect.size {
                return None;
            }
            let fits = tile.glass.as_ref().is_some_and(|t| {
                let of = t.size();
                (of.w, of.h) == (size.w, size.h)
            });
            if !fits {
                tile.glass = renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into()).ok();
            }
            Some((g.id.clone(), tile.glass.clone()?))
        });
        bent.tiles.push(BentTile {
            radius,
            glass,
            rect,
            points,
            content: Quad::cropped(sheet.clone(), rect, points, crop, radius, pad as f32, element.alpha()),
            spot,
        });
    }
    bent
}

impl BentTiles {
    /// Si el cristal `id` se pinta con el widget doblado, y no en su sitio.
    pub fn holds_glass(&self, id: &Id) -> bool {
        self.tiles.iter().any(|t| t.glass.as_ref().is_some_and(|(own, _)| own == id))
    }

    /// Dibuja cada cristal en su sitio, se queda con una copia y devuelve el fondo de pantalla a su lugar.
    pub fn copy_glass(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        screen: Size<i32, Physical>,
        blur: &mut GaussianBlur,
        wallpaper: &CompositorWallpaper,
        glass: &[DeskTile],
    ) {
        let projection = *frame.projection();
        for (id, texture) in self.tiles.iter().filter_map(|t| t.glass.as_ref()) {
            let Some(tile) = glass.iter().find(|g| g.id == *id) else { continue };
            let zone = tile.scene.region(screen);
            let _ = frame.with_context(|gl| {
                blur.capture_background_region(gl, &projection, screen, zone);
                blur.render_control_center(gl, &projection, screen, &tile.scene);
                unsafe { crate::glass_cache::store_region(gl, texture, tile.scene.tiles[0].rect) };
            });
            wallpaper.render(frame, screen, &[zone]);
        }
    }

    /// Dibuja las capas de abajo, con los widgets doblados encima.
    pub fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        painter: &Painter,
        screen: Size<i32, Physical>,
        scale: f64,
        lower: &[WaylandSurfaceRenderElement<GlesRenderer>],
        damage: &[Px],
    ) {
        if self.tiles.is_empty() {
            let _ = draw_render_elements(frame, scale, lower, damage);
            return;
        }
        // La ventana del shell se dibuja sin los que van doblados.
        let rest = Rectangle::subtract_rects_many(damage.iter().copied(), self.tiles.iter().map(|t| t.spot));
        let _ = draw_render_elements(frame, scale, &lower[self.layer + 1..], damage);
        let _ = draw_render_elements(frame, scale, &lower[self.layer..=self.layer], &rest);
        let _ = draw_render_elements(frame, scale, &lower[..self.layer], damage);
        let projection = *frame.projection();
        for tile in &self.tiles {
            if let Some((_, texture)) = &tile.glass {
                let quad = Quad::cut_out(texture.clone(), tile.rect, tile.points, tile.radius);
                painter.paint(frame, &projection, screen, None, &quad);
            }
            painter.paint(frame, &projection, screen, None, &tile.content);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (164, 164).into())
    }

    #[test]
    fn a_carried_widget_bends_and_settles_after_it_is_dropped() {
        let mut tile = JellyTile::new(7, "eDP-1", at(100, 100));
        tile.place("eDP-1", at(100, 100), None);
        assert!(!tile.is_moving());
        for i in 1..=12 {
            tile.place("eDP-1", at(100 + 20 * i, 100), Some((0.2, 0.2)));
            tile.mesh.advance(1.0 / 60.0, tile.held, 0.3);
        }
        assert!(tile.is_moving());
        // Va hacia la derecha: el lado contrario al puntero se queda atrás.
        let shape = tile.mesh.shape(at(0, 0).size.to_f64(), 0.3);
        assert!(shape[super::super::SIDE - 1].0 < -4.0, "{shape:?}");
        for _ in 0..180 {
            tile.place("eDP-1", at(340, 100), None);
            tile.mesh.advance(1.0 / 60.0, tile.held, 0.3);
        }
        assert!(!tile.is_moving());
    }

    #[test]
    fn changing_screens_is_not_a_tug() {
        let mut tile = JellyTile::new(7, "eDP-1", at(1700, 100));
        tile.place("HDMI-A-1", at(4, 100), Some((0.5, 0.5)));
        assert!(!tile.is_moving());
        assert_eq!((tile.output.as_str(), tile.rect), ("HDMI-A-1", at(4, 100)));
    }
}

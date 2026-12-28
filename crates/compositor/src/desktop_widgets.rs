//! Los widgets del escritorio: su ventana la pone el shell (`malus-desktop-widgets`), debajo de las demás.
//! Aquí van su cristal, que se dibuja sobre el fondo de pantalla, y cuándo se ven ellos y los iconos.

use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use malus_de_common::ipc::{GlassRegion, HeldWidget, WidgetSpot};
use smithay::backend::renderer::element::Id;
use smithay::desktop::{layer_map_for_output, LayerMap, LayerSurface};
use smithay::output::Output;
use smithay::utils::{Logical, Physical, Point, Rectangle, Size};
use smithay::wayland::compositor::{with_states, RectangleKind, SurfaceAttributes};
use smithay::wayland::shell::wlr_layer::Layer;

use crate::cc_glass::Scene;
use crate::state::MalusState;

pub const NAMESPACE: &str = "malus-desktop-widgets";
const ICONS_NAMESPACE: &str = "malus-desktop-icons";

/// Un cristal del escritorio, listo para dibujar.
pub struct DeskTile {
    /// Con el que se guarda ya dibujado (`glass_cache`).
    pub id: Id,
    pub region: GlassRegion,
    pub scene: Scene,
}

/// Sitios que se recuerdan de cada widget: el mensaje del shell llega antes que lo que pinta con él.
const TRAIL: usize = 5;
/// Lo que crece la zona de ratón de un widget al editarlos.
const REACH: i32 = 8;

#[derive(Debug, Default)]
struct Placed {
    widgets: Vec<WidgetSpot>,
    held: Option<HeldWidget>,
    /// Por dónde ha pasado cada uno, del más nuevo al más viejo.
    trails: HashMap<u32, VecDeque<Rectangle<i32, Logical>>>,
}

#[derive(Debug, Default)]
pub struct DesktopWidgets {
    glass: HashMap<String, Vec<GlassRegion>>,
    /// Uno por puesto; no cambian mientras dura la sesión.
    ids: HashMap<String, Vec<Id>>,
    placed: HashMap<String, Placed>,
}

impl DesktopWidgets {
    pub fn has_glass(&self) -> bool {
        self.glass.values().any(|g| !g.is_empty())
    }

    pub fn set_glass(
        &mut self,
        output: String,
        regions: Vec<GlassRegion>,
        widgets: Vec<WidgetSpot>,
        held: Option<HeldWidget>,
    ) {
        let placed = self.placed.entry(output.clone()).or_default();
        placed.trails.retain(|id, _| widgets.iter().any(|w| w.id == *id));
        for w in &widgets {
            let [x, y, width, height] = w.rect;
            let rect = Rectangle::new((x, y).into(), (width, height).into());
            let trail = placed.trails.entry(w.id).or_default();
            if trail.front() != Some(&rect) {
                trail.push_front(rect);
                trail.truncate(TRAIL);
            }
        }
        (placed.widgets, placed.held) = (widgets, held);
        let ids = self.ids.entry(output.clone()).or_default();
        while ids.len() < regions.len() {
            ids.push(Id::new());
        }
        self.glass.insert(output, regions);
    }

    pub fn is_empty(&self) -> bool {
        self.placed.values().all(|p| p.widgets.is_empty())
    }

    /// Los widgets de una pantalla.
    pub fn widgets(&self, output: &str) -> &[WidgetSpot] {
        self.placed.get(output).map_or(&[], |p| &p.widgets)
    }

    pub fn held(&self, output: &str) -> Option<HeldWidget> {
        self.placed.get(output)?.held
    }

    /// Con el que se guarda el cristal número `index` (ver [`DeskTile::id`]).
    pub fn glass_id(&self, output: &str, index: usize) -> Option<Id> {
        self.ids.get(output)?.get(index).cloned()
    }

    /// Dónde está el widget en lo último que ha pintado el shell. Lo dice su zona de ratón (`painted`), que
    /// llega con el dibujo: el mensaje suele ir un fotograma por delante.
    pub fn shown_at(&self, output: &str, id: u32, painted: &[Rectangle<i32, Logical>]) -> Option<Rectangle<i32, Logical>> {
        let trail = self.placed.get(output)?.trails.get(&id)?;
        let holds = |r: Rectangle<i32, Logical>| r.subtract_rects(painted.iter().copied()).is_empty();
        let wide = |r: Rectangle<i32, Logical>| {
            Rectangle::new(r.loc - Point::from((REACH, REACH)), r.size + Size::from((2 * REACH, 2 * REACH)))
        };
        let found = trail.iter().find(|r| holds(wide(**r))).or_else(|| trail.iter().find(|r| holds(**r)));
        found.or(trail.front()).copied()
    }

    /// Con la ventana en la esquina de la pantalla y a opacidad `alpha`.
    fn tiles(&self, output: &str, screen: Size<i32, Physical>, scale: f64, alpha: f32) -> Vec<DeskTile> {
        let (Some(regions), Some(ids)) = (self.glass.get(output), self.ids.get(output)) else { return Vec::new() };
        let to_px = |v: i32| (f64::from(v) * scale).round() as i32;
        regions
            .iter()
            .zip(ids)
            .filter(|(r, _)| r.width >= 4 && r.height >= 4)
            .filter_map(|(r, id)| {
                let mut region = *r;
                region.fade = 1.0 - (1.0 - r.fade.clamp(0.0, 1.0)) * alpha;
                let rect = Rectangle::new((to_px(r.x), to_px(r.y)).into(), (to_px(r.width), to_px(r.height)).into());
                let shown = 1.0 - region.fade;
                (shown > 0.002 && rect.overlaps(Rectangle::from_size(screen))).then(|| DeskTile {
                    id: id.clone(),
                    region,
                    scene: Scene::balloon(rect, r.radius * scale as f32, r.exponent.unwrap_or(4.2), shown, scale, 1.0)
                        .cleared(r.clear),
                })
            })
            .collect()
    }
}

/// La capa que hay en un punto de la pantalla. La de los widgets la llena, pero solo cuenta en ellos: se mira
/// aparte, y antes que la de los iconos, que también la llena.
pub fn layers_under(map: &LayerMap, layer: Layer, point: Point<f64, Logical>, widgets_shown: bool) -> Vec<LayerSurface> {
    let holds = |l: &&LayerSurface| {
        let mut bounds = l.bbox_with_popups();
        bounds.loc += map.layer_geometry(l).map(|g| g.loc).unwrap_or_default();
        bounds.to_f64().contains(point)
    };
    let mut found: Vec<LayerSurface> = Vec::new();
    if widgets_shown {
        found.extend(map.layers_on(layer).filter(|l| l.namespace() == NAMESPACE).cloned());
    }
    found.extend(map.layers_on(layer).rev().filter(|l| l.namespace() != NAMESPACE).find(holds).cloned());
    found
}

/// Las zonas de ratón de la ventana de los widgets: solo donde hay alguno.
pub fn input_spots(layers: &LayerMap) -> Option<Vec<Rectangle<i32, Logical>>> {
    let layer = layers.layers().find(|l| l.namespace() == NAMESPACE)?;
    with_states(layer.wl_surface(), |states| {
        let mut state = states.cached_state.get::<SurfaceAttributes>();
        let region = state.current().input_region.as_ref()?;
        Some(region.rects.iter().filter(|(kind, _)| matches!(kind, RectangleKind::Add)).map(|(_, r)| *r).collect())
    })
}

/// Si las ventanas opacas tapan todos los widgets de una pantalla. `layers` es su mapa de capas, y `covers` dice
/// si algo tapa un rectángulo.
pub fn all_covered(layers: &LayerMap, scale: f64, covers: impl Fn(Rectangle<i32, Physical>) -> bool) -> bool {
    let Some(layer) = layers.layers().find(|l| l.namespace() == NAMESPACE) else { return false };
    let at = layers.layer_geometry(layer).map(|g| g.loc).unwrap_or_default();
    let spots = input_spots(layers).unwrap_or_default();
    !spots.is_empty()
        && spots.iter().all(|r| covers(Rectangle::new(r.loc + at, r.size).to_f64().to_physical(scale).to_i32_round()))
}

impl MalusState {
    /// Opacidad de los widgets del escritorio de una pantalla: la que digan los ajustes y el Organizador
    /// visual. Al editarlos se ven siempre.
    pub fn desktop_widgets_alpha(&self, output: &str) -> f32 {
        if self.widget_sheet.is_shown() {
            1.0
        } else if self.stage.is_enabled() {
            self.stage.desktop_widgets_alpha(output)
        } else {
            f32::from(u8::from(self.desktop_dock_cfg.widgets_on_desktop))
        }
    }

    /// Opacidad de una capa del escritorio; `None` si no lo es.
    pub fn desktop_layer_alpha(&self, namespace: &str, output: &str, now: Instant) -> Option<f32> {
        match namespace {
            // El Organizador visual esconde los iconos, y «Editar widgets» también.
            ICONS_NAMESPACE => Some(self.stage.desktop_icons_alpha(output) * self.widget_sheet.icons_alpha(now)),
            NAMESPACE => Some(self.desktop_widgets_alpha(output)),
            _ => None,
        }
    }

    /// Los cristales del escritorio de una pantalla, si los pone el compositor.
    pub fn desktop_glass(&self, output: &Output, screen: Size<i32, Physical>, scale: f64) -> Vec<DeskTile> {
        if !self.desktop_widgets.has_glass() || !self.notifications_cfg.effective_refraction_enabled() {
            return Vec::new();
        }
        // Su ventana puede haberse ido sin avisar, si el shell se reinicia.
        if !layer_map_for_output(output).layers().any(|l| l.namespace() == NAMESPACE) {
            return Vec::new();
        }
        let name = output.name();
        self.desktop_widgets.tiles(&name, screen, scale, self.desktop_widgets_alpha(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(x: i32) -> GlassRegion {
        GlassRegion { x, y: 40, width: 164, height: 164, radius: 44.0, exponent: Some(4.2), ..Default::default() }
    }

    #[test]
    fn each_widget_keeps_its_own_glass() {
        let mut w = DesktopWidgets::default();
        w.set_glass("eDP-1".into(), vec![region(16), region(196)], Vec::new(), None);
        let screen = Size::from((3840, 2160));
        let first = w.tiles("eDP-1", screen, 2.5, 1.0);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].scene.tiles[0].rect, Rectangle::new((40, 100).into(), (410, 410).into()));
        assert!(w.tiles("HDMI-A-1", screen, 1.0, 1.0).is_empty());
        // Al moverlo sigue siendo el mismo, y a medio fundir lleva su opacidad en la clave.
        w.set_glass("eDP-1".into(), vec![region(300)], Vec::new(), None);
        let moved = w.tiles("eDP-1", screen, 2.5, 0.5);
        assert_eq!((moved.len(), moved[0].id == first[0].id), (1, true));
        assert!((moved[0].region.fade - 0.5).abs() < 1e-6 && moved[0].scene.tiles[0].alpha == 0.5);
        assert!(w.tiles("eDP-1", screen, 2.5, 0.0).is_empty());
        // Atenuado, su cristal deja de bajar la luz del fondo.
        w.set_glass("eDP-1".into(), vec![GlassRegion { clear: 1.0, ..region(300) }], Vec::new(), None);
        assert_eq!((moved[0].scene.clear, w.tiles("eDP-1", screen, 2.5, 1.0)[0].scene.clear), (0.0, 1.0));
        w.set_glass("eDP-1".into(), Vec::new(), Vec::new(), None);
        assert!(!w.has_glass());
    }

    /// El mensaje del shell va por delante de lo que pinta: vale el sitio que coincide con su zona de ratón.
    #[test]
    fn a_widget_is_where_it_was_last_painted() {
        let mut w = DesktopWidgets::default();
        let rect = |x: i32, y: i32| Rectangle::<i32, Logical>::new((x, y).into(), (164, 164).into());
        for x in [100, 130, 160] {
            let spot = |id, x| WidgetSpot { id, rect: [x, 100, 164, 164], radius: 22.0, glass: None };
            w.set_glass("eDP-1".into(), Vec::new(), vec![spot(1, 600), spot(2, x)], None);
        }
        let shown = |painted: &[_]| w.shown_at("eDP-1", 2, painted);
        assert_eq!(shown(&[rect(600, 100), rect(130, 100)]), Some(rect(130, 100)));
        // Al editarlos la zona es mayor, y GTK la parte en franjas.
        let bands = [
            Rectangle::new((122, 92).into(), (180, 60).into()),
            Rectangle::new((122, 152).into(), (180, 120).into()),
        ];
        assert_eq!(shown(&bands), Some(rect(130, 100)));
        assert_eq!(shown(&[]), Some(rect(160, 100)));
        assert_eq!(w.shown_at("eDP-1", 3, &[]), None);
    }
}

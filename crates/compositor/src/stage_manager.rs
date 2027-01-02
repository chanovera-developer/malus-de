//! Organizador visual, como el de macOS: una sola aplicación a la vista y las demás en una franja lateral.
//!
//! Las ventanas de la franja están fuera de `Space`, en `minimized_windows`, igual que las minimizadas en
//! el Dock: así Alt+Tab, los espacios, el cierre y la sesión ya saben tratarlas. Con el Organizador
//! activo, todo lo que hay en `minimized_windows` está en la franja y nada en el Dock.
//!
//! Aquí se decide qué va a cada sitio y se mueve; la forma está en `stage_pose` y el dibujo en
//! `stage_draw`.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use malus_de_common::ipc::AppSwitcherItem;
use smithay::backend::renderer::utils::with_renderer_surface_state;
use smithay::desktop::Window;
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Logical, Point, Rectangle, Size, SERIAL_COUNTER};
use smithay::wayland::seat::WaylandFocus;

use crate::stage_pose::{
    capacity, drag_size, drops_into_strip, thumb_pose, thumb_scale, Camera, Pose, Spring, Warp,
    stack, ICON, ICON_PITCH, PILE_SHOWN,
};
use crate::state::MalusState;

/// Del clic a la ventana en su sitio, medido fotograma a fotograma (rad/s).
const FLY: f64 = 20.0;
const HOVER: f64 = 28.0;
const FADE: f64 = 24.0;
/// Hasta dónde hay que alejar el puntero para que la franja vuelva a esconderse.
const PEEK_MARGIN: f64 = 24.0;
const DRAG_THRESHOLD: f64 = 6.0;
const LEFT_BUTTON: u32 = 0x110;
/// Intentos de fotografiar una ventana que aún no tiene contenido.
const MAX_TRIES: u8 = 30;

/// Lo que ocupa un hueco de la franja: las ventanas de una aplicación o un grupo hecho a mano.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    /// De delante atrás.
    ids: Vec<u64>,
    /// Orden de uso: con la franja llena se ven los más recientes.
    used: u64,
}

/// Una ventana que se arrastra: el punto por donde se cogió (de 0 a 1) y dónde está el puntero.
#[derive(Debug, Clone, Copy)]
struct Held {
    grab: Point<f64, Logical>,
    at: Point<f64, Logical>,
}

/// Fotografía de una ventana.
#[derive(Debug, Clone)]
pub struct Shot {
    pub texture: smithay::backend::renderer::gles::GlesTexture,
    /// A tamaño real; si no, reducida para la franja.
    pub full: bool,
    /// Parte de cristal, y el tamaño de la fotografía en el que está medida. El fondo no va en la
    /// imagen: se pone al dibujar, porque cambia por el camino.
    pub glass: Option<(crate::magic_lamp::GenieGlass, Size<i32, smithay::utils::Physical>)>,
}

/// Una ventana de la franja, o de camino.
#[derive(Debug)]
pub struct Sprite {
    pub window: Window,
    pub output: String,
    /// Su sitio, con la barra de título, relativo a la pantalla.
    pub place: Point<f64, Logical>,
    pub size: Size<f64, Logical>,
    /// 0, en la franja; 1, en su sitio.
    pub far: Spring,
    pub turn: Spring,
    pub hover: Spring,
    pub show: Spring,
    middle: Spring,
    depth: Spring,
    /// Lo que encoge para que quepan todas.
    fit: Spring,
    /// Lo que se apartaba de su camino al soltarla, que se va perdiendo.
    offset: (Point<f64, Logical>, Spring),
    held: Option<Held>,
    /// Aplicaciones cuyo icono lleva: solo la primera de cada pila.
    pub icons: Vec<AppSwitcherItem>,
    order: u64,
    pub shot: Option<Shot>,
    pub tries: u8,
}

impl Sprite {
    fn new(window: Window, output: String, far: f64) -> Self {
        Self {
            window,
            output,
            place: Point::default(),
            size: Size::from((1.0, 1.0)),
            far: Spring::at(far, FLY),
            turn: Spring::at(1.0 - far, FLY),
            hover: Spring::at(0.0, HOVER),
            show: Spring::at(1.0, FADE),
            middle: Spring::at(f64::NAN, FLY),
            depth: Spring::at(0.0, FLY),
            fit: Spring::at(1.0, FLY),
            offset: (Point::default(), Spring::at(0.0, FLY)),
            held: None,
            icons: Vec::new(),
            order: 0,
            shot: None,
            tries: 0,
        }
    }

    fn send(&mut self, far: f64) {
        self.far.goal = far;
        self.turn.goal = 1.0 - far;
    }

    fn is_moving(&self) -> bool {
        self.far.is_moving()
            || self.turn.is_moving()
            || self.hover.is_moving()
            || self.show.is_moving()
            || self.middle.is_moving() && !self.middle.x.is_nan()
            || self.depth.is_moving()
            || self.fit.is_moving()
            || self.offset.1.is_moving()
    }

    /// Necesita la fotografía a tamaño real.
    pub fn is_large(&self) -> bool {
        self.held.is_some() || self.far.goal > 0.0 || self.far.x > 0.02
    }

    /// No se puede fotografiar: que siga viéndose la ventana de verdad.
    fn is_blank(&self) -> bool {
        self.shot.is_none() && self.tries >= MAX_TRIES
    }

    /// Camino libre, sin puntero.
    fn path(&self, camera: &Camera, hidden: f64) -> Pose {
        let middle = if self.middle.x.is_nan() { camera.screen.h * 0.5 } else { self.middle.x };
        let thumb = thumb_pose(self.size, camera, middle, self.fit.x, self.depth.x, self.hover.x, hidden);
        Pose::between(thumb, Pose::flat(self.place, self.size, camera), self.far.x, self.turn.x)
    }

    pub fn pose(&self, camera: &Camera, hidden: f64) -> Pose {
        let mut pose = self.path(camera, hidden);
        if let Some(held) = self.held {
            return pose.pinned(held.grab, held.at, self.size, camera);
        }
        let (offset, left) = &self.offset;
        pose.hinge += offset.x * left.x;
        pose.middle += offset.y * left.x;
        pose
    }

    /// La suelta donde está, para que siga desde ahí.
    fn release(&mut self, camera: &Camera, hidden: f64) {
        if self.held.is_none() {
            return;
        }
        let from = self.pose(camera, hidden);
        self.held = None;
        let to = self.path(camera, hidden);
        self.offset.0 = (from.hinge - to.hinge, from.middle - to.middle).into();
        self.offset.1 = Spring::at(1.0, FLY);
        self.offset.1.goal = 0.0;
    }
}

/// La franja de una pantalla.
#[derive(Debug)]
pub struct Strip {
    items: Vec<Item>,
    /// 1, a la vista; 0, escondida tras el borde.
    reveal: Spring,
    /// El puntero la ha sacado del borde.
    peek: bool,
    /// Opacidad de los iconos del escritorio.
    icons: Spring,
    /// Opacidad de los widgets del escritorio.
    widgets: Spring,
    /// Lo que ocupa a lo ancho desde el borde.
    width: f64,
    camera: Camera,
}

impl Strip {
    fn new(camera: Camera) -> Self {
        Self {
            items: Vec::new(),
            reveal: Spring::at(0.0, FLY),
            peek: false,
            icons: Spring::at(1.0, FADE),
            widgets: Spring::at(1.0, FADE),
            width: 0.0,
            camera,
        }
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// Lo que se mete tras el borde.
    pub fn hidden(&self) -> f64 {
        (1.0 - self.reveal.x) * (self.width + PEEK_MARGIN)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum PressOn {
    Thumb(u64),
    Desktop,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    button: u32,
    on: PressOn,
    start: Point<f64, Logical>,
    dragging: bool,
}

#[derive(Debug, Default)]
pub struct StageManager {
    enabled: bool,
    strips: HashMap<String, Strip>,
    sprites: HashMap<u64, Sprite>,
    /// Ventanas que ya se han colocado: las demás son nuevas.
    seen: HashSet<u64>,
    /// Espacios ya repartidos.
    arranged: HashSet<usize>,
    /// Espacio del último repaso.
    space: Option<usize>,
    press: Option<Press>,
    hovered: Option<u64>,
    clock: u64,
    last_tick: Option<Instant>,
    dirty: bool,
    /// Hay un gesto del puntero en marcha, visto al empezar el fotograma. El repaso también se hace
    /// desde dentro de un gesto, y ahí preguntárselo al puntero bloquea el compositor para siempre.
    pointer_grabbed: bool,
    pub(crate) painter: crate::stage_draw::Painter,
}

impl StageManager {
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_animating(&self) -> bool {
        self.dirty
            || self.sprites.values().any(Sprite::is_moving)
            || self.strips.values().any(|s| s.reveal.is_moving() || s.icons.is_moving() || s.widgets.is_moving())
    }

    /// Se dibuja aquí en vez de en su sitio.
    pub fn draws(&self, window_id: Option<u64>) -> bool {
        window_id.and_then(|id| self.sprites.get(&id)).is_some_and(|s| !s.is_blank())
    }

    /// Opacidad de los iconos del escritorio en una pantalla.
    pub fn desktop_icons_alpha(&self, output: &str) -> f32 {
        self.strips.get(output).map_or(1.0, |s| s.icons.x as f32)
    }

    /// Lo mismo, de los widgets.
    pub fn desktop_widgets_alpha(&self, output: &str) -> f32 {
        self.strips.get(output).map_or(1.0, |s| s.widgets.x as f32)
    }

    pub fn strip(&self, output: &str) -> Option<&Strip> {
        self.strips.get(output)
    }

    /// Las de una pantalla, de atrás adelante.
    pub fn draw_order(&self, output: &str) -> Vec<u64> {
        let mut ids: Vec<_> = self.sprites.iter().filter(|(_, s)| s.output == output).collect();
        // Las que se van pasan por debajo de las que llegan, y la que se arrastra va encima de todas.
        ids.sort_by_key(|(id, s)| {
            let layer = if s.held.is_some() { 2 } else { u8::from(s.far.goal > 0.0) };
            (layer, -(s.depth.goal as i64), s.order, **id)
        });
        ids.into_iter().map(|(id, _)| *id).collect()
    }

    pub fn sprite_mut(&mut self, id: u64) -> Option<&mut Sprite> {
        self.sprites.get_mut(&id)
    }

    pub fn sprite(&self, id: u64) -> Option<&Sprite> {
        self.sprites.get(&id)
    }

    fn point_at(&mut self, id: Option<u64>) {
        for (id, up) in [(self.hovered, 0.0), (id, 1.0)] {
            if let Some(sprite) = id.and_then(|id| self.sprites.get_mut(&id)) {
                sprite.hover.goal = up;
            }
        }
        self.hovered = id;
    }

    fn tick_clock(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn item_of(&self, id: u64) -> Option<(String, usize)> {
        self.strips
            .iter()
            .find_map(|(name, strip)| Some((name.clone(), strip.items.iter().position(|i| i.ids.contains(&id))?)))
    }

    #[cfg(test)]
    pub fn items(&self, output: &str) -> Vec<Vec<u64>> {
        self.strips.get(output).map_or(Vec::new(), |s| s.items.iter().map(|i| i.ids.clone()).collect())
    }

    #[cfg(test)]
    pub fn thumb_center(&self, id: u64) -> Option<Point<f64, Logical>> {
        let sprite = self.sprites.get(&id)?;
        let warp = self.warp_of(sprite)?;
        Some(warp.apply((sprite.size.w * 0.5, sprite.size.h * 0.5).into()))
    }

    fn warp_of(&self, sprite: &Sprite) -> Option<Warp> {
        let strip = self.strips.get(&sprite.output)?;
        Some(sprite.pose(&strip.camera, strip.hidden()).warp(sprite.size, &strip.camera))
    }

    /// Miniatura bajo un punto de la pantalla.
    fn thumb_at(&self, output: &str, point: Point<f64, Logical>) -> Option<u64> {
        let strip = self.strips.get(output)?;
        if strip.reveal.goal == 0.0 {
            return None;
        }
        self.draw_order(output).into_iter().rev().find(|id| {
            let sprite = &self.sprites[id];
            if sprite.far.goal > 0.0 || sprite.show.goal == 0.0 {
                return false;
            }
            let pose = sprite.pose(&strip.camera, strip.hidden());
            let on_window = pose.warp(sprite.size, &strip.camera).undo(point).is_some_and(|p| {
                (0.0..sprite.size.w).contains(&p.x) && (0.0..sprite.size.h).contains(&p.y)
            });
            on_window
                || (0..sprite.icons.len()).any(|i| {
                    let at = pose.icon(sprite.size, &strip.camera, sprite.far.x, i);
                    Rectangle::new(at, (ICON, ICON).into()).contains(point)
                })
        })
    }
}

/// Junta `ids` con lo que haya de su aplicación, o abre un hueco. `apps` da la aplicación de cada
/// ventana; un grupo de varias no se junta con nadie.
fn file_away(
    items: &mut Vec<Item>,
    ids: Vec<u64>,
    slot: Option<usize>,
    used: u64,
    apps: &HashMap<u64, String>,
) {
    let only_app = |ids: &[u64]| -> Option<String> {
        let first = apps.get(ids.first()?)?;
        (!first.is_empty() && ids.iter().all(|id| apps.get(id) == Some(first))).then(|| first.clone())
    };
    if ids.is_empty() {
        return;
    }
    let app = only_app(&ids);
    let pile = app.and_then(|app| items.iter().position(|i| only_app(&i.ids).as_ref() == Some(&app)));
    if let Some(at) = pile {
        // La pila no se mueve de donde estaba.
        let mut ids = ids;
        ids.append(&mut items[at].ids);
        items[at] = Item { ids, used };
    } else {
        let slot = slot.unwrap_or(items.len()).min(items.len());
        items.insert(slot, Item { ids, used });
    }
}

/// Huecos que se ven: los más recientes, sin cambiar de orden.
fn visible(used: &[u64], capacity: usize) -> Vec<usize> {
    let mut by_use: Vec<usize> = (0..used.len()).collect();
    by_use.sort_by_key(|&i| std::cmp::Reverse(used[i]));
    by_use.truncate(capacity);
    by_use.sort_unstable();
    by_use
}

/// Lo que se sabe de una pantalla en cada repaso.
struct Screen {
    name: String,
    geo: Rectangle<i32, Logical>,
    /// Sin la barra ni el Dock.
    zone: Rectangle<i32, Logical>,
    fullscreen: bool,
    right: bool,
}

impl MalusState {
    fn window_id_of(&self, window: &Window) -> Option<u64> {
        window.wl_surface().and_then(|s| self.window_ids.get(s.as_ref()).copied())
    }

    fn stage_app_of(&self, surface: &WlSurface) -> String {
        let (app, title) = crate::state::toplevel_info(surface);
        let app = app.filter(|a| !a.trim().is_empty()).or(title).unwrap_or_default();
        crate::state::normalize_app_id(&app).to_lowercase()
    }

    /// La ventana principal a la que acompaña un diálogo o una hoja; ella misma si no es de nadie.
    fn stage_root(&self, surface: &WlSurface) -> WlSurface {
        let mut root = surface.clone();
        for _ in 0..8 {
            let parent = self
                .sheet_parents
                .get(&root)
                .cloned()
                .or_else(|| self.window_for_surface(&root)?.toplevel()?.parent());
            match parent {
                Some(p) if p.alive() && p != root => root = p,
                _ => break,
            }
        }
        root
    }

    /// Ventana principal, de las que van y vienen. Quedan fuera los diálogos, la Vista rápida y los
    /// menús de X11.
    fn is_stage_window(&self, window: &Window) -> bool {
        let Some(surface) = window.wl_surface() else { return false };
        let size = window.geometry().size;
        size.w > 1
            && size.h > 1
            && !window.x11_surface().is_some_and(|x| x.is_override_redirect())
            && !Self::is_modal_window(window)
            && !crate::state::is_quicklook_window(window)
            && self.stage_root(surface.as_ref()) == *surface
    }

    /// Ventanas principales a la vista en una pantalla, de delante atrás.
    fn on_stage(&self, output: &str) -> Vec<(u64, Window)> {
        self.space
            .elements()
            .rev()
            .filter(|w| self.is_stage_window(w))
            .filter(|w| self.origin_output_for_window(w).is_some_and(|o| o.name() == output))
            .filter_map(|w| Some((self.window_id_of(w)?, w.clone())))
            .collect()
    }

    fn all_app_windows_at_once(&self) -> bool {
        self.desktop_dock_cfg.stage_manager_app_windows == 0
    }

    fn app_of_id(&self, id: u64) -> String {
        self.window_ids
            .iter()
            .find(|(_, other)| **other == id)
            .map(|(s, _)| self.stage_app_of(s))
            .unwrap_or_default()
    }

    fn stage_screens(&self) -> Vec<Screen> {
        self.space
            .outputs()
            .filter_map(|o| {
                Some(Screen {
                    name: o.name(),
                    geo: self.space.output_geometry(o)?,
                    zone: self.usable_zone_for_output(o),
                    fullscreen: self.has_fullscreen_window_on_output(o),
                    right: self.dock_position_for_output(o) == malus_de_common::config::DockPosition::Left,
                })
            })
            .collect()
    }

    fn stage_output(&self, name: &str) -> Option<Output> {
        self.space.outputs().find(|o| o.name() == name).cloned()
    }

    /// Pone al día la ficha de una ventana, creándola si hace falta, y la manda a `far`.
    fn send_sprite(&mut self, id: u64, window: &Window, output: &str, loc: Point<i32, Logical>, from: f64, far: f64) {
        let origin = self
            .stage_output(output)
            .and_then(|o| self.space.output_geometry(&o))
            .map(|g| g.loc)
            .unwrap_or_default();
        let bar = if crate::state::window_uses_ssd(window) { crate::ssd::SSD_TITLEBAR_HEIGHT } else { 0 };
        let size = window.geometry().size;
        let order = self.stage.tick_clock();
        let sprite = self
            .stage
            .sprites
            .entry(id)
            .or_insert_with(|| Sprite::new(window.clone(), output.to_string(), from));
        if sprite.output != output {
            sprite.output = output.to_string();
            sprite.shot = None;
        }
        sprite.place = (loc - origin - Point::from((0, bar))).to_f64();
        sprite.size = Size::from((size.w.max(1) as f64, (size.h + bar).max(1) as f64));
        sprite.order = order;
        sprite.show.goal = 1.0;
        sprite.send(far);
        // Al salir de la franja vuelve a hacer falta entera, y con lo que muestre ahora.
        if far > 0.0 {
            sprite.tries = 0;
            sprite.hover.goal = 0.0;
            if sprite.shot.as_ref().is_some_and(|s| !s.full) {
                sprite.shot = None;
            }
        }
        self.stage.dirty = true;
    }

    /// Lleva ventanas principales a la franja, con sus diálogos. `slot` es el hueco que ocupan; si no,
    /// van al final o a la pila de su aplicación.
    fn put_away(&mut self, output: &str, group: Vec<(u64, Window)>, slot: Option<usize>) {
        let roots: Vec<WlSurface> =
            group.iter().filter_map(|(_, w)| w.wl_surface().map(|s| s.into_owned())).collect();
        if roots.is_empty() {
            return;
        }
        let going: Vec<Window> = self
            .space
            .elements()
            .filter(|w| w.wl_surface().is_some_and(|s| roots.contains(&self.stage_root(s.as_ref()))))
            .cloned()
            .collect();
        let space = self.workspaces.active_index;
        for window in going {
            let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { continue };
            let loc = self.space.element_location(&window).unwrap_or_default();
            let id = self.get_or_assign_window_id(&surface);
            self.snap_transitions.remove(&surface);
            self.send_sprite(id, &window, output, loc, 1.0, 0.0);
            if !roots.contains(&surface) {
                // Un diálogo no tiene miniatura.
                if let Some(sprite) = self.stage.sprites.get_mut(&id) {
                    sprite.show.goal = 0.0;
                }
            }
            self.minimized_windows.insert(surface.clone(), (window.clone(), loc));
            self.minimized_window_workspaces.insert(surface, space);
            self.space.unmap_elem(&window);
            // Como en `minimize_toplevel`: fuera de `Space` nadie más le diría que ya no está activa.
            window.set_activated(false);
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        let ids: Vec<u64> = group.iter().map(|(id, _)| *id).collect();
        self.file_ids(output, ids, slot);
    }

    fn file_ids(&mut self, output: &str, ids: Vec<u64>, slot: Option<usize>) {
        let used = self.stage.tick_clock();
        let mut apps: HashMap<u64, String> = HashMap::new();
        let known = self.stage.strips.get(output).into_iter().flat_map(|s| s.items.iter().flat_map(|i| &i.ids));
        for id in known.chain(&ids).copied().collect::<HashSet<_>>() {
            apps.insert(id, self.app_of_id(id));
        }
        if let Some(strip) = self.stage.strips.get_mut(output) {
            file_away(&mut strip.items, ids, slot, used, &apps);
        }
    }

    /// Trae ventanas de la franja, la primera delante. Sin `fly` aparecen ya en su sitio.
    fn bring(&mut self, output: &str, ids: &[u64], fly: bool) {
        let mut wanted: Vec<(usize, WlSurface, Window, Point<i32, Logical>)> = self
            .minimized_windows
            .iter()
            .filter_map(|(surface, (window, loc))| {
                let root = self.stage_root(surface);
                let rank = ids.iter().position(|id| self.window_ids.get(&root) == Some(id))?;
                // Cada diálogo, justo encima de su ventana.
                let rank = (ids.len() - rank) * 2 + usize::from(root != *surface);
                Some((rank, surface.clone(), window.clone(), *loc))
            })
            .collect();
        wanted.sort_by_key(|(rank, ..)| *rank);
        for (_, surface, window, loc) in &wanted {
            self.minimized_windows.remove(surface);
            self.minimized_window_workspaces.remove(surface);
            let id = self.get_or_assign_window_id(surface);
            self.remove_minimized_thumbnail(id);
            self.dock_slots.remove(&id);
            self.space.map_element(window.clone(), *loc, false);
            self.space.raise_element(window, false);
            self.stage.seen.insert(id);
            if fly {
                self.send_sprite(id, window, output, *loc, 0.0, 1.0);
            } else {
                self.stage.sprites.remove(&id);
            }
        }
        for strip in self.stage.strips.values_mut() {
            for item in &mut strip.items {
                item.ids.retain(|id| !ids.contains(id));
            }
            strip.items.retain(|i| !i.ids.is_empty());
        }
        self.stage.dirty = true;
        if let Some((_, surface, ..)) = wanted.last() {
            self.set_keyboard_focus_with_sync(Some(surface.clone()), SERIAL_COUNTER.next_serial());
            self.notify_active_app(Some(surface));
        }
        self.after_stage_change();
    }

    fn after_stage_change(&mut self) {
        self.notify_running_apps();
        self.notify_minimized_windows();
        if self.auto_tiling_enabled {
            self.relayout_auto_tiling();
        }
        self.surface_commit_counter = self.surface_commit_counter.wrapping_add(1);
    }

    /// Pone delante una ventana de la franja; lo que había a la vista ocupa su hueco. `false` si no
    /// está en la franja.
    pub fn stage_activate(&mut self, id: u64, fly: bool) -> bool {
        if !self.stage.enabled {
            return false;
        }
        self.stage_sync();
        let Some((output, slot)) = self.stage.item_of(id) else { return false };
        let item = self.stage.strips[&output].items[slot].ids.clone();
        let app = self.app_of_id(id);
        let mixed = item.iter().any(|other| self.app_of_id(*other) != app);
        let together = mixed || self.all_app_windows_at_once();
        let mut ids = vec![id];
        if together {
            ids.extend(item.iter().copied().filter(|other| *other != id));
        }
        let leaving = self.on_stage(&output);
        // Si su aplicación ya está a la vista, se une a ella.
        let joins = together && leaving.iter().any(|(id, _)| self.app_of_id(*id) == app);
        if !joins {
            if let Some(strip) = self.stage.strips.get_mut(&output) {
                strip.items[slot].ids.retain(|other| !ids.contains(other));
                if strip.items[slot].ids.is_empty() {
                    strip.items.remove(slot);
                }
            }
            self.put_away(&output, leaving, Some(slot));
        }
        self.bring(&output, &ids, fly);
        true
    }

    /// Minimizar, con el Organizador: la ventana encoge hasta la franja.
    pub fn stage_minimize(&mut self, surface: &WlSurface) {
        let root = self.stage_root(surface);
        let Some(window) = self.window_for_surface(&root).filter(|w| self.space.elements().any(|e| e == w)) else {
            return;
        };
        let Some(output) = self.origin_output_for_window(&window).map(|o| o.name()) else { return };
        let id = self.get_or_assign_window_id(&root);
        self.stage_sync();
        self.put_away(&output, vec![(id, window)], None);
        self.focus_top_window();
        self.after_stage_change();
    }

    fn focus_top_window(&mut self) {
        let next = self.space.elements().last().and_then(|w| w.wl_surface().map(|s| s.into_owned()));
        self.set_keyboard_focus_with_sync(next.clone(), SERIAL_COUNTER.next_serial());
        self.notify_active_app(next.as_ref());
    }

    /// Deja a la vista la aplicación activa de cada pantalla y aparta las demás, cada una a su pila.
    fn arrange_space(&mut self) {
        let focused = self.get_active_window().and_then(|w| self.window_id_of(&w));
        for screen in self.stage_screens() {
            let windows = self.on_stage(&screen.name);
            let Some(front) = windows
                .iter()
                .map(|(id, _)| *id)
                .find(|id| Some(*id) == focused)
                .or(windows.first().map(|(id, _)| *id))
            else {
                continue;
            };
            let front_app = self.app_of_id(front);
            let mut piles: Vec<(String, Vec<(u64, Window)>)> = Vec::new();
            for (id, window) in windows {
                let app = self.app_of_id(id);
                if id == front || (app == front_app && self.all_app_windows_at_once()) {
                    continue;
                }
                match piles.iter_mut().find(|(a, _)| *a == app) {
                    Some((_, pile)) => pile.push((id, window)),
                    None => piles.push((app, vec![(id, window)])),
                }
            }
            for (_, pile) in piles {
                self.put_away(&screen.name, pile, None);
            }
        }
        let seen: Vec<WlSurface> =
            self.space.elements().filter_map(|w| w.wl_surface().map(|s| s.into_owned())).collect();
        for surface in seen {
            let id = self.get_or_assign_window_id(&surface);
            self.stage.seen.insert(id);
        }
        if let Some(space) = self.workspaces.workspaces.get(self.workspaces.active_index) {
            self.stage.arranged.insert(space.id);
        }
        self.after_stage_change();
    }

    fn enable_stage(&mut self) {
        tracing::info!("Organizador visual activado");
        self.stage.enabled = true;
        self.refresh_strips();
        // Las que estaban en el Dock pasan a la franja sin animación.
        self.active_animations.clear();
        self.adopt_minimized();
        self.arrange_space();
    }

    /// Todas las ventanas vuelven a su sitio, detrás de las que ya se ven.
    fn disable_stage(&mut self) {
        tracing::info!("Organizador visual desactivado");
        self.stage.enabled = false;
        self.stage.press = None;
        self.stage.hovered = None;
        let front: Vec<Window> = self.space.elements().cloned().collect();
        let active = self.workspaces.active_index;
        let mut windows: Vec<_> = self
            .minimized_windows
            .iter()
            .map(|(s, (w, loc))| (self.window_ids.get(s).copied().unwrap_or(0), s.clone(), w.clone(), *loc))
            .collect();
        windows.sort_by_key(|(id, ..)| *id);
        for (id, surface, window, loc) in windows {
            self.minimized_windows.remove(&surface);
            let space = self.minimized_window_workspaces.remove(&surface).unwrap_or(active);
            self.remove_minimized_thumbnail(id);
            if space != active && space < self.workspaces.count() {
                self.workspaces.workspaces[space]
                    .hidden_windows
                    .push(crate::workspaces::WorkspaceWindow { window, location: loc });
                continue;
            }
            self.space.map_element(window.clone(), loc, false);
            if let Some((output, _)) = self.stage.item_of(id) {
                self.send_sprite(id, &window, &output, loc, 0.0, 1.0);
            }
        }
        for window in front {
            self.space.raise_element(&window, false);
        }
        for strip in self.stage.strips.values_mut() {
            strip.items.clear();
            strip.reveal.goal = 0.0;
            strip.icons.goal = 1.0;
            strip.widgets.goal = 1.0;
        }
        self.stage.seen.clear();
        self.stage.arranged.clear();
        self.stage.space = None;
        if !self.space.elements().any(|w| self.get_active_window().as_ref() == Some(w)) {
            self.focus_top_window();
        }
        self.after_stage_change();
    }

    /// Una franja por pantalla. Lo que estuviera en una que se ha ido pasa a la primera.
    fn refresh_strips(&mut self) -> Vec<Screen> {
        let screens = self.stage_screens();
        for screen in &screens {
            let camera = Camera { screen: screen.geo.size.to_f64(), right: screen.right };
            self.stage.strips.entry(screen.name.clone()).or_insert_with(|| Strip::new(camera)).camera = camera;
        }
        let gone: Vec<String> =
            self.stage.strips.keys().filter(|n| !screens.iter().any(|s| s.name == **n)).cloned().collect();
        for name in gone {
            self.stage.strips.remove(&name);
            self.stage.sprites.retain(|_, s| s.output != name);
        }
        screens
    }

    /// `minimized_windows` manda: lo que ya no está sale de la franja y lo que falta entra.
    fn adopt_minimized(&mut self) {
        let ids: HashSet<u64> =
            self.minimized_windows.keys().filter_map(|s| self.window_ids.get(s).copied()).collect();
        for strip in self.stage.strips.values_mut() {
            for item in &mut strip.items {
                item.ids.retain(|id| ids.contains(id));
            }
            strip.items.retain(|i| !i.ids.is_empty());
        }
        let missing: Vec<(u64, Window, Point<i32, Logical>)> = self
            .minimized_windows
            .iter()
            .filter(|(s, _)| {
                let root = self.stage_root(s);
                root == **s || !self.minimized_windows.contains_key(&root)
            })
            .filter_map(|(s, (w, loc))| Some((*self.window_ids.get(s)?, w.clone(), *loc)))
            .filter(|(id, ..)| self.stage.item_of(*id).is_none())
            .collect();
        for (id, window, loc) in missing {
            let center = loc + Point::from((window.geometry().size.w / 2, window.geometry().size.h / 2));
            let output = self
                .space
                .outputs()
                .find(|o| self.space.output_geometry(o).is_some_and(|g| g.contains(center)))
                .cloned()
                .or_else(|| self.primary_output());
            if let Some(output) = output {
                self.stage.seen.insert(id);
                self.file_ids(&output.name(), vec![id], None);
            }
        }
    }

    /// Ventanas que acaban de abrirse: se quedan con la pantalla, salvo que su aplicación ya esté.
    fn welcome_new_windows(&mut self) {
        let new: Vec<(u64, Window)> = self
            .space
            .elements()
            .filter_map(|w| Some((self.window_id_of(w)?, w.clone())))
            .filter(|(id, _)| !self.stage.seen.contains(id))
            .collect();
        for (id, window) in new {
            let Some(surface) = window.wl_surface().map(|s| s.into_owned()) else { continue };
            let size = window.geometry().size;
            let ready = size.w > 1
                && size.h > 1
                && with_renderer_surface_state(&surface, |s| s.buffer().is_some()).unwrap_or(false);
            if !ready {
                continue;
            }
            self.stage.seen.insert(id);
            // Con los dedos o el ratón ocupados no se cambia nada de sitio.
            if self.expose.active {
                continue;
            }
            if !self.is_stage_window(&window) {
                // Un diálogo de una ventana apartada la trae consigo.
                let root = self.stage_root(&surface);
                if let Some(&root_id) = self.window_ids.get(&root).filter(|_| self.minimized_windows.contains_key(&root)) {
                    self.stage_activate(root_id, true);
                    self.space.raise_element(&window, true);
                    self.set_keyboard_focus_with_sync(Some(surface), SERIAL_COUNTER.next_serial());
                }
                continue;
            }
            let Some(output) = self.origin_output_for_window(&window).map(|o| o.name()) else { continue };
            let app = self.stage_app_of(&surface);
            let others: Vec<_> = self.on_stage(&output).into_iter().filter(|(o, _)| *o != id).collect();
            let info = crate::state::is_get_info_identifier(&app);
            let together = self.all_app_windows_at_once();
            if info || (together && others.iter().any(|(o, _)| self.app_of_id(*o) == app)) {
                continue;
            }
            self.put_away(&output, others, None);
            if together {
                let pile: Option<Vec<u64>> = self.stage.strips.get(&output).and_then(|strip| {
                    let same = |i: &&Item| i.ids.iter().all(|id| self.app_of_id(*id) == app);
                    strip.items.iter().find(same).map(|i| i.ids.clone())
                });
                if let Some(ids) = pile {
                    self.bring(&output, &ids, true);
                }
            }
            self.space.raise_element(&window, true);
            self.stage_sync();
            self.make_room_for_strip(&output, &window);
            self.set_keyboard_focus_with_sync(Some(surface.clone()), SERIAL_COUNTER.next_serial());
            self.notify_active_app(Some(&surface));
            self.after_stage_change();
        }
    }

    /// Una ventana recién abierta no tapa la franja si cabe al lado.
    fn make_room_for_strip(&mut self, output: &str, window: &Window) {
        if !self.desktop_dock_cfg.stage_manager_recent_apps || crate::state::is_window_snapped(window) {
            return;
        }
        let Some(out) = self.stage_output(output) else { return };
        let (Some(geo), Some(rect), Some(loc)) =
            (self.space.output_geometry(&out), self.window_frame_rect(window), self.space.element_location(window))
        else {
            return;
        };
        let zone = self.usable_zone_for_output(&out);
        let Some(strip) = self.stage.strips.get(output).filter(|s| !s.items.is_empty()) else { return };
        let width = strip.width.ceil() as i32;
        if rect.size.w + width > zone.size.w {
            return;
        }
        let shift = if strip.camera.right {
            (geo.loc.x + geo.size.w - width - rect.loc.x - rect.size.w).min(0)
        } else {
            (geo.loc.x + width - rect.loc.x).max(0)
        };
        if shift != 0 {
            self.space.map_element(window.clone(), loc + Point::from((shift, 0)), true);
        }
    }

    /// Reparte ventanas, huecos y destinos. No mueve nada: eso es cosa de los muelles.
    ///
    /// Se llama también al soltar una ventana, con el puntero bloqueado por smithay: aquí no se puede
    /// usar ningún método de `PointerHandle`.
    fn stage_sync(&mut self) {
        let screens = self.refresh_strips();
        self.adopt_minimized();

        let active = self.workspaces.active_index;
        let space = self.workspaces.workspaces.get(active).map(|w| w.id);
        if self.stage.space != space {
            // Otro espacio: su franja está ya en su sitio.
            let first = self.stage.space.is_none();
            self.stage.space = space;
            if !first {
                self.stage.sprites.clear();
                self.stage.dirty = true;
            }
            if !space.is_some_and(|s| self.stage.arranged.contains(&s)) {
                self.arrange_space();
            }
        }

        let recents = self.desktop_dock_cfg.stage_manager_recent_apps;
        let show_items = self.desktop_dock_cfg.show_items_in_stage_manager;
        let show_widgets = self.desktop_dock_cfg.widgets_in_stage_manager;
        let busy = self.show_desktop.is_open() || self.expose.active;
        let pointer = self.last_pointer_location;
        for screen in &screens {
            let shown = self.lay_out_strip(screen);
            let on_stage = self.on_stage(&screen.name);
            let width = self.stage.strips[&screen.name].width;
            let edge = |x: f64| {
                if screen.right { (screen.geo.loc.x + screen.geo.size.w) as f64 - x } else { x - screen.geo.loc.x as f64 }
            };
            // Alto que ocupan las miniaturas: una ventana por encima o por debajo no las tapa.
            let covered = on_stage.iter().any(|(id, w)| {
                let held = self.stage.sprites.get(id).is_some_and(|s| s.held.is_some());
                !held
                    && self.window_frame_rect(w).is_some_and(|r| {
                        let near = edge(if screen.right { r.loc.x + r.size.w } else { r.loc.x } as f64);
                        let (top, bottom) = (r.loc.y - screen.geo.loc.y, r.loc.y + r.size.h - screen.geo.loc.y);
                        near < width && shown.is_some_and(|(t, b)| (top as f64) < b && bottom as f64 > t)
                    })
            });
            let held = self.stage.sprites.values().any(|s| s.output == screen.name && s.held.is_some());
            let here = pointer.filter(|p| screen.geo.to_f64().contains(*p)).map(|p| edge(p.x));
            let grabbed = self.stage.pointer_grabbed;
            let bare = on_stage.is_empty() || self.show_desktop.is_open();
            let Some(strip) = self.stage.strips.get_mut(&screen.name) else { continue };
            strip.peek = match here {
                Some(d) if strip.peek => d < width + PEEK_MARGIN,
                Some(d) => d <= 1.5 && !grabbed,
                None => false,
            };
            let wanted = held || strip.peek || (recents && !covered);
            strip.reveal.goal = f64::from(u8::from(wanted && !busy && !screen.fullscreen && shown.is_some()));
            strip.icons.goal = f64::from(u8::from(show_items || bare));
            strip.widgets.goal = f64::from(u8::from(show_widgets || bare));
        }
        self.follow_windows(&screens);
    }

    /// Da hueco a cada miniatura de una pantalla. Devuelve de dónde a dónde llegan en vertical.
    fn lay_out_strip(&mut self, screen: &Screen) -> Option<(f64, f64)> {
        let active = self.workspaces.active_index;
        let here: Vec<Item> = self.stage.strips[&screen.name]
            .items
            .iter()
            .filter(|item| {
                item.ids.iter().any(|id| {
                    self.minimized_windows.keys().any(|s| {
                        self.window_ids.get(s) == Some(id)
                            && self.minimized_window_workspaces.get(s).is_none_or(|w| *w == active)
                    })
                })
            })
            .cloned()
            .collect();
        let used: Vec<u64> = here.iter().map(|i| i.used).collect();
        let (top, bottom) = {
            let top = (screen.zone.loc.y - screen.geo.loc.y) as f64 + 12.0;
            (top, top + screen.zone.size.h as f64 - 24.0)
        };
        let rows = visible(&used, capacity(bottom - top));

        let mut on_strip = HashSet::new();
        let mut heights = Vec::new();
        for &row in &rows {
            let mut height: f64 = 0.0;
            for (depth, id) in here[row].ids.iter().enumerate() {
                let found = self
                    .minimized_windows
                    .iter()
                    .find(|(s, _)| self.window_ids.get(*s) == Some(id))
                    .map(|(s, (w, loc))| (s.clone(), w.clone(), *loc));
                let Some((_, window, loc)) = found else { continue };
                if !self.stage.sprites.contains_key(id) {
                    // Tras las que enseña la pila no se ve nada. Crearla para desvanecerla parpadearía sin
                    // fin, porque al terminar se elimina.
                    if depth >= PILE_SHOWN {
                        continue;
                    }
                    self.send_sprite(*id, &window, &screen.name, loc, 0.0, 0.0);
                }
                let icons = if depth == 0 { self.icons_for(&here[row].ids) } else { Vec::new() };
                let Some(sprite) = self.stage.sprites.get_mut(id) else { continue };
                sprite.icons = icons;
                sprite.depth.goal = depth.min(PILE_SHOWN - 1) as f64;
                sprite.show.goal = f64::from(u8::from(depth < PILE_SHOWN));
                if depth == 0 {
                    height = thumb_scale(sprite.size) * sprite.size.h;
                }
                on_strip.insert(*id);
            }
            heights.push(height);
        }
        let (fit, middles) = stack(&heights, screen.geo.size.h as f64, top, bottom);
        let camera = self.stage.strips[&screen.name].camera;
        let mut width: f64 = 0.0;
        for (&row, middle) in rows.iter().zip(&middles) {
            for id in &here[row].ids {
                let Some(sprite) = self.stage.sprites.get_mut(id) else { continue };
                if sprite.middle.x.is_nan() {
                    sprite.middle = Spring::at(*middle, FLY);
                    sprite.depth.snap();
                    sprite.fit = Spring::at(fit, FLY);
                }
                sprite.middle.goal = *middle;
                sprite.fit.goal = fit;
                let pose = thumb_pose(sprite.size, &camera, *middle, fit, sprite.depth.goal, 0.0, 0.0);
                let far = if camera.right { camera.screen.w - pose.hinge } else { pose.hinge };
                width = width.max(far + pose.width(sprite.size) + 8.0);
            }
        }
        if let Some(strip) = self.stage.strips.get_mut(&screen.name) {
            if width > 0.0 {
                strip.width = width;
            }
        }
        // Lo que ya no cabe se desvanece, y también lo que se ha cerrado.
        for (id, sprite) in &mut self.stage.sprites {
            if sprite.output == screen.name
                && sprite.far.goal == 0.0
                && sprite.held.is_none()
                && !on_strip.contains(id)
            {
                sprite.show.goal = 0.0;
            }
        }
        let first = heights.first().zip(middles.first()).map(|(h, m)| m - h * fit * 0.5)?;
        let last = heights.last().zip(middles.last()).map(|(h, m)| m + h * fit * 0.5)?;
        Some((first, last))
    }

    fn icons_for(&self, ids: &[u64]) -> Vec<AppSwitcherItem> {
        let mut items: Vec<AppSwitcherItem> = Vec::new();
        for id in ids {
            let Some(surface) = self.window_ids.iter().find(|(_, other)| *other == id).map(|(s, _)| s) else {
                continue;
            };
            let item = Self::app_switcher_item(surface, *id, true);
            if !items.iter().any(|i| i.app_id == item.app_id) {
                items.push(item);
            }
        }
        items.truncate((ICON * 3.0 / ICON_PITCH) as usize);
        items
    }

    /// Las que van a su sitio siguen a la ventana de verdad, por si cambia por el camino.
    fn follow_windows(&mut self, screens: &[Screen]) {
        let mut places = HashMap::new();
        for window in self.space.elements() {
            if let Some((id, rect)) = self.window_id_of(window).zip(self.window_frame_rect(window)) {
                places.insert(id, rect);
            }
        }
        let away: HashSet<u64> =
            self.minimized_windows.keys().filter_map(|s| self.window_ids.get(s).copied()).collect();
        let busy = self.expose.active || self.is_session_locked();
        self.stage.sprites.retain(|id, sprite| {
            let Some(screen) = screens.iter().find(|s| s.name == sprite.output) else { return false };
            if sprite.far.goal > 0.0 || sprite.held.is_some() {
                match places.get(id) {
                    Some(rect) => {
                        sprite.place = (rect.loc - screen.geo.loc).to_f64();
                        sprite.size = rect.size.to_f64();
                    }
                    // Cerrada por el camino.
                    None if !away.contains(id) => return false,
                    None => {}
                }
                if busy && sprite.held.is_none() {
                    return false;
                }
            }
            true
        });
    }

    /// Ventanas de la franja de una pantalla, de la más reciente a la más antigua.
    pub fn stage_recent_windows(&self, output: &str) -> Vec<WlSurface> {
        let active = self.workspaces.active_index;
        let mut items: Vec<&Item> = self.stage.strips.get(output).map_or(Vec::new(), |s| s.items.iter().collect());
        items.sort_by_key(|i| std::cmp::Reverse(i.used));
        items
            .into_iter()
            .flat_map(|i| &i.ids)
            .filter_map(|id| self.minimized_windows.keys().find(|s| self.window_ids.get(*s) == Some(id)))
            .filter(|s| self.minimized_window_workspaces.get(*s).is_none_or(|w| *w == active))
            .cloned()
            .collect()
    }

    /// Las de todas las franjas, para Mission Control.
    pub fn stage_strip_windows(&self) -> Vec<Window> {
        self.stage
            .strips
            .keys()
            .flat_map(|name| self.stage_recent_windows(name))
            .filter_map(|s| self.minimized_windows.get(&s).map(|(w, _)| w.clone()))
            .collect()
    }

    /// De dónde sale una ventana en Mission Control: de su sitio o de su miniatura.
    pub fn expose_origin(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        if let Some(loc) = self.space.element_location(window) {
            return Some(Rectangle::new(loc, window.geometry().size));
        }
        let id = self.window_id_of(window)?;
        let (output, _) = self.stage.item_of(id)?;
        let strip = self.stage.strips.get(&output)?;
        let geo = self.space.output_geometry(&self.stage_output(&output)?)?;
        let size = window.geometry().size.to_f64();
        let shown = self.stage.sprites.get(&id).filter(|s| !s.middle.goal.is_nan());
        let middle = shown.map_or(strip.camera.screen.h * 0.5, |s| s.middle.goal);
        let fit = shown.map_or(1.0, |s| s.fit.goal);
        let pose = thumb_pose(size, &strip.camera, middle, fit, 0.0, 0.0, 0.0);
        let (w, h) = (pose.width(size), pose.scale * size.h);
        let x = if strip.camera.right { pose.hinge - w } else { pose.hinge };
        Some(Rectangle::new(
            geo.loc + Point::<f64, Logical>::from((x, middle - h * 0.5)).to_i32_round(),
            Size::<f64, Logical>::from((w, h)).to_i32_round(),
        ))
    }

    /// Un repaso por fotograma. `true` si hay que repintar.
    pub fn tick_stage(&mut self, now: Instant) -> bool {
        let wanted = self.desktop_dock_cfg.stage_manager_enabled;
        if wanted != self.stage.enabled && !self.is_session_locked() {
            if wanted {
                self.enable_stage();
            } else {
                self.disable_stage();
            }
        }
        self.stage.pointer_grabbed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        if self.stage.enabled {
            self.stage_sync();
            self.welcome_new_windows();
        } else if self.stage.strips.is_empty() {
            return false;
        } else {
            let screens = self.stage_screens();
            self.follow_windows(&screens);
        }

        let dirty = std::mem::take(&mut self.stage.dirty);
        if !self.stage.is_animating() {
            self.stage.last_tick = None;
            if !self.stage.enabled {
                self.stage.strips.clear();
                self.stage.sprites.clear();
            }
            return dirty;
        }
        let dt = self.stage.last_tick.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f64());
        self.stage.last_tick = Some(now);
        let reduced = crate::state::is_reduced_motion();
        for strip in self.stage.strips.values_mut() {
            if reduced {
                strip.reveal.snap();
                strip.icons.snap();
                strip.widgets.snap();
            } else {
                strip.reveal.step(dt, 0.001);
                strip.icons.step(dt, 0.004);
                strip.widgets.step(dt, 0.004);
            }
        }
        for sprite in self.stage.sprites.values_mut() {
            if reduced {
                sprite.far.snap();
                sprite.turn.snap();
                sprite.hover.snap();
                sprite.show.snap();
                sprite.depth.snap();
                sprite.fit.snap();
                sprite.offset.1.snap();
                if !sprite.middle.x.is_nan() {
                    sprite.middle.snap();
                }
            } else {
                sprite.far.step(dt, 0.0004);
                sprite.turn.step(dt, 0.0004);
                sprite.hover.step(dt, 0.004);
                sprite.show.step(dt, 0.004);
                sprite.depth.step(dt, 0.004);
                sprite.fit.step(dt, 0.0004);
                sprite.offset.1.step(dt, 0.0004);
                if !sprite.middle.x.is_nan() {
                    sprite.middle.step(dt, 0.05);
                }
            }
        }
        let strips = &self.stage.strips;
        self.stage.sprites.retain(|id, s| {
            // Una miniatura en la mano llega a su tamaño, pero hasta soltarla sigue siendo de la franja.
            let in_hand = s.held.is_some() && strips.values().any(|t| t.items.iter().any(|i| i.ids.contains(id)));
            let landed = s.far.goal == 1.0 && !s.is_moving() && !in_hand;
            let faded = s.show.goal == 0.0 && s.show.x == 0.0 && s.held.is_none();
            !landed && !faded
        });
        true
    }

    // --- Puntero ---

    fn stage_takes_input(&self) -> bool {
        self.stage.enabled
            && !self.is_session_locked()
            && !self.expose.active
            && !self.app_switcher.is_active
            && !self.canopy.is_open()
            && !self.screenshot_ui.is_open()
    }

    /// Miniatura bajo el puntero, si no la tapan la barra, el Dock o un menú.
    fn thumb_under(&self, point: Point<f64, Logical>) -> Option<u64> {
        let output = self.space.outputs().find(|o| {
            self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(point))
        })?;
        if self.gallery_windows.hides_output(&output.name()) {
            return None;
        }
        let origin = self.space.output_geometry(output)?.loc.to_f64();
        let id = self.stage.thumb_at(&output.name(), point - origin)?;
        let above = crate::backend::drm::find_layer_under(self, point).is_some()
            || self.popup_under(point).is_some();
        (!above).then_some(id)
    }

    /// El puntero se mueve. `true` si está en la franja y las ventanas de debajo no deben enterarse.
    pub fn handle_stage_motion(&mut self, point: Point<f64, Logical>) -> bool {
        if !self.stage.enabled {
            return false;
        }
        if let Some(press) = self.stage.press {
            if let PressOn::Thumb(id) = press.on {
                let moved = point - press.start;
                if press.button == LEFT_BUTTON && (press.dragging || moved.x.hypot(moved.y) > DRAG_THRESHOLD) {
                    self.drag_thumb(id, press.start, point);
                }
            }
            return true;
        }
        let grabbed = self.seat.get_pointer().is_some_and(|p| p.is_grabbed());
        let hit = if grabbed || !self.stage_takes_input() { None } else { self.thumb_under(point) };
        if self.stage.hovered != hit {
            self.stage.point_at(hit);
            if hit.is_some() {
                self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
            }
        }
        hit.is_some()
    }

    fn drag_thumb(&mut self, id: u64, start: Point<f64, Logical>, point: Point<f64, Logical>) {
        let Some(out) = self
            .space
            .outputs()
            .find(|o| self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(point)))
            .cloned()
        else {
            return;
        };
        let Some(geo) = self.space.output_geometry(&out).map(|g| g.to_f64()) else { return };
        // El punto por el que se cogió, en la miniatura tal como está.
        let grab = self.stage.sprites.get(&id).and_then(|s| {
            let warp = self.stage.warp_of(s)?;
            let origin = self.space.output_geometry(&self.stage_output(&s.output)?)?.loc.to_f64();
            let p = warp.undo(start - origin)?;
            Some(Point::from(((p.x / s.size.w).clamp(0.0, 1.0), (p.y / s.size.h).clamp(0.0, 1.0))))
        });
        let name = out.name();
        let distance = self.strip_distance(&name, geo, point);
        let Some(sprite) = self.stage.sprites.get_mut(&id) else { return };
        let grab = match sprite.held {
            Some(held) => held.grab,
            None => grab.unwrap_or_else(|| (0.5, 0.5).into()),
        };
        if sprite.output != name {
            sprite.output = name;
            sprite.shot = None;
        }
        sprite.held = Some(Held { grab, at: point - geo.loc });
        let size = drag_size(distance);
        sprite.far.goal = size;
        sprite.turn.goal = if size > 0.0 { 0.0 } else { 1.0 };
        sprite.hover.goal = 0.0;
        if sprite.shot.as_ref().is_some_and(|s| !s.full) {
            sprite.shot = None;
            sprite.tries = 0;
        }
        self.stage.dirty = true;
        if let Some(press) = self.stage.press.as_mut() {
            press.dragging = true;
        }
    }

    /// Del borde de la franja al puntero.
    fn strip_distance(&self, output: &str, geo: Rectangle<f64, Logical>, point: Point<f64, Logical>) -> f64 {
        if self.stage.strips.get(output).is_some_and(|s| s.camera.right) {
            geo.loc.x + geo.size.w - point.x
        } else {
            point.x - geo.loc.x
        }
    }

    /// Suelta una miniatura arrastrada: lejos del borde se une a lo que hay a la vista.
    fn drop_thumb(&mut self, id: u64, point: Point<f64, Logical>) {
        let Some(sprite) = self.stage.sprites.get(&id) else { return };
        let (output, size, held) = (sprite.output.clone(), sprite.size, sprite.held);
        let Some(out) = self.stage_output(&output) else { return };
        let Some(geo) = self.space.output_geometry(&out) else { return };
        let into_strip = drops_into_strip(self.strip_distance(&output, geo.to_f64(), point));
        if let (false, Some(held), Some((from, slot))) = (into_strip, held, self.stage.item_of(id)) {
            // Se queda donde se ha soltado.
            let zone = self.usable_zone_for_output(&out);
            let corner = point - Point::from((held.grab.x * size.w, held.grab.y * size.h));
            let bar = size.h as i32
                - self
                    .stage
                    .sprites
                    .get(&id)
                    .map_or(0, |s| s.window.geometry().size.h);
            let loc = Point::<i32, Logical>::from((
                corner.x.round() as i32,
                (corner.y.round() as i32).clamp(zone.loc.y, (zone.loc.y + zone.size.h - 60).max(zone.loc.y)) + bar,
            ));
            let ids = self.stage.strips[&from].items[slot].ids.clone();
            let mixed = {
                let app = self.app_of_id(id);
                ids.iter().any(|o| self.app_of_id(*o) != app)
            };
            let mut group = vec![id];
            if mixed || self.all_app_windows_at_once() {
                group.extend(ids.into_iter().filter(|o| *o != id));
            }
            for (surface, (_, place)) in &mut self.minimized_windows {
                if self.window_ids.get(surface) == Some(&id) {
                    *place = loc;
                }
            }
            self.bring(&output, &group, true);
        } else if let Some(sprite) = self.stage.sprites.get_mut(&id) {
            sprite.send(0.0);
        }
        self.release_sprite(id);
    }

    fn release_sprite(&mut self, id: u64) {
        let Some(sprite) = self.stage.sprites.get_mut(&id) else { return };
        let Some(strip) = self.stage.strips.get(&sprite.output) else { return };
        sprite.release(&strip.camera, strip.hidden());
        self.stage.dirty = true;
    }

    /// Un botón del ratón. `true` si era para la franja o para el escritorio sin iconos.
    pub fn handle_stage_button(&mut self, point: Point<f64, Logical>, button: u32, pressed: bool) -> bool {
        if !pressed {
            let Some(press) = self.stage.press.filter(|p| p.button == button) else { return false };
            self.stage.press = None;
            match press.on {
                PressOn::Thumb(id) if press.dragging => self.drop_thumb(id, point),
                PressOn::Thumb(id) if button == LEFT_BUTTON => {
                    let pile = |id| self.stage.item_of(id);
                    let over = self.thumb_under(point);
                    if over.is_some_and(|other| pile(other).is_some() && pile(other) == pile(id)) {
                        let front = pile(id)
                            .and_then(|(name, slot)| self.stage.strips[&name].items[slot].ids.first().copied())
                            .unwrap_or(id);
                        self.stage_activate(front, true);
                    }
                }
                PressOn::Desktop => self.click_desktop(),
                _ => {}
            }
            self.stage.point_at(None);
            self.retarget_still_pointer();
            return true;
        }
        if !self.stage_takes_input() || self.popup_grab_active() || self.stage.press.is_some() {
            return false;
        }
        let on = match self.thumb_under(point) {
            Some(id) if button == LEFT_BUTTON => PressOn::Thumb(id),
            Some(_) => PressOn::Other,
            None if button == LEFT_BUTTON && self.is_bare_desktop(point) => PressOn::Desktop,
            None => return false,
        };
        self.stage.press = Some(Press { button, on, start: point, dragging: false });
        true
    }

    /// Fondo de pantalla con sus iconos escondidos: el clic no puede llegar a uno que no se ve.
    fn is_bare_desktop(&self, point: Point<f64, Logical>) -> bool {
        let hidden = self
            .space
            .outputs()
            .find(|o| self.space.output_geometry(o).is_some_and(|g| g.to_f64().contains(point)))
            .and_then(|o| self.stage.strips.get(&o.name()))
            .is_some_and(|s| s.icons.goal == 0.0);
        if !hidden {
            return false;
        }
        let (_, layer, window, popup) = crate::backend::drm::resolve_target_under(self, point);
        window.is_none()
            && !popup
            && layer.is_none_or(|(_, name, _)| matches!(name.as_str(), "malus-desktop-icons" | "malus-wallpaper"))
    }

    /// Una ventana se arrastra con el ratón. Cerca de la franja encoge, salvo que sea la única. `true`
    /// si va camino de ella y no debe acoplarse al borde.
    pub fn stage_drag_window(&mut self, window: &Window, point: Point<f64, Logical>) -> bool {
        if !self.stage.enabled {
            return false;
        }
        let Some(id) = self.window_id_of(window).filter(|_| self.is_stage_window(window)) else { return false };
        let Some((name, geo)) = self.space.outputs().find_map(|o| {
            let geo = self.space.output_geometry(o)?.to_f64();
            geo.contains(point).then(|| (o.name(), geo))
        }) else {
            return false;
        };
        let size = drag_size(self.strip_distance(&name, geo, point));
        let flying = self.stage.sprites.contains_key(&id);
        if size >= 1.0 && !flying {
            return false;
        }
        let alone = !self
            .space
            .elements()
            .any(|w| w != window && self.is_stage_window(w) && self.origin_output_for_window(w).is_some_and(|o| o.name() == name));
        if alone && !flying {
            return false;
        }
        let (Some(rect), Some(loc)) = (self.window_frame_rect(window), self.space.element_location(window)) else {
            return false;
        };
        self.send_sprite(id, window, &name, loc, 1.0, 1.0);
        let grab = point - rect.loc.to_f64();
        if let Some(sprite) = self.stage.sprites.get_mut(&id) {
            sprite.held = Some(Held {
                grab: (grab.x / rect.size.w.max(1) as f64, grab.y / rect.size.h.max(1) as f64).into(),
                at: point - geo.loc,
            });
            let size = if alone { 1.0 } else { size };
            sprite.far.goal = size;
            sprite.turn.goal = 0.0;
            // De vuelta a su tamaño: que siga la ventana de verdad.
            if size >= 1.0 && !sprite.far.is_moving() && !sprite.turn.is_moving() {
                self.stage.sprites.remove(&id);
            }
        }
        size < 1.0 && !alone
    }

    /// Se suelta una ventana arrastrada. `true` si ha entrado en la franja; `home` es donde estaba.
    pub fn stage_drop_window(&mut self, window: &Window, point: Point<f64, Logical>, home: Point<i32, Logical>) -> bool {
        let Some(id) = self.window_id_of(window) else { return false };
        if !self.stage.sprites.get(&id).is_some_and(|s| s.held.is_some()) {
            return false;
        }
        let output = self.stage.sprites[&id].output.clone();
        let geo = self.stage_output(&output).and_then(|o| self.space.output_geometry(&o));
        let goes = self.stage.enabled
            && self.stage.sprites[&id].far.goal < 1.0
            && geo.is_some_and(|g| drops_into_strip(self.strip_distance(&output, g.to_f64(), point)));
        if goes {
            // Al volver, donde estaba antes de llevarla al borde.
            self.space.map_element(window.clone(), home, false);
            self.put_away(&output, vec![(id, window.clone())], None);
            self.stage_sync();
            self.release_sprite(id);
            self.focus_top_window();
            self.after_stage_change();
        } else {
            if let Some(sprite) = self.stage.sprites.get_mut(&id) {
                sprite.send(1.0);
            }
            self.release_sprite(id);
        }
        goes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(list: &[(u64, &str)]) -> HashMap<u64, String> {
        list.iter().map(|(id, app)| (*id, app.to_string())).collect()
    }

    fn ids(items: &[Item]) -> Vec<Vec<u64>> {
        items.iter().map(|i| i.ids.clone()).collect()
    }

    #[test]
    fn windows_of_one_app_pile_up() {
        let apps = apps(&[(1, "web"), (2, "term"), (3, "web"), (4, "notas"), (5, "term")]);
        let mut items = Vec::new();
        for (used, id) in [1, 2, 3].into_iter().enumerate() {
            file_away(&mut items, vec![id], None, used as u64, &apps);
        }
        // La última en llegar queda delante.
        assert_eq!(ids(&items), [vec![3, 1], vec![2]]);
        file_away(&mut items, vec![4], None, 5, &apps);
        file_away(&mut items, vec![5], Some(0), 6, &apps);
        assert_eq!(ids(&items), [vec![3, 1], vec![5, 2], vec![4]]);
    }

    #[test]
    fn the_leaving_group_takes_the_empty_slot() {
        let apps = apps(&[(1, "web"), (2, "term"), (3, "notas"), (4, "fotos"), (5, "web")]);
        let mut items = Vec::new();
        for id in [1, 2, 3] {
            file_away(&mut items, vec![id], None, id, &apps);
        }
        items.remove(1);
        file_away(&mut items, vec![4], Some(1), 9, &apps);
        assert_eq!(ids(&items), [vec![1], vec![4], vec![3]]);
        // Si ya tiene pila, va con ella.
        items.remove(1);
        file_away(&mut items, vec![5], Some(1), 10, &apps);
        assert_eq!(ids(&items), [vec![5, 1], vec![3]]);
    }

    #[test]
    fn a_mixed_group_stays_apart() {
        let apps = apps(&[(1, "web"), (2, "term"), (3, "web")]);
        let mut items = Vec::new();
        file_away(&mut items, vec![1, 2], None, 1, &apps);
        file_away(&mut items, vec![3], None, 2, &apps);
        assert_eq!(ids(&items), [vec![1, 2], vec![3]]);
        // Las que no dicen de quién son tampoco se juntan.
        let mut items = Vec::new();
        file_away(&mut items, vec![7], None, 1, &HashMap::from([(7, String::new()), (8, String::new())]));
        file_away(&mut items, vec![8], None, 2, &HashMap::from([(7, String::new()), (8, String::new())]));
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn a_full_strip_keeps_the_latest_in_order() {
        assert_eq!(visible(&[5, 1, 9, 3], 3), [0, 2, 3]);
        assert_eq!(visible(&[5, 1], 3), [0, 1]);
        assert!(visible(&[], 3).is_empty());
    }
}

//! Cristal ya dibujado de las ventanas translúcidas y del Dock.
//!
//! Desenfocar lo que hay detrás de una ventana es lo más caro que dibuja la gráfica, y casi siempre sale lo
//! mismo: al escribir en la Terminal, detrás no cambia nada. Cada cristal lleva una clave con todo lo que
//! influye en él: lo que queda debajo, su propia sombra y sus parámetros. Si la clave se repite, se guarda la
//! zona de la pantalla tal como quedó, y en los fotogramas siguientes se copia en vez de calcularla.
//!
//! Se compara la clave entera, no un resumen, y se copia sin escalar ni mezclar: el resultado es idéntico al
//! de dibujarlo. El fotograma se sigue dibujando completo.

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::{Element, Id};
use smithay::backend::renderer::gles::{ffi, GlesRenderer, GlesTexture};
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::Offscreen;
use smithay::utils::{Buffer, Physical, Rectangle, Scale, Size, Transform};

use malus_de_common::ipc::GlassRegion;

use crate::cc_glass::WindowTone;
use crate::desktop_widgets::DeskTile;

/// Fotogramas seguidos con la misma clave antes de guardar. Con un vídeo detrás la clave cambia cada dos o
/// tres, y guardar para no usarlo saldría más caro que no guardar.
const STABLE_FRAMES: u32 = 3;

/// Lo que se dibuja con una superficie, o con la barra de título.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    id: Id,
    commit: CommitCounter,
    src: Rectangle<f64, Buffer>,
    geometry: Rectangle<i32, Physical>,
    transform: Transform,
    alpha: f32,
}

impl Drawn {
    fn new(elem: &impl Element, scale: f64) -> Self {
        Self {
            id: elem.id().clone(),
            commit: elem.current_commit(),
            src: elem.src(),
            geometry: elem.geometry(Scale::from(scale)),
            transform: elem.transform(),
            alpha: elem.alpha(),
        }
    }
}

/// Lo que decide el aspecto de una ventana, aparte de su contenido.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowLook {
    pub rect: Rectangle<i32, Physical>,
    pub radius: Option<i32>,
    pub rounded: bool,
    pub active: bool,
    pub firefox: bool,
    pub maximized: bool,
    pub branches: bool,
    pub translucent: bool,
    pub full_translucent: bool,
    pub tone: Option<WindowTone>,
    /// Tapada por ventanas opacas: no se dibuja su contenido, o no se dibuja su sombra.
    pub body_hidden: bool,
    pub shadow_hidden: bool,
}

/// Lo que decide el aspecto del Dock.
#[derive(Debug, Clone, PartialEq)]
pub struct DockLook {
    pub radii: (f32, f32),
    /// `None`: sin distorsión, solo desenfoque.
    pub refraction: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
enum Glass {
    Window(WindowLook),
    Dock(DockLook),
    /// Un widget del escritorio.
    Desk,
}

#[derive(Debug, Clone, PartialEq)]
enum Below {
    Wallpaper(u64),
    /// Los cristales del escritorio.
    Desk(Vec<GlassRegion>),
    Element(Drawn),
    Window(WindowLook),
}

/// Todo lo que influye en los píxeles de un cristal.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    /// Zona de la pantalla que se guarda.
    area: Rectangle<i32, Physical>,
    screen: Size<i32, Physical>,
    scale: f64,
    dark: bool,
    glass: Glass,
    below: Vec<Below>,
}

/// Una ventana de la pantalla, con lo que hace falta para saber si influye en un cristal de encima.
pub struct Window<'a, E, T> {
    pub id: &'a Id,
    pub look: WindowLook,
    /// Zona de su cristal; no cuenta si es opaca.
    pub glass_rect: Rectangle<i32, Physical>,
    pub elements: &'a [E],
    pub title_bar: Option<&'a T>,
}

/// Lo que se va a dibujar en una pantalla, con las ventanas de abajo arriba.
pub struct Scene<'a, E, T> {
    pub screen: Size<i32, Physical>,
    pub scale: f64,
    pub dark: bool,
    /// Versión del fondo de pantalla, o `None` si una ventana lo tapa entero y no se dibuja.
    pub wallpaper: Option<u64>,
    /// Cristales de los widgets del escritorio, entre el fondo y los iconos.
    pub desk: &'a [DeskTile],
    /// Capas de debajo de las ventanas, como el escritorio.
    pub lower: &'a [E],
    pub windows: Vec<Window<'a, E, T>>,
}

fn grow(rect: Rectangle<i32, Physical>, by: i32) -> Rectangle<i32, Physical> {
    Rectangle::new(
        (rect.loc.x - by, rect.loc.y - by).into(),
        (rect.size.w + by * 2, rect.size.h + by * 2).into(),
    )
}

impl<E: Element, T: Element> Scene<'_, E, T> {
    /// Clave del cristal de cada ventana que lo tiene a la vista.
    pub fn window_keys(&self) -> Vec<(Id, Key)> {
        self.windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.look.tone.is_some() && !w.look.body_hidden && !w.elements.is_empty())
            .filter_map(|(idx, w)| {
                let key = self.key(idx, w.glass_rect, Glass::Window(w.look.clone()))?;
                Some((w.id.clone(), key))
            })
            .collect()
    }

    /// Clave del cristal del Dock, que va encima de todas las ventanas.
    pub fn dock_key(&self, rect: Rectangle<i32, Physical>, look: DockLook) -> Option<Key> {
        self.key(self.windows.len(), rect, Glass::Dock(look))
    }

    /// Clave del cristal de cada widget del escritorio. Los que están juntos se ven unos en otros.
    pub fn desk_keys(&self) -> Vec<(Id, Key)> {
        let Some(wallpaper) = self.wallpaper else { return Vec::new() };
        self.desk
            .iter()
            .filter_map(|tile| {
                let area = tile.scene.region(self.screen);
                let key = Key {
                    area,
                    screen: self.screen,
                    scale: self.scale,
                    dark: self.dark,
                    glass: Glass::Desk,
                    below: vec![self.desk_glass(), Below::Wallpaper(wallpaper)],
                };
                (!area.is_empty()).then(|| (tile.id.clone(), key))
            })
            .collect()
    }

    fn desk_glass(&self) -> Below {
        Below::Desk(self.desk.iter().map(|t| t.region).collect())
    }

    fn key(&self, windows_below: usize, rect: Rectangle<i32, Physical>, glass: Glass) -> Option<Key> {
        let area = rect.intersection(Rectangle::from_size(self.screen)).filter(|r| !r.is_empty())?;
        Some(Key {
            area,
            screen: self.screen,
            scale: self.scale,
            dark: self.dark,
            glass,
            below: self.below(windows_below, rect),
        })
    }

    /// Lo que se dibuja bajo `rect` antes que él, de arriba abajo.
    fn below(&self, windows_below: usize, rect: Rectangle<i32, Physical>) -> Vec<Below> {
        let shadow_reach = crate::shadow::window_shadow_reach(self.scale);
        let mut reads = grow(rect, crate::blur::CAPTURE_PAD_PX);
        let mut below = Vec::new();
        for window in self.windows[..windows_below].iter().rev().filter(|w| !w.elements.is_empty()) {
            if !grow(window.look.rect, shadow_reach).overlaps(reads) {
                continue;
            }
            below.push(Below::Window(window.look.clone()));
            if window.look.body_hidden {
                continue;
            }
            self.push_elements(&mut below, window.title_bar, reads);
            self.push_elements(&mut below, window.elements, reads);
            // Otro cristal reparte por toda su zona lo que tiene detrás: también influye lo que solo él toca.
            if window.look.translucent && window.glass_rect.overlaps(reads) {
                reads = reads.merge(grow(window.glass_rect, crate::blur::CAPTURE_PAD_PX));
            }
        }
        if let Some(version) = self.wallpaper {
            self.push_elements(&mut below, self.lower, reads);
            if self.desk.iter().any(|t| t.scene.region(self.screen).overlaps(reads)) {
                below.push(self.desk_glass());
            }
            below.push(Below::Wallpaper(version));
        }
        below
    }

    fn push_elements<'e, X: Element + 'e>(
        &self,
        below: &mut Vec<Below>,
        elements: impl IntoIterator<Item = &'e X>,
        reads: Rectangle<i32, Physical>,
    ) {
        below.extend(
            elements
                .into_iter()
                .map(|e| Drawn::new(e, self.scale))
                .filter(|d| d.geometry.overlaps(reads))
                .map(Below::Element),
        );
    }
}

struct Entry {
    owner: Id,
    key: Key,
    /// Fotogramas seguidos con esta clave.
    seen: u32,
    texture: Option<GlesTexture>,
    /// La textura tiene ya el resultado de esta clave.
    ready: bool,
}

impl Entry {
    fn pixels(&self) -> i64 {
        self.texture.as_ref().map_or(0, |_| area(self.key.area.size))
    }
}

fn area(size: Size<i32, Physical>) -> i64 {
    i64::from(size.w) * i64::from(size.h)
}

/// Cristales guardados de una pantalla. Ocupan como mucho lo que un fotograma de esa pantalla.
#[derive(Default)]
pub struct GlassCache {
    entries: Vec<Entry>,
    /// Se puede usar en este fotograma.
    active: bool,
    /// La gráfica rechazó la copia: no se vuelve a intentar.
    broken: bool,
    reused: u64,
    drawn: u64,
}

impl GlassCache {
    /// Este fotograma se dibuja sin mirar lo guardado: hay una animación o una vista que no entra en la clave.
    pub fn bypass(&mut self) {
        self.active = false;
    }

    /// Libera todo lo guardado.
    pub fn clear(&mut self) {
        self.active = false;
        self.entries.clear();
    }

    /// Prepara el fotograma con los cristales que se van a dibujar. Los que ya no están se liberan.
    pub fn plan(&mut self, renderer: &mut GlesRenderer, screen: Size<i32, Physical>, wanted: Vec<(Id, Key)>) {
        if self.broken {
            return;
        }
        self.track(wanted);
        let budget = malus_de_common::memory::MemoryProfile::current()
            .glass_cache_budget_pixels(area(screen));
        let mut used: i64 = self.entries.iter().map(Entry::pixels).sum();
        for entry in &mut self.entries {
            let size = entry.key.area.size;
            if entry.seen < STABLE_FRAMES || entry.texture.is_some() || used + area(size) > budget {
                continue;
            }
            entry.texture = renderer.create_buffer(Fourcc::Abgr8888, (size.w, size.h).into()).ok();
            used += entry.pixels();
        }
    }

    fn track(&mut self, wanted: Vec<(Id, Key)>) {
        self.active = true;
        self.entries.retain(|e| wanted.iter().any(|(owner, _)| *owner == e.owner));
        for (owner, key) in wanted {
            match self.entries.iter_mut().find(|e| e.owner == owner) {
                Some(entry) if entry.key == key => entry.seen = entry.seen.saturating_add(1),
                Some(entry) => {
                    if entry.key.area.size != key.area.size {
                        entry.texture = None;
                    }
                    entry.key = key;
                    entry.seen = 1;
                    entry.ready = false;
                }
                None => self.entries.push(Entry { owner, key, seen: 1, texture: None, ready: false }),
            }
        }
    }

    /// El cristal de `owner` se va a copiar en este fotograma, así que no hace falta capturar su fondo.
    pub fn is_ready(&self, owner: &Id) -> bool {
        self.active && self.entries.iter().any(|e| e.owner == *owner && e.ready)
    }

    /// Copia en la pantalla el cristal guardado de `owner`. Devuelve `false` si hay que dibujarlo.
    pub fn restore(&mut self, gl: &ffi::Gles2, projection: &[f32; 9], owner: &Id) -> bool {
        let entry = self.entries.iter().find(|e| e.owner == *owner && e.ready).filter(|_| self.active);
        let texture = entry.and_then(|e| Some((e.key.area, e.texture.as_ref()?)));
        let restored = top_down(projection) && texture.is_some_and(|(area, texture)| unsafe {
            copy(gl, texture, area, Direction::Restore)
        });
        if restored {
            self.reused += 1;
        } else {
            self.drawn += 1;
        }
        restored
    }

    /// Guarda el cristal de `owner`, recién dibujado, si su clave se ha repetido lo suficiente.
    pub fn store(&mut self, gl: &ffi::Gles2, projection: &[f32; 9], owner: &Id) {
        if !self.active || !top_down(projection) {
            return;
        }
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.owner == *owner && !e.ready && e.seen >= STABLE_FRAMES)
        else {
            return;
        };
        let Some(texture) = entry.texture.as_ref() else {
            return;
        };
        entry.ready = unsafe {
            while gl.GetError() != ffi::NO_ERROR {}
            copy(gl, texture, entry.key.area, Direction::Store) && gl.GetError() == ffi::NO_ERROR
        };
        if !entry.ready {
            tracing::warn!("La gráfica no deja guardar el cristal de las ventanas; se dibujará siempre");
            self.broken = true;
            self.clear();
        }
    }

    /// Cristales copiados y dibujados desde la última consulta.
    pub fn take_counts(&mut self) -> (u64, u64) {
        (std::mem::take(&mut self.reused), std::mem::take(&mut self.drawn))
    }
}

/// La fila 0 del búfer es la de arriba de la pantalla, como en DRM.
fn top_down(projection: &[f32; 9]) -> bool {
    projection[4] > 0.0
}

/// Copia en `texture` lo que hay ahora en `area` de la pantalla. Solo con el búfer como en DRM.
pub unsafe fn store_region(gl: &ffi::Gles2, texture: &GlesTexture, area: Rectangle<i32, Physical>) -> bool {
    copy(gl, texture, area, Direction::Store)
}

/// Restaura en `area` de la pantalla los píxeles guardados en `texture`.
pub unsafe fn restore_region(gl: &ffi::Gles2, texture: &GlesTexture, area: Rectangle<i32, Physical>) -> bool {
    copy(gl, texture, area, Direction::Restore)
}

enum Direction {
    Store,
    Restore,
}

/// Copia `area` entre la pantalla y `texture`, píxel a píxel.
unsafe fn copy(
    gl: &ffi::Gles2,
    texture: &GlesTexture,
    area: Rectangle<i32, Physical>,
    direction: Direction,
) -> bool {
    let (mut draw, mut read, mut fbo) = (0, 0, 0);
    gl.GetIntegerv(ffi::DRAW_FRAMEBUFFER_BINDING, &mut draw);
    gl.GetIntegerv(ffi::READ_FRAMEBUFFER_BINDING, &mut read);
    let scissor = gl.IsEnabled(ffi::SCISSOR_TEST);
    gl.Disable(ffi::SCISSOR_TEST);
    gl.GenFramebuffers(1, &mut fbo);

    let (w, h) = (area.size.w, area.size.h);
    let (x, y) = (area.loc.x, area.loc.y);
    let (target, other) = match direction {
        Direction::Store => (ffi::DRAW_FRAMEBUFFER, ffi::READ_FRAMEBUFFER),
        Direction::Restore => (ffi::READ_FRAMEBUFFER, ffi::DRAW_FRAMEBUFFER),
    };
    gl.BindFramebuffer(other, draw as u32);
    gl.BindFramebuffer(target, fbo);
    gl.FramebufferTexture2D(target, ffi::COLOR_ATTACHMENT0, ffi::TEXTURE_2D, texture.tex_id(), 0);
    // Al grabar o capturar la pantalla, `copy_framebuffer` deja su búfer sin origen de lectura, y con eso la
    // copia sale vacía sin dar error.
    let mut read_buffer = 0;
    gl.GetIntegerv(ffi::READ_BUFFER, &mut read_buffer);
    gl.ReadBuffer(if matches!(direction, Direction::Store) && draw == 0 {
        ffi::BACK
    } else {
        ffi::COLOR_ATTACHMENT0
    });
    let complete = gl.CheckFramebufferStatus(target) == ffi::FRAMEBUFFER_COMPLETE;
    if complete {
        let (on_screen, stored) = ([x, y, x + w, y + h], [0, 0, w, h]);
        let (from, to) = match direction {
            Direction::Store => (on_screen, stored),
            Direction::Restore => (stored, on_screen),
        };
        gl.BlitFramebuffer(
            from[0], from[1], from[2], from[3],
            to[0], to[1], to[2], to[3],
            ffi::COLOR_BUFFER_BIT,
            ffi::NEAREST,
        );
    }

    gl.ReadBuffer(read_buffer as u32);
    gl.BindFramebuffer(ffi::DRAW_FRAMEBUFFER, draw as u32);
    gl.BindFramebuffer(ffi::READ_FRAMEBUFFER, read as u32);
    gl.DeleteFramebuffers(1, &fbo);
    if scissor != ffi::FALSE {
        gl.Enable(ffi::SCISSOR_TEST);
    }
    complete
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::backend::renderer::element::solid::SolidColorRenderElement as Solid;
    use smithay::backend::renderer::element::Kind;

    const SIZE: (i32, i32) = (1280, 800);

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// Ventana de prueba: una superficie que la llena, o solo su contenido opaco si es de cristal con barra.
    struct Win {
        id: Id,
        look: WindowLook,
        surface: Vec<Solid>,
        color: [f32; 4],
        commit: CommitCounter,
    }

    impl Win {
        fn new(at: Rectangle<i32, Physical>, tone: Option<WindowTone>, full: bool) -> Self {
            let mut win = Self {
                id: Id::new(),
                look: WindowLook {
                    rect: at,
                    radius: Some(20),
                    rounded: true,
                    active: false,
                    firefox: false,
                    maximized: false,
                    branches: false,
                    translucent: tone.is_some(),
                    full_translucent: full,
                    tone,
                    body_hidden: false,
                    shadow_hidden: false,
                },
                surface: Vec::new(),
                color: [0.3, 0.6, 0.2, 1.0],
                commit: CommitCounter::default(),
            };
            win.sync();
            win
        }

        fn terminal(at: Rectangle<i32, Physical>) -> Self {
            let mut win = Self::new(at, Some(WindowTone::Neutral), true);
            win.color = [0.0, 0.1, 0.0, 0.1];
            win.sync();
            win
        }

        fn glass_rect(&self) -> Rectangle<i32, Physical> {
            let l = &self.look;
            crate::backend::translucent_window_blur_rect(l.rect, l.branches, l.translucent, l.full_translucent, l.radius, 1.0)
        }

        /// Rehace la superficie con lo que diga la ventana ahora.
        fn sync(&mut self) {
            let mut at = self.look.rect;
            if self.look.translucent && !self.look.full_translucent {
                let side = self.glass_rect().size.w;
                at = rect(at.loc.x + side, at.loc.y, at.size.w - side, at.size.h);
            }
            self.surface = vec![Solid::new(self.id.clone(), at, self.commit, self.color, Kind::Unspecified)];
        }

        fn paint(&mut self, color: [f32; 4]) {
            self.color = color;
            self.commit.increment();
            self.sync();
        }

        fn move_to(&mut self, x: i32, y: i32) {
            self.look.rect.loc = (x, y).into();
            self.sync();
        }
    }

    fn scene<'a>(windows: &'a [Win], lower: &'a [Solid], wallpaper: u64) -> Scene<'a, Solid, Solid> {
        Scene {
            screen: SIZE.into(),
            scale: 1.0,
            dark: true,
            wallpaper: Some(wallpaper),
            desk: &[],
            lower,
            windows: windows
                .iter()
                .map(|w| Window {
                    id: &w.id,
                    look: w.look.clone(),
                    glass_rect: w.glass_rect(),
                    elements: &w.surface,
                    title_bar: None,
                })
                .collect(),
        }
    }

    fn key_of(windows: &[Win], idx: usize) -> Key {
        let id = windows[idx].id.clone();
        scene(windows, &[], 1).window_keys().into_iter().find(|(owner, _)| *owner == id).unwrap().1
    }

    #[test]
    fn key_changes_with_what_is_behind_and_not_with_the_rest() {
        let mut wins = [
            Win::new(rect(100, 100, 400, 300), None, false),
            Win::terminal(rect(300, 200, 500, 400)),
            Win::new(rect(250, 150, 300, 300), None, false),
        ];
        let before = key_of(&wins, 1);
        // Su propio contenido y las ventanas de encima no cuentan.
        wins[1].paint([0.0, 0.0, 0.0, 0.2]);
        wins[2].paint([1.0, 0.0, 0.0, 1.0]);
        wins[2].move_to(260, 150);
        assert_eq!(key_of(&wins, 1), before);

        wins[0].paint([1.0, 1.0, 0.0, 1.0]);
        let painted = key_of(&wins, 1);
        assert_ne!(painted, before);
        wins[0].move_to(101, 100);
        let moved = key_of(&wins, 1);
        assert_ne!(moved, painted);
        wins[0].look.active = true;
        assert_ne!(key_of(&wins, 1), moved);
        // Su sombra propia asoma por las esquinas.
        let quiet = key_of(&wins, 1);
        wins[1].look.active = true;
        assert_ne!(key_of(&wins, 1), quiet);
    }

    #[test]
    fn key_ignores_windows_that_do_not_reach_the_glass() {
        let mut wins = [Win::new(rect(0, 0, 100, 100), None, false), Win::terminal(rect(700, 400, 400, 300))];
        let before = key_of(&wins, 1);
        wins[0].paint([1.0; 4]);
        wins[0].move_to(10, 10);
        assert_eq!(key_of(&wins, 1), before);
        // Cuando solo llega su sombra, cuenta dónde está pero no lo que muestra.
        wins[0].move_to(560, 420);
        let near = key_of(&wins, 1);
        assert_ne!(near, before);
        wins[0].paint([0.5; 4]);
        assert_eq!(key_of(&wins, 1), near);
    }

    #[test]
    fn key_follows_glass_seen_through_other_glass() {
        // El vídeo solo toca la Terminal de abajo, pero ella lo reparte hasta donde está la de arriba.
        let mut wins = [
            Win::new(rect(0, 100, 220, 300), None, false),
            Win::terminal(rect(200, 100, 500, 400)),
            Win::terminal(rect(500, 300, 500, 400)),
        ];
        let before = key_of(&wins, 2);
        wins[0].paint([1.0; 4]);
        assert_ne!(key_of(&wins, 2), before);
    }

    #[test]
    fn only_visible_glass_has_a_key() {
        let mut wins = [Win::terminal(rect(0, 0, 300, 300)), Win::new(rect(0, 0, 400, 400), None, false)];
        assert_eq!(scene(&wins, &[], 1).window_keys().len(), 1);
        wins[0].look.body_hidden = true;
        assert!(scene(&wins, &[], 1).window_keys().is_empty());
        wins[0].look.body_hidden = false;
        wins[0].move_to(-400, 0);
        assert!(scene(&wins, &[], 1).window_keys().is_empty());
    }

    #[test]
    fn entries_wait_for_a_stable_key_and_leave_with_their_window() {
        let mut wins = vec![Win::terminal(rect(100, 100, 300, 300))];
        let mut cache = GlassCache::default();
        for seen in 1..=STABLE_FRAMES {
            cache.track(scene(&wins, &[], 1).window_keys());
            assert_eq!(cache.entries[0].seen, seen);
        }
        cache.entries[0].ready = true;
        assert!(cache.is_ready(&wins[0].id));
        cache.bypass();
        assert!(!cache.is_ready(&wins[0].id));
        cache.track(scene(&wins, &[], 2).window_keys());
        assert_eq!((cache.entries[0].seen, cache.entries[0].ready), (1, false));
        wins.clear();
        cache.track(scene(&wins, &[], 2).window_keys());
        assert!(cache.entries.is_empty());
    }

    /// Dibuja una sesión al azar con y sin lo guardado y compara todos los píxeles de cada fotograma.
    #[test]
    #[ignore = "necesita una gráfica"]
    fn cached_frames_match_drawn_frames() {
        use smithay::backend::allocator::dmabuf::AsDmabuf;
        use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
        use smithay::backend::allocator::{Allocator, Modifier};
        use smithay::backend::egl::{EGLContext, EGLDisplay};
        use smithay::backend::renderer::{Bind, Color32F, ExportMem, Frame, Renderer};

        let node = std::fs::OpenOptions::new().read(true).write(true).open("/dev/dri/renderD128").unwrap();
        let mut allocator =
            GbmAllocator::new(GbmDevice::new(node.try_clone().unwrap()).unwrap(), GbmBufferFlags::RENDERING);
        let display = unsafe { EGLDisplay::new(GbmDevice::new(node).unwrap()) }.unwrap();
        let mut renderer = unsafe { GlesRenderer::new(EGLContext::new(&display).unwrap()) }.unwrap();
        // Los mismos búferes se turnan, como en DRM: conservan el estado que deja `copy_framebuffer` al grabar.
        let mut targets: Vec<_> = (0..3)
            .map(|_| {
                let buffer = allocator
                    .create_buffer(SIZE.0 as u32, SIZE.1 as u32, Fourcc::Abgr8888, &[Modifier::Linear])
                    .unwrap();
                buffer.export().unwrap()
            })
            .collect();
        let mut blur = renderer.with_context(crate::blur::GaussianBlur::new).unwrap().unwrap();
        let shadow = renderer.with_context(crate::shadow::WindowShadowPipeline::new).unwrap().unwrap();
        let screen: Size<i32, Physical> = SIZE.into();
        let full = [Rectangle::from_size(screen)];
        let dock_id = Id::new();
        let dock_rect = rect(290, 720, 700, 68);
        let mut cache = GlassCache::default();

        let mut seed = 7u32;
        let mut random = move |n: i32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as i32 % n
        };
        let mut wins = vec![
            Win::new(rect(80, 90, 520, 380), None, false),
            Win::terminal(rect(300, 200, 560, 420)),
            Win::new(rect(500, 120, 620, 440), Some(WindowTone::Dark), false),
        ];
        let mut lower = Win::new(rect(900, 40, 300, 700), None, false);
        let mut wallpaper = 1u64;
        let mut frames = 0;
        for step in 0..160 {
            let idx = random(wins.len() as i32) as usize;
            let color = [random(100) as f32 / 100.0, random(100) as f32 / 100.0, random(100) as f32 / 100.0, 1.0];
            match random(9) {
                0 => wins[idx].move_to(random(900) - 100, random(500) - 60),
                1 | 2 => {
                    let alpha = if wins[idx].look.full_translucent { 0.1 } else { 1.0 };
                    wins[idx].paint([color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha]);
                }
                3 => wins[idx].look.active = !wins[idx].look.active,
                4 => {
                    let win = wins.remove(idx);
                    wins.push(win);
                }
                5 => wallpaper += 1,
                6 => lower.paint(color),
                7 if wins.len() < 5 => wins.push(Win::terminal(rect(random(700), random(400), 300 + random(300), 300))),
                7 => drop(wins.remove(idx)),
                _ => {}
            }
            for _ in 0..1 + random(6) {
                let plan = scene(&wins, &lower.surface, wallpaper);
                let look = DockLook { radii: (24.0, 24.0), refraction: Some(0.65) };
                let mut wanted = plan.window_keys();
                wanted.push((dock_id.clone(), plan.dock_key(dock_rect, look).unwrap()));
                cache.plan(&mut renderer, screen, wanted);
                let bytes: i64 = cache.entries.iter().map(Entry::pixels).sum();
                assert!(bytes <= area(screen));

                let mut images = Vec::new();
                for cached in [false, true] {
                    let mut bound = renderer.bind(&mut targets[frames % 3]).unwrap();
                    let mut frame = renderer.render(&mut bound, screen, Transform::Normal).unwrap();
                    frame.clear(Color32F::new(0.1, 0.1, 0.1, 1.0), &full).unwrap();
                    for i in 0..60 {
                        let v = (i as u64 * 37 + wallpaper * 11) as i32;
                        let at = rect(v * 53 % SIZE.0, v * 31 % SIZE.1, 150, 90);
                        let color = Color32F::new((v % 5) as f32 / 5.0, (v % 7) as f32 / 7.0, (v % 3) as f32 / 3.0, 1.0);
                        frame.draw_solid(at, &[Rectangle::from_size(at.size)], color).unwrap();
                    }
                    let draw = |frame: &mut smithay::backend::renderer::gles::GlesFrame<'_, '_>, win: &Win| {
                        let at = win.surface[0].geometry(Scale::from(1.0));
                        let [r, g, b, a] = win.color;
                        frame.draw_solid(at, &[Rectangle::from_size(at.size)], Color32F::new(r, g, b, a)).unwrap();
                    };
                    draw(&mut frame, &lower);
                    let p = *frame.projection();
                    for win in &wins {
                        let glass_rect = win.glass_rect();
                        frame
                            .with_context(|gl| {
                                shadow.render_shadow_alpha(gl, &p, win.look.rect, 20.0, win.look.active, 1.0, 1.0);
                                let Some(tone) = win.look.tone else { return };
                                if cached && cache.restore(gl, &p, &win.id) {
                                    return;
                                }
                                blur.capture_background_region(gl, &p, screen, glass_rect);
                                let glass = crate::cc_glass::WindowGlass {
                                    src: glass_rect,
                                    dst: glass_rect,
                                    radius: 20.0,
                                    scale: 1.0,
                                    tone,
                                    alpha: 1.0,
                                };
                                blur.render_window_glass(gl, &p, screen, &glass);
                                if cached {
                                    cache.store(gl, &p, &win.id);
                                }
                            })
                            .unwrap();
                        draw(&mut frame, win);
                    }
                    frame
                        .with_context(|gl| {
                            if cached && cache.restore(gl, &p, &dock_id) {
                                return;
                            }
                            blur.capture_background_region(gl, &p, screen, dock_rect);
                            blur.render_dock_refraction_blur_with_radii(
                                gl, &p, screen, dock_rect, 24.0, 24.0, 4.2, 1.0, 0.65, true,
                            );
                            if cached {
                                cache.store(gl, &p, &dock_id);
                            }
                        })
                        .unwrap();
                    let _ = frame.finish().unwrap();
                    let copy = renderer
                        .copy_framebuffer(&bound, Rectangle::from_size(SIZE.into()), Fourcc::Abgr8888)
                        .unwrap();
                    images.push(renderer.map_texture(&copy).unwrap().to_vec());
                }
                assert!(images[0] == images[1], "el fotograma {frames} (paso {step}) no coincide");
                frames += 1;
            }
        }
        let (reused, drawn) = cache.take_counts();
        assert!(!cache.broken && reused > 200 && drawn > 200, "copiados {reused}, dibujados {drawn}");
        println!("{frames} fotogramas iguales; cristales copiados {reused}, dibujados {drawn}");
    }
}

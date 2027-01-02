//! Ventana del escritorio de cada pantalla, solo con el tamaño que hace falta.
//!
//! Una ventana transparente a pantalla completa cuesta dos búferes del tamaño de la pantalla
//! (~16 MiB cada uno en Retina 2×, ~32 MiB a 4K) aunque apenas haya iconos dibujados. La rejilla,
//! sus menús y los vigilantes de la carpeta siguen vivos con la ventana oculta o compacta; lo que
//! se libera o encoge es la superficie Wayland.
//!
//! - **Sin iconos:** se oculta y desrealiza tras [`HIDE_AFTER`] segundos sin interacción.
//! - **Con iconos (y compositor compatible):** en reposo se recorta a la caja mínima que cubre los
//!   iconos visibles mediante [`ViewportOffset`], manteniendo coordenadas de pantalla completa en
//!   la rejilla `Fixed`. Se expande a pantalla completa solo cuando el compositor la pide
//!   ([`set_requested`]: pulsación en espacio vacío o arrastre en curso) y vuelve a encogerse tras
//!   [`HIDE_AFTER`] segundos en reposo.

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib, graphene, gsk, ApplicationWindow, Fixed, Orientation, Overlay};
use gtk4_layer_shell::{Edge, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// Margen antes de ocultarla o encogerla: soltar un archivo termina de copiarlo después de la suelta.
const HIDE_AFTER: Duration = Duration::from_secs(5);
/// Sin noticias del compositor en este tiempo, no sabe pedirla: se queda siempre visible.
const SUPPORT_WAIT: Duration = Duration::from_secs(3);
/// Margen lógico alrededor de los iconos en modo compacto (para sombras y borde de selección).
const COMPACT_ICON_PAD: i32 = 16;

thread_local! {
    static WINDOWS: RefCell<Vec<Weak<DesktopWindow>>> = const { RefCell::new(Vec::new()) };
    /// Pantallas pedidas por el compositor; `None` son todas.
    static REQUESTED: RefCell<HashSet<Option<String>>> = RefCell::new(HashSet::new());
    static SUPPORTED: Cell<Option<bool>> = const { Cell::new(None) };
    static COMPACT_SUPPORTED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceMode {
    FullScreen,
    Compact { x: i32, y: i32, w: i32, h: i32 },
}

/// Calcula la caja mínima que cubre `rects` (`(x, y, w, h)`) dentro de una pantalla `monitor` con
/// margen `pad`. Si cubre ≥ 85 % del área de la pantalla (o no hay rectángulos visibles), devuelve
/// [`SurfaceMode::FullScreen`].
fn compact_icon_bounds(
    rects: &[(f64, f64, f64, f64)],
    monitor: (i32, i32),
    pad: i32,
) -> SurfaceMode {
    let (mon_w, mon_h) = (monitor.0.max(1), monitor.1.max(1));
    let (mon_wf, mon_hf) = (f64::from(mon_w), f64::from(mon_h));
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut any = false;
    for &(x, y, w, h) in rects {
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            continue;
        }
        if w <= 0.0 || h <= 0.0 || x + w <= 0.0 || y + h <= 0.0 || x >= mon_wf || y >= mon_hf {
            continue;
        }
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x + w);
        max_y = max_y.max(y + h);
        any = true;
    }
    if !any {
        return SurfaceMode::FullScreen;
    }
    let x0 = (min_x.floor() as i32 - pad).clamp(0, mon_w - 1);
    let y0 = (min_y.floor() as i32 - pad).clamp(0, mon_h - 1);
    let x1 = (max_x.ceil() as i32 + pad).clamp(x0 + 1, mon_w);
    let y1 = (max_y.ceil() as i32 + pad).clamp(y0 + 1, mon_h);
    let w = x1 - x0;
    let h = y1 - y0;
    let area = i64::from(w) * i64::from(h);
    let screen_area = i64::from(mon_w) * i64::from(mon_h);
    if (x0 == 0 && y0 == 0 && w >= mon_w && h >= mon_h) || area * 100 >= screen_area * 85 {
        SurfaceMode::FullScreen
    } else {
        SurfaceMode::Compact { x: x0, y: y0, w, h }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ViewportOffset {
        pub(super) viewport: Cell<(i32, i32)>,
        pub(super) crop: Cell<Option<(i32, i32, i32, i32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ViewportOffset {
        const NAME: &'static str = "MalusDesktopViewportOffset";
        type Type = super::ViewportOffset;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for ViewportOffset {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ViewportOffset {
        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (w, h) = match self.crop.get() {
                Some((_, _, bw, bh)) => (bw, bh),
                None => self.viewport.get(),
            };
            let natural = if orientation == Orientation::Horizontal { w } else { h };
            (0, natural.max(1), -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let Some(child) = self.obj().first_child() else {
                return;
            };
            let (vw, vh) = self.viewport.get();
            if let Some((ox, oy, bw, bh)) = self.crop.get() {
                if (width - bw).abs() <= 2 && (height - bh).abs() <= 2 {
                    let min_w = child.measure(Orientation::Horizontal, -1).0;
                    let target_w = vw.max(width).max(min_w).max(1);
                    let min_h = child.measure(Orientation::Vertical, target_w).0;
                    let target_h = vh.max(height).max(min_h).max(1);
                    let tf = gsk::Transform::new()
                        .translate(&graphene::Point::new(-(ox as f32), -(oy as f32)));
                    child.allocate(target_w, target_h, -1, Some(tf));
                    return;
                }
            }
            let min_w = child.measure(Orientation::Horizontal, -1).0;
            let target_w = width.max(min_w).max(1);
            let min_h = child.measure(Orientation::Vertical, target_w).0;
            let target_h = height.max(min_h).max(1);
            child.allocate(target_w, target_h, -1, None);
        }
    }
}

glib::wrapper! {
    /// Contenedor que mantiene a su hijo `Overlay` en coordenadas de monitor completo mientras
    /// recorta y traslada la superficie Wayland a una subregión compacta `(ox, oy, bw, bh)`.
    pub struct ViewportOffset(ObjectSubclass<imp::ViewportOffset>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl ViewportOffset {
    fn new(viewport: (i32, i32)) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().viewport.set((viewport.0.max(1), viewport.1.max(1)));
        obj
    }

    fn set_child(&self, child: Option<&impl IsA<gtk4::Widget>>) {
        while let Some(existing) = self.first_child() {
            existing.unparent();
        }
        if let Some(c) = child {
            c.set_parent(self);
        }
        self.queue_resize();
    }

    fn set_viewport(&self, w: i32, h: i32) {
        let next = (w.max(1), h.max(1));
        if self.imp().viewport.replace(next) != next {
            self.queue_resize();
        }
    }

    fn set_crop(&self, crop: Option<(i32, i32, i32, i32)>) {
        if self.imp().crop.replace(crop) != crop {
            self.queue_resize();
            self.queue_allocate();
            self.queue_draw();
        }
    }
}

pub(crate) struct DesktopWindow {
    window: ApplicationWindow,
    monitor: Option<gtk4::gdk::Monitor>,
    on_demand: bool,
    viewport: Option<ViewportOffset>,
    desktop_size: Cell<(i32, i32)>,
    mode: Cell<Option<SurfaceMode>>,
    /// Hijos de la rejilla de iconos; `None` si la ventana no debe ocultarse nunca.
    icons: RefCell<Option<(Fixed, gio::ListModel)>>,
    last_needed: Cell<Instant>,
    hide_timer: RefCell<Option<glib::SourceId>>,
}

impl DesktopWindow {
    /// Con `on_demand` a `false` se muestra siempre sin recorte compacto.
    pub(crate) fn new(
        window: &ApplicationWindow,
        monitor: Option<&gtk4::gdk::Monitor>,
        host: &Overlay,
        desktop_size: (i32, i32),
        on_demand: bool,
    ) -> Rc<Self> {
        let viewport = if on_demand {
            let vp = ViewportOffset::new(desktop_size);
            vp.set_child(Some(host));
            window.set_child(Some(&vp));
            Some(vp)
        } else {
            window.set_child(Some(host));
            None
        };
        let this = Rc::new(Self {
            window: window.clone(),
            monitor: monitor.cloned(),
            on_demand,
            viewport,
            desktop_size: Cell::new((desktop_size.0.max(1), desktop_size.1.max(1))),
            mode: Cell::new(None),
            icons: RefCell::new(None),
            last_needed: Cell::new(Instant::now()),
            hide_timer: RefCell::new(None),
        });
        if on_demand {
            this.track(host);
            let weak = Rc::downgrade(&this);
            window.connect_is_active_notify(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.update();
                }
            });
        }
        WINDOWS.with(|w| {
            let mut w = w.borrow_mut();
            w.retain(|d| d.strong_count() > 0);
            w.push(Rc::downgrade(&this));
        });
        this.update();
        this
    }

    pub(crate) fn clear_host(&self) {
        if let Some(ref vp) = self.viewport {
            vp.set_child(gtk4::Widget::NONE);
        } else {
            self.window.set_child(gtk4::Widget::NONE);
        }
    }

    pub(crate) fn set_host(self: &Rc<Self>, host: &Overlay, desktop_size: (i32, i32)) {
        let size = (desktop_size.0.max(1), desktop_size.1.max(1));
        self.desktop_size.set(size);
        if let Some(ref vp) = self.viewport {
            vp.set_viewport(size.0, size.1);
            vp.set_child(Some(host));
        } else {
            self.window.set_child(Some(host));
        }
        if self.on_demand {
            self.track(host);
        }
        self.update();
    }

    /// Vigila la rejilla de `host` (al crear la ventana y cada vez que se rehace su contenido).
    pub(crate) fn track(self: &Rc<Self>, host: &Overlay) {
        let mut child = host.first_child();
        let mut icons = None;
        while let Some(w) = child {
            child = w.next_sibling();
            if let Ok(fixed) = w.downcast::<Fixed>() {
                icons = Some(fixed);
                break;
            }
        }
        *self.icons.borrow_mut() = icons.map(|fixed| {
            let children = fixed.observe_children();
            let weak = Rc::downgrade(self);
            // Rehacer la rejilla la vacía y la llena seguido: se mira cuando ha terminado.
            let pending = Rc::new(Cell::new(false));
            children.connect_items_changed(move |_, _, _, _| {
                if pending.replace(true) {
                    return;
                }
                let weak = weak.clone();
                let pending = pending.clone();
                glib::idle_add_local_once(move || {
                    pending.set(false);
                    if let Some(this) = weak.upgrade() {
                        this.update();
                    }
                });
            });
            (fixed, children)
        });
    }

    fn has_icons(&self) -> bool {
        let icons = self.icons.borrow();
        let Some((fixed, _)) = icons.as_ref() else {
            return true;
        };
        let mut child = fixed.first_child();
        while let Some(w) = child {
            if !w.has_css_class("desktop-rubberband") {
                return true;
            }
            child = w.next_sibling();
        }
        false
    }

    fn monitor_size(&self) -> (i32, i32) {
        if let Some(ref m) = self.monitor {
            let geo = m.geometry();
            if geo.width() > 0 && geo.height() > 0 {
                return (geo.width(), geo.height());
            }
        }
        self.desktop_size.get()
    }

    fn compute_icon_mode(&self) -> SurfaceMode {
        let icons = self.icons.borrow();
        let Some((fixed, _)) = icons.as_ref() else {
            return SurfaceMode::FullScreen;
        };
        let mut rects = Vec::new();
        let mut child = fixed.first_child();
        while let Some(w) = child {
            child = w.next_sibling();
            if w.has_css_class("desktop-rubberband") || !w.is_visible() {
                continue;
            }
            let (x, y) = fixed.child_position(&w);
            let (cw, ch) = if w.width() > 0 && w.height() > 0 {
                (f64::from(w.width()), f64::from(w.height()))
            } else {
                let nat_w = w.measure(Orientation::Horizontal, -1).1.max(1);
                let nat_h = w.measure(Orientation::Vertical, nat_w).1.max(1);
                (f64::from(nat_w), f64::from(nat_h))
            };
            rects.push((x, y, cw, ch));
        }
        compact_icon_bounds(&rects, self.monitor_size(), COMPACT_ICON_PAD)
    }

    fn apply_mode(&self, next: SurfaceMode) {
        if !self.on_demand || !gtk4_layer_shell::is_supported() {
            return;
        }
        let prev = self.mode.get();
        if prev == Some(next) {
            return;
        }
        let (mon_w, mon_h) = self.monitor_size();
        if let Some(ref vp) = self.viewport {
            vp.set_viewport(mon_w, mon_h);
        }
        match next {
            SurfaceMode::FullScreen => {
                for edge in [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left] {
                    self.window.set_anchor(edge, true);
                    self.window.set_margin(edge, 0);
                }
                self.window.set_default_size(mon_w, mon_h);
                if let Some(ref vp) = self.viewport {
                    vp.set_crop(None);
                }
            }
            SurfaceMode::Compact { x, y, w, h } => {
                self.window.set_anchor(Edge::Top, true);
                self.window.set_anchor(Edge::Left, true);
                self.window.set_anchor(Edge::Right, false);
                self.window.set_anchor(Edge::Bottom, false);
                self.window.set_margin(Edge::Left, x);
                self.window.set_margin(Edge::Top, y);
                self.window.set_margin(Edge::Right, 0);
                self.window.set_margin(Edge::Bottom, 0);
                self.window.set_default_size(w, h);
                if let Some(ref vp) = self.viewport {
                    vp.set_crop(Some((x, y, w, h)));
                }
            }
        }
        self.mode.set(Some(next));
        if matches!(prev, Some(SurfaceMode::FullScreen))
            && matches!(next, SurfaceMode::Compact { .. })
        {
            tracing::debug!(
                "🖥️ [Desktop] Superficie de iconos compactada en {:?}: {:?}",
                self.output(),
                next
            );
            glib::timeout_add_local_once(Duration::from_millis(300), || {
                malus_de_common::memory::release_free_heap();
            });
        }
    }

    /// Conector de su monitor. Se consulta cada vez: al conectar una pantalla llega después.
    fn output(&self) -> Option<String> {
        self.monitor
            .as_ref()
            .and_then(|m| m.connector())
            .map(|c| c.to_string())
    }

    fn is_requested(&self) -> bool {
        REQUESTED.with(|r| {
            let r = r.borrow();
            if r.contains(&None) {
                return true;
            }
            let output = self.output();
            output.is_some() && r.contains(&output)
        })
    }

    fn ensure_idle_timer(self: &Rc<Self>) {
        if self.hide_timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(this) if this.keep_waiting() => glib::ControlFlow::Continue,
            Some(this) => {
                this.hide_timer.borrow_mut().take();
                glib::ControlFlow::Break
            }
            None => glib::ControlFlow::Break,
        });
        *self.hide_timer.borrow_mut() = Some(source);
    }

    /// Muestra, expande o programa ocultar/compactar la ventana según el estado actual.
    pub(crate) fn update(self: &Rc<Self>) {
        let shown = self.window.is_visible();
        let has_icons = self.has_icons();
        let requested = self.is_requested();
        let compact_ok = self.on_demand && COMPACT_SUPPORTED.get();

        if has_icons {
            if requested || !compact_ok {
                self.last_needed.set(Instant::now());
                self.apply_mode(SurfaceMode::FullScreen);
            } else if !shown || matches!(self.mode.get(), Some(SurfaceMode::Compact { .. })) {
                self.apply_mode(self.compute_icon_mode());
            }
            if !shown {
                self.window.present();
            }
            if compact_ok && matches!(self.mode.get(), None | Some(SurfaceMode::FullScreen)) {
                self.ensure_idle_timer();
            }
            return;
        }

        if requested || SUPPORTED.get() == Some(false) {
            self.last_needed.set(Instant::now());
            self.apply_mode(SurfaceMode::FullScreen);
            if !shown {
                self.window.present();
            }
        }
        if self.window.is_visible() {
            self.ensure_idle_timer();
        }
    }

    /// Una vuelta del temporizador: oculta (sin iconos) o compacta (con iconos) tras [`HIDE_AFTER`].
    fn keep_waiting(&self) -> bool {
        if !self.window.is_visible() || SUPPORTED.get() == Some(false) {
            return false;
        }
        let has_icons = self.has_icons();
        if has_icons && !(self.on_demand && COMPACT_SUPPORTED.get()) {
            return false;
        }
        if self.is_requested()
            || self.window.is_active()
            || crate::any_registered_popover_visible()
        {
            self.last_needed.set(Instant::now());
            return true;
        }
        if self.last_needed.get().elapsed() < HIDE_AFTER {
            return true;
        }
        if has_icons {
            let next = self.compute_icon_mode();
            self.apply_mode(next);
            return false;
        }
        tracing::debug!("🖥️ [Desktop] Escritorio vacío en {:?}: ventana oculta", self.output());
        self.window.set_visible(false);
        // Oculta, GTK aún conserva un búfer en caché; sin superficie, ninguno.
        gtk4::prelude::WidgetExt::unrealize(&self.window);
        self.mode.set(None);
        malus_de_common::memory::release_free_heap();
        false
    }
}

impl Drop for DesktopWindow {
    fn drop(&mut self) {
        if let Some(source) = self.hide_timer.borrow_mut().take() {
            source.remove();
        }
    }
}

fn update_all() {
    let windows: Vec<Rc<DesktopWindow>> =
        WINDOWS.with(|w| w.borrow().iter().filter_map(Weak::upgrade).collect());
    for w in windows {
        w.update();
    }
}

/// El compositor pide la ventana de `output` (todas si es `None`) o deja de necesitarla.
pub(crate) fn set_requested(output: Option<String>, needed: bool, compact_supported: bool) {
    SUPPORTED.set(Some(true));
    if compact_supported {
        COMPACT_SUPPORTED.set(true);
    }
    REQUESTED.with(|r| {
        let mut r = r.borrow_mut();
        if needed {
            r.insert(output);
        } else {
            r.remove(&output);
        }
    });
    update_all();
}

/// Si el compositor no sabe pedir la ventana (una versión anterior u otro compositor), el
/// escritorio vacío no recibiría ningún clic: en ese caso se queda siempre visible.
pub(crate) fn watch_compositor_support() {
    glib::timeout_add_local_once(SUPPORT_WAIT, || {
        if SUPPORTED.get().is_none() {
            tracing::info!("🖥️ [Desktop] Sin ventana a demanda en este compositor; se deja fija");
            SUPPORTED.set(Some(false));
            update_all();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_icon_bounds_crops_sparse_desktop_and_ignores_offscreen() {
        let one = [(1150.0, 48.0, 96.0, 110.0), (-5000.0, -5000.0, 96.0, 110.0)];
        assert_eq!(
            compact_icon_bounds(&one, (1280, 800), COMPACT_ICON_PAD),
            SurfaceMode::Compact { x: 1134, y: 32, w: 128, h: 142 }
        );

        let full = [(0.0, 0.0, 1280.0, 800.0)];
        assert_eq!(
            compact_icon_bounds(&full, (1280, 800), COMPACT_ICON_PAD),
            SurfaceMode::FullScreen
        );

        assert_eq!(
            compact_icon_bounds(&[], (1280, 800), COMPACT_ICON_PAD),
            SurfaceMode::FullScreen
        );
    }
}

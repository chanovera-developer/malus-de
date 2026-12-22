//! Cápsula de cristal (Liquid Glass) para las barras de herramientas estilo Finder (Branches,
//! Ajustes…).
//!
//! `GlassPill` hereda de `GtkBox` para sustituir a las cajas de la barra sin cambiar el resto del
//! código, y dibuja:
//! - el cristal ([`malus_de_common::toolbar_glass`]): deforma lo que pasa por debajo si la barra es un
//!   [`FrostedHeaderOverlay`], y si no, es un velo translúcido. Es squircle (`n = 4.2`, como las
//!   esquinas de la ventana), con radio **concéntrico** al de la ventana:
//!   `radio_ventana − separación al borde`;
//! - el resaltado del botón en hover/pulsado/activo, también squircle y concéntrico a la cápsula:
//!   `radio_cápsula − margen interior`. Si la cápsula tiene un solo botón, la cubre entera.
//!
//! Los separadores verticales se ocultan junto al botón resaltado, como en Finder. Las animaciones
//! ([`PillMotion`]) y los niveles están medidos en el Finder de macOS Tahoe: al pulsar, la cápsula crece y
//! se ilumina; en una ventana en segundo plano queda lisa y con los iconos atenuados.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use malus_de_common::frosted_header::FrostedHeaderOverlay;
use malus_de_common::toolbar_glass::GlassSlot;
use std::rc::Rc;

fn squircle_path(cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64) {
    malus_de_common::icon_selection::squircle_path_4corners(cr, 0.0, 0.0, w, h, radius, true, true, true, true);
}

/// Separación entre la cápsula y el borde de la ventana (= padding de `.branches-header-toolbar`).
pub const TOOLBAR_EDGE_GAP: f64 = 8.0;

const DIVIDER_CLASS: &str = "branches-pill-divider";

pub use crate::tokens::concentric_radius;

/// Radio de la cápsula de la barra de herramientas según el radio de ventana configurado.
pub fn toolbar_pill_radius(height: f64) -> f64 {
    let window_r = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
    concentric_radius(window_r, TOOLBAR_EDGE_GAP, height)
}

/// Tema oscuro si el color de primer plano del widget es claro (vale con libadwaita o sin él).
pub fn widget_is_dark(widget: &impl IsA<gtk4::Widget>) -> bool {
    let fg = widget.as_ref().color();
    (0.299 * fg.red() + 0.587 * fg.green() + 0.114 * fg.blue()) > 0.5
}

/// Alto común de los campos de búsqueda (buscador de Branches y filtro de Ajustes): el de las
/// cápsulas de la barra de herramientas (medidas de Finder).
pub const SEARCH_FIELD_HEIGHT: i32 = 37;
/// Grosor del borde de un campo de texto en reposo.
pub const INPUT_BORDER_WIDTH: f64 = 1.5;
/// Grosor del anillo de acento de un campo de texto con el foco.
pub const INPUT_FOCUS_RING_WIDTH: f64 = 2.5;

/// Contorno compartido de los campos de texto de cristal (Branches y Ajustes). El relleno lo pinta
/// cada llamador antes. Sin foco: brillo Liquid Glass y borde de [`INPUT_BORDER_WIDTH`]. Con foco:
/// anillo de color de acento de [`INPUT_FOCUS_RING_WIDTH`] (sin brillo, como en macOS).
pub fn paint_glass_input_outline(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    radius: f64,
    dark: bool,
    focused: bool,
) {
    if !focused {
        paint_glass_rim(cr, w, h, radius, dark);
    }
    let lw = if focused { INPUT_FOCUS_RING_WIDTH } else { INPUT_BORDER_WIDTH };
    if cr.save().is_ok() {
        let inset = lw / 2.0;
        cr.translate(inset, inset);
        squircle_path(
            cr,
            (w - lw).max(1.0),
            (h - lw).max(1.0),
            (radius - inset).max(0.0),
        );
        if focused {
            let (r, g, b) = malus_de_common::config::load_accent_color();
            cr.set_source_rgba(r, g, b, if dark { 0.85 } else { 0.80 });
        } else if dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.12);
        }
        cr.set_line_width(lw);
        let _ = cr.stroke();
        let _ = cr.restore();
    }
}

/// Brillo Liquid Glass (el mismo de los menús, del Dock y del compositor): un velo suave en las
/// zonas curvas superior e inferior y 4 capas emplumadas de reflejo que abrazan las curvas y se
/// desvanecen en los laterales.
pub fn paint_glass_rim(cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64, dark: bool) {
    if w < 4.0 || h < 4.0 || cr.save().is_err() {
        return;
    }
    let reduce = malus_de_common::config::load_reduce_transparency();
    let r = radius.min(w / 2.0).min(h / 2.0);
    let curve_span = (r * 0.92).max(16.0).min(h * 0.44);
    let top_stop = (curve_span / h).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    squircle_path(cr, w, h, r);
    cr.clip();

    if !reduce {
        let (ts, bs) = if dark { (0.055, 0.03) } else { (0.12, 0.06) };
        let sheen = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(0.0, 0.0, w, h);
        let _ = cr.fill();
    }

    let (top_peak, bot_peak) = match (reduce, dark) {
        (true, true) => (0.14, 0.08),
        (true, false) => (0.22, 0.14),
        (false, true) => (0.24, 0.15),
        (false, false) => (0.34, 0.22),
    };
    // (separación hacia dentro, grosor de línea, multiplicador de intensidad)
    let layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];
    for (inset, line_width, mult) in layers {
        let (iw, ih) = (w - inset * 2.0, h - inset * 2.0);
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        cr.save().ok();
        cr.translate(inset, inset);
        squircle_path(cr, iw, ih, (r - inset).max(1.0));
        cr.restore().ok();
        let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
        let (tp, bp) = ((top_peak * mult).min(1.0), (bot_peak * mult).min(1.0));
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.28, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.65, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        cr.set_line_width(line_width);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
}

/// Primer `Button` del subárbol (el propio widget, el botón interno de un `MenuButton` o el de
/// una ranura personalizable de la barra).
///
/// No cuenta el botón que su contenedor ha retirado (la lupa cuando ya es un campo de búsqueda).
fn find_button(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
    if widget.is::<gtk4::Button>() {
        return widget.is_child_visible().then(|| widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(b) = find_button(&c) {
            return Some(b);
        }
        child = c.next_sibling();
    }
    None
}

/// Lo que crece la cápsula al pulsarla, en puntos: ancho y alto totales.
const PRESS_GROW: (f64, f64) = (3.0, 2.0);
/// Constantes de tiempo, en segundos.
const PRESS_TAU: f64 = 0.025;
const RELEASE_TAU: f64 = 0.030;
const GLOW_OUT_TAU: f64 = 0.130;
const HELD_TAU: f64 = 0.080;
const LEAVE_TAU: f64 = 0.040;
/// Un clic muy corto también se tiene que ver.
const MIN_PRESS_US: i64 = 110_000;
/// Opacidad del resaltado de un botón elegido o con su menú abierto.
const HIGHLIGHT_ALPHA: f64 = 0.095;
/// Fracción de ese resaltado al pasar el puntero (en oscuro es la misma que elegido).
const HOVER_LEVEL_LIGHT: f64 = 0.53;

/// Avanza `value` hacia `target` de forma exponencial y se clava al llegar.
fn approach(value: f64, target: f64, tau: f64, dt: f64) -> f64 {
    let next = target + (value - target) * (-dt / tau).exp();
    if (next - target).abs() < 0.004 { target } else { next }
}

/// Animación de una cápsula al pulsarla.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct PillMotion {
    /// 1 = crecida del todo.
    press: f64,
    /// 1 = iluminada del todo. Se apaga más despacio que `press`.
    glow: f64,
}

impl PillMotion {
    fn step(self, pressed: bool, dt: f64) -> Self {
        let target = f64::from(pressed);
        Self {
            press: approach(self.press, target, if pressed { PRESS_TAU } else { RELEASE_TAU }, dt),
            glow: approach(self.glow, target, if pressed { PRESS_TAU } else { GLOW_OUT_TAU }, dt),
        }
    }

    fn settled(self, pressed: bool) -> bool {
        let target = f64::from(pressed);
        self.press == target && self.glow == target
    }
}

/// Resaltado que le toca a un botón, de 0 a 1. `held`: elegido o con su menú abierto.
fn highlight_target(hover: bool, held: bool, dark: bool) -> f64 {
    match (held, hover) {
        (true, _) => 1.0,
        (false, true) if dark => 1.0,
        (false, true) => HOVER_LEVEL_LIGHT,
        (false, false) => 0.0,
    }
}

/// El resaltado del puntero aparece al instante; el de elegido y las salidas se funden.
fn step_highlight(level: f64, target: f64, held: bool, dt: f64) -> f64 {
    if target > level {
        if held { approach(level, target, HELD_TAU, dt) } else { target }
    } else {
        approach(level, target, LEAVE_TAU, dt)
    }
}

mod imp {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Un hijo de la cápsula con su botón y su resaltado actual.
    pub(super) struct Slot {
        child: glib::WeakRef<gtk4::Widget>,
        button: glib::WeakRef<gtk4::Widget>,
        handler: Option<glib::SignalHandlerId>,
        level: f64,
    }

    impl Drop for Slot {
        fn drop(&mut self) {
            if let (Some(button), Some(id)) = (self.button.upgrade(), self.handler.take()) {
                button.disconnect(id);
            }
        }
    }

    #[derive(Default)]
    pub struct GlassPill {
        glass: Rc<GlassSlot>,
        slots: RefCell<Vec<Slot>>,
        motion: Cell<PillMotion>,
        /// Centro del último botón pulsado, desde la esquina de la cápsula.
        press_at: Cell<(f64, f64)>,
        press_since: Cell<Option<i64>>,
        ticking: Cell<bool>,
        last_tick: Cell<i64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GlassPill {
        const NAME: &'static str = "MalusGlassPill";
        type Type = super::GlassPill;
        type ParentType = gtk4::Box;
    }

    impl ObjectImpl for GlassPill {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_css_class("branches-toolbar-pill");
            obj.set_valign(gtk4::Align::Center);
        }
    }

    impl GlassPill {
        fn in_background(&self) -> bool {
            self.obj().state_flags().contains(gtk4::StateFlags::BACKDROP)
        }

        /// Sigue a los botones que haya ahora en la cápsula.
        fn sync_slots(&self, children: &[gtk4::Widget]) {
            let mut slots = self.slots.borrow_mut();
            let button_of = |c: &gtk4::Widget| if c.has_css_class(DIVIDER_CLASS) { None } else { find_button(c) };
            let same = slots.len() == children.len()
                && slots.iter().zip(children).all(|(s, c)| {
                    s.child.upgrade().as_ref() == Some(c) && s.button.upgrade() == button_of(c)
                });
            if same {
                return;
            }
            let levels: Vec<(Option<gtk4::Widget>, f64)> = slots.iter().map(|s| (s.child.upgrade(), s.level)).collect();
            *slots = children
                .iter()
                .map(|child| {
                    let button = button_of(child);
                    let handler = button.as_ref().map(|b| {
                        let pill = self.obj().downgrade();
                        b.connect_state_flags_changed(move |b, _| {
                            if let Some(pill) = pill.upgrade() {
                                pill.imp().button_changed(b);
                            }
                        })
                    });
                    Slot {
                        child: child.downgrade(),
                        button: button.map(|b| b.downgrade()).unwrap_or_default(),
                        handler,
                        level: levels.iter().find(|(c, _)| c.as_ref() == Some(child)).map_or(0.0, |(_, l)| *l),
                    }
                })
                .collect();
        }

        fn button_changed(&self, button: &gtk4::Widget) {
            let obj = self.obj();
            let pressed = button.is_sensitive() && button.state_flags().contains(gtk4::StateFlags::ACTIVE);
            if pressed && !self.in_background() {
                if let (Some(b), Some(outer)) = (button.compute_bounds(&*obj), obj.compute_bounds(&*obj)) {
                    self.press_at.set((
                        f64::from(b.x() - outer.x() + b.width() * 0.5),
                        f64::from(b.y() - outer.y() + b.height() * 0.5),
                    ));
                }
                self.press_since.set(Some(glib::monotonic_time()));
            }
            obj.queue_draw();
        }

        fn is_pressed(&self) -> bool {
            let Some(since) = self.press_since.get() else { return false };
            let held = self.slots.borrow().iter().filter_map(|s| s.button.upgrade()).any(|b| {
                b.is_mapped() && b.is_sensitive() && b.state_flags().contains(gtk4::StateFlags::ACTIVE)
            });
            if held || glib::monotonic_time() - since < MIN_PRESS_US {
                return true;
            }
            self.press_since.set(None);
            false
        }

        /// Avanza las animaciones `dt` segundos. Devuelve si queda algo por animar.
        fn advance(&self, dt: f64) -> bool {
            let obj = self.obj();
            let dark = widget_is_dark(&*obj);
            let background = self.in_background();
            let pressed = !background && self.is_pressed();
            let animated = obj.settings().is_gtk_enable_animations();
            let mut busy = false;
            for slot in self.slots.borrow_mut().iter_mut() {
                let (hover, held) = match (slot.child.upgrade(), slot.button.upgrade()) {
                    (Some(c), Some(b)) if c.is_visible() && b.is_sensitive() => {
                        let flags = b.state_flags();
                        // Finder no resalta al pasar el puntero por una ventana en segundo plano.
                        (
                            !background && flags.intersects(gtk4::StateFlags::PRELIGHT | gtk4::StateFlags::ACTIVE),
                            flags.contains(gtk4::StateFlags::CHECKED) || b.has_css_class("active"),
                        )
                    }
                    _ => (false, false),
                };
                let target = highlight_target(hover, held, dark);
                slot.level = if animated && !background { step_highlight(slot.level, target, held, dt) } else { target };
                busy |= slot.level != target;
            }
            let motion = if animated && !background { self.motion.get().step(pressed, dt) } else { PillMotion::default() };
            self.motion.set(motion);
            // Mientras se mantiene pulsada no hay nada que mover: el cambio de estado del botón
            // redibuja. La espera mínima de un clic corto sí necesita fotogramas.
            busy || (animated && !background && (!motion.settled(pressed) || (pressed && !self.any_active())))
        }

        fn any_active(&self) -> bool {
            self.slots
                .borrow()
                .iter()
                .filter_map(|s| s.button.upgrade())
                .any(|b| b.state_flags().contains(gtk4::StateFlags::ACTIVE))
        }

        fn start_ticking(&self) {
            if self.ticking.replace(true) {
                return;
            }
            self.last_tick.set(0);
            self.obj().add_tick_callback(|pill, clock| {
                let imp = pill.imp();
                let now = clock.frame_time();
                let last = imp.last_tick.replace(now);
                let dt = if last == 0 { 1.0 / 60.0 } else { (now - last) as f64 / 1e6 };
                let busy = imp.advance(dt.clamp(0.0, 0.1));
                pill.queue_draw();
                imp.ticking.set(busy);
                if busy { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }

        /// Luz de una cápsula pulsada: en claro se vuelve blanca; en oscuro la luz sale del botón.
        fn paint_glow(&self, cr: &gtk4::cairo::Context, w: f64, h: f64, radius: f64, dark: bool) {
            const INSET: f64 = 0.75;
            let glow = self.motion.get().glow;
            if glow <= 0.0 || w <= 4.0 || h <= 4.0 || cr.save().is_err() {
                return;
            }
            cr.translate(INSET, INSET);
            squircle_path(cr, w - 2.0 * INSET, h - 2.0 * INSET, (radius - INSET).max(0.0));
            if dark {
                let (x, y) = self.press_at.get();
                let reach = 140.0;
                let light = gtk4::cairo::RadialGradient::new(x - INSET, y - INSET, 0.0, x - INSET, y - INSET, reach);
                for i in 0..=8 {
                    let t = f64::from(i) / 8.0;
                    let t = t * t;
                    light.add_color_stop_rgba(t, 1.0, 1.0, 1.0, glow * (0.04 + 0.18 * (-t * reach / 28.0).exp()));
                }
                let _ = cr.set_source(&light);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, glow);
            }
            let _ = cr.fill();
            let _ = cr.restore();
        }
    }

    impl WidgetImpl for GlassPill {
        fn map(&self) {
            self.parent_map();
            FrostedHeaderOverlay::plug_glass(&*self.obj(), &self.glass, toolbar_pill_radius);
        }

        fn unmap(&self) {
            self.motion.set(PillMotion::default());
            self.press_since.set(None);
            self.parent_unmap();
        }

        fn state_flags_changed(&self, old: &gtk4::StateFlags) {
            self.parent_state_flags_changed(old);
            if (*old ^ self.obj().state_flags()).contains(gtk4::StateFlags::BACKDROP) {
                self.obj().queue_draw();
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            // En GTK4 el origen del snapshot es la caja de contenido (sin padding): la cápsula
            // debe cubrir la caja completa, con su margen interior, así que usamos los límites
            // del propio widget (border box), que empiezan en (−padding, −padding).
            let Some(outer) = obj.compute_bounds(&*obj) else { return };
            let (ox, oy) = (outer.x() as f64, outer.y() as f64);
            let w = outer.width() as f64;
            let h = outer.height() as f64;
            let children: Vec<gtk4::Widget> =
                std::iter::successors(obj.first_child(), |c| c.next_sibling()).collect();
            if w < 2.0 || h < 2.0 || !children.iter().any(|c| c.is_visible()) {
                return;
            }
            self.sync_slots(&children);
            if self.advance(0.0) {
                self.start_ticking();
            }

            let pill_r = toolbar_pill_radius(h);
            let dark = widget_is_dark(&*obj);
            let background = self.in_background();
            let motion = self.motion.get();

            snapshot.save();
            if motion.press > 0.0 {
                let (cx, cy) = (outer.x() + outer.width() * 0.5, outer.y() + outer.height() * 0.5);
                snapshot.translate(&gtk4::graphene::Point::new(cx, cy));
                snapshot.scale(
                    (1.0 + motion.press * PRESS_GROW.0 / w) as f32,
                    (1.0 + motion.press * PRESS_GROW.1 / h) as f32,
                );
                snapshot.translate(&gtk4::graphene::Point::new(-cx, -cy));
            }

            self.glass.draw(obj.upcast_ref(), pill_r, snapshot);

            let levels: Vec<f64> = self.slots.borrow().iter().map(|s| s.level).collect();
            let buttons = {
                let slots = self.slots.borrow();
                slots.iter().zip(&children).filter(|(s, c)| s.handler.is_some() && c.is_visible()).count()
            };
            // Con la cápsula iluminada el resaltado se aclara, y al soltar vuelve con ella.
            let veil = 1.0 - motion.glow * if self.any_active() { 0.4 } else { 1.0 };

            if motion.glow > 0.0 || levels.iter().any(|l| *l > 0.0) {
                let cr = snapshot.append_cairo(&outer);
                cr.translate(ox, oy);
                self.paint_glow(&cr, w, h, pill_r, dark);
                for (child, level) in children.iter().zip(&levels) {
                    let alpha = level * HIGHLIGHT_ALPHA * if dark { 1.0 } else { veil };
                    if alpha <= 0.0 {
                        continue;
                    }
                    // Coordenadas relativas a la esquina exterior de la cápsula.
                    let (bx, by, bw, bh) = if buttons == 1 {
                        (0.5, 0.5, w - 1.0, h - 1.0)
                    } else {
                        let Some(b) = child.compute_bounds(&*obj) else { continue };
                        (b.x() as f64 - ox, b.y() as f64 - oy, b.width() as f64, b.height() as f64)
                    };
                    if bw < 1.0 || bh < 1.0 || cr.save().is_err() {
                        continue;
                    }
                    // Margen interior real entre cápsula y botón → radio concéntrico.
                    let inset = by.min(bx).max(0.0);
                    cr.translate(bx, by);
                    squircle_path(&cr, bw, bh, (pill_r - inset).clamp(0.0, bh / 2.0));
                    let v = if dark { 1.0 } else { 0.0 };
                    cr.set_source_rgba(v, v, v, alpha);
                    let _ = cr.fill();
                    let _ = cr.restore();
                }
            }

            // Hijos; el separador desaparece junto a un botón resaltado.
            for (i, child) in children.iter().enumerate() {
                if child.has_css_class(DIVIDER_CLASS) {
                    let lit = |i: usize| levels.get(i).is_some_and(|l| *l > 0.0);
                    if (i > 0 && lit(i - 1)) || lit(i + 1) {
                        continue;
                    }
                    obj.snapshot_child(child, snapshot);
                    continue;
                }
                // El CSS ya atenúa los desactivados al 36 %: aquí solo se ajustan al modo oscuro, y en
                // segundo plano todos quedan iguales.
                let enabled = find_button(child).is_none_or(|b| b.is_sensitive());
                let opacity = match (enabled, background, dark) {
                    (true, false, _) | (false, _, false) => 1.0,
                    (true, true, false) => 0.36,
                    (true, true, true) => 0.24,
                    (false, _, true) => 0.67,
                };
                if opacity < 1.0 {
                    snapshot.push_opacity(opacity);
                    obj.snapshot_child(child, snapshot);
                    snapshot.pop();
                } else {
                    obj.snapshot_child(child, snapshot);
                }
            }
            snapshot.restore();
        }
    }

    impl BoxImpl for GlassPill {}
}

glib::wrapper! {
    pub struct GlassPill(ObjectSubclass<imp::GlassPill>)
        @extends gtk4::Box, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::Orientable;
}

impl GlassPill {
    /// Cápsula horizontal vacía, ya como `GtkBox` para encajar en el código existente.
    pub fn new_box() -> gtk4::Box {
        let pill: Self = glib::Object::builder()
            .property("orientation", gtk4::Orientation::Horizontal)
            .property("spacing", 0)
            .build();
        pill.upcast()
    }
}

/// Redibuja las cápsulas de un árbol de widgets (p. ej. tras cambiar el radio de la ventana).
pub fn redraw_pills_in(root: &gtk4::Widget) {
    if root.is::<GlassPill>() {
        root.queue_draw();
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        redraw_pills_in(&c);
        child = c.next_sibling();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressing_grows_fast_and_the_light_fades_slower() {
        let frame = 1.0 / 60.0;
        let mut m = PillMotion::default();
        for _ in 0..6 {
            m = m.step(true, frame);
        }
        assert!(m.press > 0.95 && m.glow > 0.95, "en 100 ms ya está arriba: {m:?}");
        for _ in 0..6 {
            m = m.step(false, frame);
        }
        assert!(m.press < 0.06 && m.glow > 0.4, "vuelve a su tamaño antes de apagarse: {m:?}");
        let mut frames = 0;
        while !m.settled(false) {
            m = m.step(false, frame);
            frames += 1;
            assert!(frames < 60, "la animación termina");
        }
    }

    #[test]
    fn hover_is_instant_and_selection_fades() {
        let hover = highlight_target(true, false, false);
        assert_eq!(step_highlight(0.0, hover, false, 0.0), hover);
        let held = step_highlight(hover, highlight_target(true, true, false), true, 0.016);
        assert!(held > hover && held < 1.0);
        assert!(step_highlight(1.0, 0.0, false, 0.2) < 0.02);
        assert_eq!(highlight_target(false, false, true), 0.0);
    }

    #[test]
    fn concentric_radius_subtracts_gap_and_caps_at_half_height() {
        // Ventana 32 px, separación 10 px → 22 px, pero una cápsula de 36 px se queda en 18.
        assert_eq!(concentric_radius(32.0, 10.0, 36.0), 18.0);
        // Ventana 20 px → 10 px (squircle visible, no cápsula).
        assert_eq!(concentric_radius(20.0, 10.0, 36.0), 10.0);
        // Ventana más pequeña que la separación → esquinas rectas.
        assert_eq!(concentric_radius(6.0, 10.0, 36.0), 0.0);
    }
}



/// Campo de texto de cristal: cápsula squircle con relleno de cristal, brillo y borde, que pasa
/// a anillo de acento con el foco ([`paint_glass_input_outline`]). `field` es el campo (o una
/// caja con un icono y el campo); queda transparente con la clase `mui-glass-input`, y su
/// relleno y tamaño de letra los pone cada app. Sin `radius`, el radio concéntrico de las
/// cápsulas de la barra ([`toolbar_pill_radius`]).
pub fn input_shell(field: &impl IsA<gtk4::Widget>, height: i32, radius: Option<f64>) -> gtk4::Overlay {
    crate::style::ensure();
    let field = field.as_ref();
    field.add_css_class("mui-glass-input");
    let shell = gtk4::Overlay::builder().height_request(height).valign(gtk4::Align::Center).vexpand(false).build();
    let bg = gtk4::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    let focus = gtk4::EventControllerFocus::new();
    focus.connect_enter(glib::clone!(#[weak] bg, move |_| bg.queue_draw()));
    focus.connect_leave(glib::clone!(#[weak] bg, move |_| bg.queue_draw()));
    field.add_controller(focus.clone());
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let dark = widget_is_dark(area);
        let radius = radius.map(|r| r.min(h / 2.0)).unwrap_or_else(|| toolbar_pill_radius(h));
        if cr.save().is_ok() {
            squircle_path(cr, w, h, radius);
            cr.set_source_rgba(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.94 });
            let _ = cr.fill();
            let _ = cr.restore();
        }
        paint_glass_input_outline(cr, w, h, radius, dark, focus.contains_focus());
    });
    shell.set_overflow(gtk4::Overflow::Hidden);
    shell.set_child(Some(&bg));
    shell.add_overlay(field);
    shell.set_measure_overlay(field, false);
    shell
}

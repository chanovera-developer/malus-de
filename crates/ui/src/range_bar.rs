//! La barra de volumen y brillo del Centro de Control: riel fino, relleno y un tirador que solo se ve
//! con el ratón encima. Al cogerlo se vuelve una lente de cristal claro con filo oscuro. Medidas y
//! tiempos de una grabación de macOS Tahoe a 60 fotogramas por segundo.
//!
//! Envuelve un `GtkScale`, que sigue mandando (ratón, teclado, accesibilidad) pero no pinta nada: su
//! hoja de estilo lo deja transparente. El color del riel es el `color` de CSS de este widget y el del
//! relleno, el del `GtkScale`.

use crate::lens::{self, Rect};
use crate::shape;
use crate::tokens::Rgba;
use crate::tween::Tween;
use gtk4::cairo::{Context, LinearGradient};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, Scale, StateFlags};
use std::cell::{Cell, RefCell};

/// Lo que crece el tirador (17,6 × 14 pt) al hacerse lente (24,2 × 19,4).
const GROWTH: f64 = 1.38;
/// Lo que tarda en hacerse lente y en volver, en segundos.
const MORPH: f64 = 0.15;
/// Velocidad (px/s) a la que la lente llega a su estiramiento máximo.
const FULL_STRETCH_SPEED: f64 = 900.0;
/// A esta distancia de un extremo, el relleno deja de acabar en el centro del tirador y se adelanta
/// hasta llenar (o vaciar) el riel.
const END_REACH: f64 = 4.0;

mod imp {
    use super::*;

    pub struct RangeBar {
        pub scale: RefCell<Option<Scale>>,
        /// Cuánto se ve el tirador sin cogerlo (el ratón encima).
        pub shown: Cell<f64>,
        pub glass: Cell<Tween>,
        pub stretch: Cell<f64>,
        pub last: Cell<Option<(i64, f64)>>,
        pub ticking: Cell<bool>,
    }

    impl Default for RangeBar {
        fn default() -> Self {
            Self {
                scale: RefCell::default(),
                shown: Cell::new(0.0),
                glass: Cell::new(Tween::new(0.0, MORPH)),
                stretch: Cell::new(0.0),
                last: Cell::new(None),
                ticking: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RangeBar {
        const NAME: &'static str = "MuiRangeBar";
        type Type = super::RangeBar;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for RangeBar {
        fn dispose(&self) {
            if let Some(scale) = self.scale.borrow_mut().take() {
                scale.unparent();
            }
        }
    }

    impl WidgetImpl for RangeBar {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let bar = self.obj();
            let Some(scale) = self.scale.borrow().clone() else { return };
            // Solo por su aro de foco.
            bar.snapshot_child(&scale, snapshot);
            let Some(look) = self.look(&scale) else { return };
            let (track_ink, fill_ink) = (bar.color(), scale.color());
            // Lo que tapa el tirador se pinta aparte: el color del riel puede ser una clave que el
            // compositor convierte en luz, y no admite nada translúcido encima.
            let cut = look.knob_alpha() > 0.003;
            let (hole0, hole1) = (look.lens.x + 0.5, look.lens.x + look.lens.w - 0.5);
            let pieces = |of: Rect, ink: gdk::RGBA| {
                if of.w < 0.5 {
                    return;
                }
                let bounds = graphene::Rect::new(of.x as f32, of.y as f32, of.w as f32, of.h as f32);
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, (of.w.min(of.h) / 2.0) as f32));
                let piece = |x0: f64, x1: f64| {
                    if x1 > x0 {
                        snapshot.append_color(&ink, &graphene::Rect::new(x0 as f32, of.y as f32, (x1 - x0) as f32, of.h as f32));
                    }
                };
                let end = of.x + of.w;
                if cut {
                    piece(of.x, end.min(hole0));
                    piece(of.x.max(hole1), end);
                } else {
                    piece(of.x, end);
                }
                snapshot.pop();
            };
            pieces(look.track, track_ink);
            pieces(look.fill(), fill_ink);
            if cut {
                let o = f64::from(lens::OVERFLOW);
                let r = look.lens.inset(-o);
                let cr = snapshot.append_cairo(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
                let device = f64::from(bar.scale_factor()).max(1.0) * 2.0;
                look.paint_knob(&cr, solid(track_ink), solid(fill_ink), device);
            }
        }
    }

    impl RangeBar {
        fn look(&self, scale: &Scale) -> Option<Look> {
            let bar = self.obj();
            let bounds = |name: &str| {
                let node = lens::find_node(scale.upcast_ref(), name)?;
                let b = node.compute_bounds(&*bar)?;
                Some(Rect::new(f64::from(b.x()), f64::from(b.y()), f64::from(b.width()), f64::from(b.height())))
            };
            let (track, knob) = (bounds("trough")?, bounds("slider")?);
            if track.w < 4.0 || knob.w < 4.0 {
                return None;
            }
            let (glass, s) = (self.glass.get().value(), self.stretch.get());
            let k = 1.0 + (GROWTH - 1.0) * glass;
            let lens = knob.grown(k * (1.0 + 0.13 * s), k * (1.0 - 0.10 * s));
            Some(Look { track, knob, lens, glass, shown: self.shown.get() })
        }

        /// El tirador se ha cogido o soltado.
        pub fn hold(&self, held: bool) {
            // Con «Reducir transparencia» no hay cristal: el tirador sigue blanco y opaco.
            let to = if held && !malus_de_common::config::load_reduce_transparency() { 1.0 } else { 0.0 };
            let mut glass = self.glass.get();
            glass.aim(to);
            let bar = self.obj();
            if !lens::animations_enabled(&*bar) || !bar.is_mapped() {
                glass.settle();
            }
            self.glass.set(glass);
            bar.queue_draw();
            if self.ticking.replace(true) {
                return;
            }
            self.last.set(None);
            bar.add_tick_callback(|bar, clock| {
                let imp = bar.imp();
                if imp.step(clock.frame_time()) {
                    bar.queue_draw();
                }
                if imp.glass.get().target() > 0.0 || !imp.glass.get().is_settled() || imp.stretch.get() > 0.0 {
                    return glib::ControlFlow::Continue;
                }
                imp.ticking.set(false);
                glib::ControlFlow::Break
            });
        }

        /// Avanza hasta `now` (µs). Devuelve si algo ha cambiado.
        fn step(&self, now: i64) -> bool {
            let x = self
                .scale
                .borrow()
                .as_ref()
                .and_then(|s| lens::find_node(s.upcast_ref(), "slider"))
                .and_then(|n| n.compute_bounds(&*self.obj()))
                .map_or(0.0, |b| f64::from(b.x()));
            let Some((then, last_x)) = self.last.replace(Some((now, x))) else { return true };
            let dt = ((now - then) as f64 / 1e6).clamp(0.0, 0.05);
            let before = (self.glass.get(), self.stretch.get());
            let mut glass = self.glass.get();
            glass.step(dt);
            self.glass.set(glass);
            if dt > 0.0 {
                let held = glass.target() > 0.0 && lens::animations_enabled(&*self.obj());
                let speed = if held { ((x - last_x).abs() / dt / FULL_STRETCH_SPEED).min(1.0) } else { 0.0 };
                let s = before.1 + (speed - before.1) * (1.0 - (-dt * 14.0).exp());
                self.stretch.set(if s < 0.01 && speed == 0.0 { 0.0 } else { s });
            }
            before != (self.glass.get(), self.stretch.get())
        }
    }
}

glib::wrapper! {
    pub struct RangeBar(ObjectSubclass<imp::RangeBar>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl RangeBar {
    /// Envuelve `scale` (que no debe tener padre).
    pub fn new(scale: &Scale) -> Self {
        let bar: Self = glib::Object::new();
        bar.set_hexpand(true);
        bar.set_valign(gtk4::Align::Center);
        scale.set_parent(&bar);
        bar.imp().scale.replace(Some(scale.clone()));
        let weak = bar.downgrade();
        scale.connect_value_changed(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.queue_draw();
            }
        });
        let (weak, held) = (bar.downgrade(), Cell::new(false));
        scale.connect_state_flags_changed(move |scale, _| {
            let now = scale.is_sensitive() && scale.state_flags().contains(StateFlags::ACTIVE);
            if let Some(bar) = weak.upgrade().filter(|_| held.replace(now) != now) {
                bar.imp().hold(now);
            }
        });
        bar
    }

    /// Cuánto se ve el tirador mientras no se coge (`0`–`1`).
    pub fn show_knob(&self, shown: f64) {
        if self.imp().shown.replace(shown) != shown {
            self.queue_draw();
        }
    }
}

/// Un fotograma de la barra, en píxeles lógicos.
#[derive(Debug, Clone, Copy)]
struct Look {
    track: Rect,
    /// El tirador en reposo.
    knob: Rect,
    /// Lo que ocupa ahora mismo, crecido o estirado.
    lens: Rect,
    /// `0` = blanco, `1` = lente.
    glass: f64,
    shown: f64,
}

impl Look {
    fn knob_alpha(&self) -> f64 {
        self.shown.max(self.glass)
    }

    /// El relleno: acaba en el centro del tirador, menos junto a los extremos, donde llena el riel
    /// entero o lo deja vacío.
    fn fill(&self) -> Rect {
        let (t, k) = (self.track, self.knob);
        let half = k.w / 2.0;
        let near = |gap: f64| (1.0 - gap.max(0.0) / END_REACH).max(0.0) * half;
        let end = k.x + half - near(k.x - t.x) + near(t.x + t.w - k.x - k.w);
        Rect::new(t.x, t.y, (end - t.x).clamp(0.0, t.w), t.h)
    }

    /// El tirador (o la lente) con el trozo de barra que tapa.
    fn paint_knob(&self, cr: &Context, track_ink: Rgba, fill_ink: Rgba, device: f64) {
        let (r, p, alpha) = (self.lens, self.glass, self.knob_alpha());
        let fill = self.fill();
        // Visto por la lente, el relleno se apaga hacia abajo y hacia la derecha.
        let shaded = LinearGradient::new(r.x + r.w * 0.12, fill.y, r.x + r.w * 0.12 + fill.h * 3.0, fill.y + fill.h * 1.6);
        for (stop, k) in [(0.0, 1.0), (1.0, 0.86)] {
            shaded.add_color_stop_rgba(stop, fill_ink.r * k, fill_ink.g * k, fill_ink.b * k, fill_ink.a);
        }
        // La sombra va por debajo de la barra: ni ensucia el relleno ni cae sobre un color clave.
        let around = r.inset(-f64::from(lens::OVERFLOW));
        let _ = cr.save();
        cr.rectangle(around.x, around.y, around.w, around.h);
        self.track.capsule(cr);
        cr.set_fill_rule(gtk4::cairo::FillRule::EvenOdd);
        cr.clip();
        cr.set_fill_rule(gtk4::cairo::FillRule::Winding);
        lens::paint_shadow(cr, r, p * 0.5);
        let _ = cr.restore();

        // Lo de debajo, tal cual, que cede el sitio a su refracción.
        if p < 1.0 {
            let _ = cr.save();
            r.capsule(cr);
            cr.clip();
            self.track.capsule(cr);
            shape::fill(cr, faded(track_ink, 1.0 - p));
            if fill.w > 0.5 {
                fill.capsule(cr);
                shape::fill(cr, faded(fill_ink, 1.0 - p));
            }
            let _ = cr.restore();
        }
        lens::refract(cr, r, device, r.h * 0.24, r.h * 0.20, p, |c| {
            self.track.capsule(c);
            shape::fill(c, track_ink);
            if fill.w > 0.5 {
                fill.capsule(c);
                let _ = c.set_source(&shaded);
                let _ = c.fill();
            }
        });

        // El blanco del tirador, que se va hasta quedar en un velo.
        let veil = LinearGradient::new(0.0, r.y, 0.0, r.y + r.h);
        for (stop, a) in [(0.0, 0.11), (0.28, 0.065), (0.55, 0.035), (0.78, 0.04), (1.0, 0.09)] {
            veil.add_color_stop_rgba(stop, 1.0, 1.0, 1.0, (1.0 + (a - 1.0) * p) * alpha);
        }
        r.capsule(cr);
        let _ = cr.set_source(&veil);
        let _ = cr.fill();
        if p <= 0.0 {
            return;
        }

        // Filo: una línea oscura de un punto y, por dentro, otra de luz de medio.
        let light = LinearGradient::new(0.0, r.y, 0.0, r.y + r.h);
        for (stop, a) in [(0.0, 0.17), (0.5, 0.04), (1.0, 0.13)] {
            light.add_color_stop_rgba(stop, 1.0, 1.0, 1.0, a * p);
        }
        cr.set_line_width(0.6);
        r.inset(1.3).capsule(cr);
        let _ = cr.set_source(&light);
        let _ = cr.stroke();
        cr.set_line_width(1.0);
        r.inset(0.5).capsule(cr);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.62 * p);
        let _ = cr.stroke();
        // El relleno que entra por la izquierda apenas deja ver esa línea.
        if fill.x + fill.w > r.x + 1.0 {
            let _ = cr.save();
            cr.rectangle(r.x, r.y, 1.5, r.h);
            cr.clip();
            fill.capsule(cr);
            shape::fill(cr, faded(fill_ink, 0.68 * p));
            let _ = cr.restore();
        }
    }
}

fn faded(c: Rgba, k: f64) -> Rgba {
    c.with_alpha(c.a * k)
}

/// El color tal cual o, si es la clave de los textos vibrantes (`rgb(255, 0, luz)`), el blanco
/// translúcido que más se le parece.
fn solid(c: gdk::RGBA) -> Rgba {
    if c.red() > 0.99 && c.green() < 0.01 && c.alpha() > 0.99 && c.blue() < 0.99 {
        return Rgba::new(1.0, 1.0, 1.0, f64::from(c.blue()) + 0.02);
    }
    Rgba::new(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64) -> Look {
        let knob = Rect::new(x, 3.0, 18.0, 14.0);
        Look { track: Rect::new(0.0, 8.0, 180.0, 4.0), knob, lens: knob, glass: 0.0, shown: 1.0 }
    }

    #[test]
    fn the_fill_reaches_both_ends_and_follows_the_middle_of_the_knob() {
        assert_eq!(at(0.0).fill().w, 0.0);
        assert_eq!(at(162.0).fill().w, 180.0);
        assert_eq!(at(80.0).fill().w, 89.0);
        // Sin saltos ni marchas atrás al acercarse a los extremos.
        let widths: Vec<f64> = (0..=324).map(|i| at(f64::from(i) * 0.5).fill().w).collect();
        assert!(widths.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] < 2.0));
    }

    #[test]
    fn the_key_colour_becomes_plain_white_light() {
        let c = solid(gdk::RGBA::new(1.0, 0.0, 20.0 / 255.0, 1.0));
        assert!(c.r == 1.0 && c.g == 1.0 && c.b == 1.0 && (c.a - 0.098).abs() < 0.002);
        let c = solid(gdk::RGBA::new(0.0, 0.0, 0.0, 0.12));
        assert!(c.r == 0.0 && (c.a - 0.12).abs() < 1e-6);
    }
}

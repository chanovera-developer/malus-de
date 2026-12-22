//! Piezas con las que se dibuja el Centro de Notificaciones: muelles, un contenedor que coloca y
//! pinta a sus hijos a mano y los glifos de los botones (✕, ⌄ y ⋯).

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{cairo, glib, graphene, gsk, DrawingArea, Orientation};
use std::cell::{Cell, RefCell};
use std::f64::consts::FRAC_PI_2;
use std::rc::Rc;

/// Muelle con amortiguamiento crítico que conserva la velocidad al cambiar de destino.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    pub pos: f64,
    vel: f64,
    pub target: f64,
}

impl Spring {
    pub fn at(v: f64) -> Self {
        Self { pos: v, vel: 0.0, target: v }
    }

    pub fn snap(&mut self, v: f64) {
        *self = Self::at(v);
    }

    /// Avanza `dt` segundos (sin `dt`, termina de golpe); `true` mientras no ha llegado.
    pub fn step(&mut self, dt: Option<f64>, omega: f64, eps: f64) -> bool {
        let Some(dt) = dt else {
            self.snap(self.target);
            return false;
        };
        let y = self.pos - self.target;
        let c = self.vel + omega * y;
        let e = (-omega * dt).exp();
        self.pos = self.target + (y + c * dt) * e;
        self.vel = (self.vel - omega * c * dt) * e;
        if (self.pos - self.target).abs() < eps && self.vel.abs() < eps * omega {
            self.snap(self.target);
            return false;
        }
        true
    }
}

/// Rectángulo en píxeles lógicos.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Bordes redondeados a píxeles enteros. El cristal también va en enteros: así no se separan.
    pub fn rounded(self) -> Self {
        let (x, y) = (self.x.round(), self.y.round());
        Self { x, y, w: (self.x + self.w).round() - x, h: (self.y + self.h).round() - y }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn graphene(&self) -> graphene::Rect {
        graphene::Rect::new(self.x as f32, self.y as f32, self.w as f32, self.h as f32)
    }
}

type Layout = Rc<dyn Fn(i32, i32)>;
type Paint = Rc<dyn Fn(&gtk4::Snapshot)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Stage {
        pub(super) natural: Cell<(i32, i32)>,
        pub(super) layout: RefCell<Option<Layout>>,
        pub(super) paint: RefCell<Option<Paint>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Stage {
        const NAME: &'static str = "MalusNotificationStage";
        type Type = super::Stage;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Stage {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Stage {
        fn measure(&self, orientation: Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (w, h) = self.natural.get();
            let natural = if orientation == Orientation::Horizontal { w } else { h };
            (0, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let layout = self.layout.borrow().clone();
            if let Some(f) = layout {
                f(width, height);
            }
            // Los menús emergentes colgados de aquí se recolocan con su padre.
            let mut child = self.obj().first_child();
            while let Some(c) = child {
                if let Some(pop) = c.downcast_ref::<gtk4::Popover>() {
                    pop.present();
                }
                child = c.next_sibling();
            }
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let paint = self.paint.borrow().clone();
            if let Some(f) = paint {
                f(snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// Contenedor sin reglas propias: coloca a sus hijos con el cierre `layout` y los pinta con
    /// `paint`, que decide el orden, las opacidades y los recortes.
    pub struct Stage(ObjectSubclass<imp::Stage>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Stage {
    pub fn new(width: i32, height: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().natural.set((width, height));
        obj
    }

    pub fn set_layout(&self, f: impl Fn(i32, i32) + 'static) {
        *self.imp().layout.borrow_mut() = Some(Rc::new(f));
    }

    pub fn set_paint(&self, f: impl Fn(&gtk4::Snapshot) + 'static) {
        *self.imp().paint.borrow_mut() = Some(Rc::new(f));
    }

    /// Pinta `child` con opacidad `alpha`.
    pub fn draw(&self, snapshot: &gtk4::Snapshot, child: &impl IsA<gtk4::Widget>, alpha: f64) {
        if alpha < 0.004 || !child.is_child_visible() {
            return;
        }
        if alpha < 0.997 {
            snapshot.push_opacity(alpha);
            self.snapshot_child(child, snapshot);
            snapshot.pop();
        } else {
            self.snapshot_child(child, snapshot);
        }
    }
}

/// Coloca `child` en `r` (redondeado a píxeles enteros).
pub fn place(child: &impl IsA<gtk4::Widget>, r: Rect) {
    let r = r.rounded();
    // GTK exige medir antes de repartir, y nunca dar menos del mínimo.
    let w = (r.w as i32).max(child.measure(Orientation::Horizontal, -1).0).max(1);
    let h = (r.h as i32).max(child.measure(Orientation::Vertical, w).0).max(1);
    let at = gsk::Transform::new().translate(&graphene::Point::new(r.x as f32, r.y as f32));
    child.allocate(w, h, -1, Some(at));
}

pub fn natural_width(child: &impl IsA<gtk4::Widget>) -> f64 {
    child.measure(Orientation::Horizontal, -1).1 as f64
}

pub fn height_for(child: &impl IsA<gtk4::Widget>, width: f64) -> f64 {
    child.measure(Orientation::Vertical, width.round() as i32).1 as f64
}

/// Traza un rectángulo con esquinas de superelipse de exponente `n` (2 = circular).
pub fn superellipse(cr: &cairo::Context, r: Rect, radius: f64, n: f64) {
    let radius = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    cr.new_path();
    const STEPS: usize = 16;
    // Centro de cada esquina y cuadrante hacia el que mira, en el sentido de las agujas.
    let corners = [
        (r.x + r.w - radius, r.y + radius, 1.0, -1.0, false),
        (r.x + r.w - radius, r.y + r.h - radius, 1.0, 1.0, true),
        (r.x + radius, r.y + r.h - radius, -1.0, 1.0, false),
        (r.x + radius, r.y + radius, -1.0, -1.0, true),
    ];
    for (cx, cy, sx, sy, from_side) in corners {
        for i in 0..=STEPS {
            let t = i as f64 / STEPS as f64;
            let a = FRAC_PI_2 * if from_side { 1.0 - t } else { t };
            let (dx, dy) = (a.sin().powf(2.0 / n), a.cos().powf(2.0 / n));
            cr.line_to(cx + sx * radius * dx, cy + sy * radius * dy);
        }
    }
    cr.close_path();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Cross,
    /// Apunta a la derecha; con `turn` = 1, hacia abajo.
    Chevron,
    Dots,
}

/// Icono de trazo fino que toma el color del texto. `turn` lo gira un cuarto de vuelta.
pub fn glyph(kind: Glyph, turn: Rc<Cell<f64>>) -> DrawingArea {
    let area = DrawingArea::builder().can_target(false).build();
    area.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        let color =
            (c.red() as f64, c.green() as f64, c.blue() as f64, c.alpha() as f64);
        cr.set_source_rgba(color.0, color.1, color.2, color.3);
        cr.translate(w as f64 * 0.5, h as f64 * 0.5);
        cr.rotate(turn.get() * FRAC_PI_2);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);
        match kind {
            Glyph::Cross => {
                cr.set_line_width(1.25);
                let k = 3.4;
                cr.move_to(-k, -k);
                cr.line_to(k, k);
                cr.move_to(k, -k);
                cr.line_to(-k, k);
                let _ = cr.stroke();
            }
            Glyph::Chevron => {
                cr.set_line_width(1.5);
                cr.move_to(-1.9, -4.0);
                cr.line_to(2.1, 0.0);
                cr.line_to(-1.9, 4.0);
                let _ = cr.stroke();
            }
            Glyph::Dots => {
                for x in [-3.7, 0.0, 3.7] {
                    cr.arc(x, 0.0, 1.15, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
        }
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_lands_without_overshooting_and_can_be_finished_at_once() {
        let mut s = Spring::at(0.0);
        s.target = 100.0;
        let mut t = 0.0;
        while s.step(Some(1.0 / 60.0), 20.0, 0.05) {
            assert!(s.pos <= 100.0);
            t += 1.0 / 60.0;
            assert!(t < 1.0, "no llega");
        }
        assert_eq!(s.pos, 100.0);
        s.target = 7.0;
        assert!(!s.step(None, 20.0, 0.05));
        assert_eq!(s, Spring::at(7.0));
    }

    #[test]
    fn rounding_keeps_neighbouring_edges_together() {
        let a = Rect::new(0.0, 10.4, 10.0, 20.3).rounded();
        let b = Rect::new(0.0, 30.7, 10.0, 5.0).rounded();
        assert_eq!(a.y + a.h, b.y);
        assert!(a.contains(9.9, 10.0) && !a.contains(10.0, 10.0));
    }
}

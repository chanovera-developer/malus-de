//! La lente de cristal en que se convierten la perilla del rango mientras se arrastra y la del
//! interruptor mientras se mantiene pulsado (medidas del panel Aspecto de macOS Tahoe): crece, deja
//! ver lo que tiene debajo refractado en el filo y proyecta una sombra corta.
//!
//! Se dibuja en una capa hija de la propia perilla, que sobresale de ella sin ocupar sitio. Con
//! «Reducir transparencia» no hay cristal: la perilla sigue siendo blanca y opaca.

use crate::shape;
use crate::tokens::Rgba;
use gtk4::cairo::{Context, FillRule, Filter, Format, ImageSurface, LinearGradient};
use gtk4::prelude::*;
use std::cell::Cell;

/// Lo que tarda la perilla en hacerse cristal, y en volver, en segundos.
const MORPH: f64 = 0.12;
const UNMORPH: f64 = 0.20;
/// Lo que puede sobresalir la lente (con su sombra) de su perilla, en píxeles.
pub(crate) const OVERFLOW: i32 = 16;
/// Clase de la perilla mientras la dibuja la lente: deja sin fondo la de CSS (style.css).
pub(crate) const HIDDEN_KNOB: &str = "mui-lens";
/// Velocidad (px/s) a la que la lente llega a su estiramiento máximo.
const FULL_STRETCH_SPEED: f64 = 900.0;

/// Rectángulo en píxeles lógicos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    fn center(self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Rectángulo del mismo centro, `kx` veces más ancho y `ky` más alto.
    pub(crate) fn grown(self, kx: f64, ky: f64) -> Self {
        let (cx, cy) = self.center();
        let (w, h) = (self.w * kx, self.h * ky);
        Self::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// Rectángulo metido `by` píxeles por cada lado (negativo: ampliado).
    pub fn inset(self, by: f64) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2.0 * by, self.h - 2.0 * by)
    }

    /// Cápsula de extremos redondos (la squircle, a radio completo, los deja cuadrados).
    pub fn capsule(self, cr: &Context) {
        use std::f64::consts::{FRAC_PI_2, PI};
        let r = (self.w.min(self.h) / 2.0).max(0.0);
        let cy = self.y + self.h / 2.0;
        cr.new_sub_path();
        cr.arc(self.x + r, cy, r, FRAC_PI_2, PI + FRAC_PI_2);
        cr.arc(self.x + self.w - r, cy, r, -FRAC_PI_2, FRAC_PI_2);
        cr.close_path();
    }
}

/// Paso de la perilla a cristal (0: blanca; 1: lente) y su estiramiento al moverse deprisa.
#[derive(Default)]
pub(crate) struct Motion {
    held: Cell<bool>,
    progress: Cell<f64>,
    stretch: Cell<f64>,
    last: Cell<Option<(i64, f64)>>,
}

impl Motion {
    /// La perilla está (o deja de estar) cogida.
    pub(crate) fn hold(&self, held: bool) {
        self.held.set(held && !malus_de_common::config::load_reduce_transparency());
    }

    pub(crate) fn is_held(&self) -> bool {
        self.held.get()
    }

    /// Avanza hasta `now` (µs del reloj de fotogramas) con la perilla en `x`. Devuelve si aún se
    /// mueve. Sin `animated`, salta al final.
    pub(crate) fn advance(&self, now: i64, x: f64, animated: bool) -> bool {
        let target = if self.held.get() { 1.0 } else { 0.0 };
        let Some((then, last_x)) = self.last.replace(Some((now, x))) else { return true };
        let dt = ((now - then) as f64 / 1e6).clamp(0.0, 0.05);
        if !animated {
            self.progress.set(target);
            self.stretch.set(0.0);
        } else if dt > 0.0 {
            let p = self.progress.get();
            self.progress.set(if p < target { (p + dt / MORPH).min(1.0) } else { (p - dt / UNMORPH).max(target) });
            let speed = if self.held.get() { ((x - last_x).abs() / dt / FULL_STRETCH_SPEED).min(1.0) } else { 0.0 };
            let s = self.stretch.get();
            self.stretch.set(s + (speed - s) * (1.0 - (-dt * 14.0).exp()));
        }
        let moving = self.progress.get() != target || self.stretch.get() > 0.01;
        if !moving {
            self.stretch.set(0.0);
        }
        moving
    }

    /// Vuelve a contar el tiempo desde el próximo fotograma.
    pub(crate) fn restart(&self) {
        self.last.set(None);
    }

    /// Cuánto cristal hay, suavizado.
    pub(crate) fn glass(&self) -> f64 {
        let p = self.progress.get();
        p * p * (3.0 - 2.0 * p)
    }

    pub(crate) fn is_glass(&self) -> bool {
        self.progress.get() > 0.0
    }

    /// Lo que ocupa la lente de una perilla `knob` que llega a crecer `(kx, ky)` veces.
    pub(crate) fn lens_rect(&self, knob: Rect, kx: f64, ky: f64) -> Rect {
        let (p, s) = (self.glass(), self.stretch.get());
        knob.grown((1.0 + (kx - 1.0) * p) * (1.0 + 0.13 * s), (1.0 + (ky - 1.0) * p) * (1.0 - 0.10 * s))
    }
}

/// Sombra de la lente: solo por fuera, para no ensuciar lo que se ve a través.
pub(crate) fn paint_shadow(cr: &Context, r: Rect, p: f64) {
    const LAYERS: usize = 6;
    let _ = cr.save();
    cr.set_fill_rule(FillRule::EvenOdd);
    let far = r.inset(-(OVERFLOW as f64));
    cr.rectangle(far.x, far.y, far.w, far.h);
    r.capsule(cr);
    cr.clip();
    cr.set_fill_rule(FillRule::Winding);
    for i in 0..LAYERS {
        let k = i as f64 * 1.1 - 1.0;
        let s = r.inset(-k);
        Rect::new(s.x, s.y + 1.0 + 2.5 * p, s.w, s.h).capsule(cr);
        shape::fill(cr, Rgba::new(0.0, 0.0, 0.0, 0.028));
    }
    let _ = cr.restore();
}

/// Relleno blanco de la perilla, que se aclara con `p`: `edge` y `middle` son sus opacidades
/// arriba y abajo y en el centro cuando ya es cristal.
pub(crate) fn paint_veil(cr: &Context, r: Rect, p: f64, edge: f64, middle: f64) {
    let at = |a: f64| 1.0 + (a - 1.0) * p;
    let g = LinearGradient::new(0.0, r.y, 0.0, r.y + r.h);
    for (stop, a) in [(0.0, edge), (0.32, middle), (0.68, middle), (1.0, edge)] {
        g.add_color_stop_rgba(stop, 1.0, 1.0, 1.0, at(a));
    }
    r.capsule(cr);
    let _ = cr.set_source(&g);
    let _ = cr.fill();
}

/// Filo de la lente: línea fina más marcada a los lados, y brillo por dentro arriba y abajo.
pub(crate) fn paint_rim(cr: &Context, r: Rect, p: f64, dark: bool) {
    let line = |stops: [f64; 3], ink: f64| {
        let g = LinearGradient::new(0.0, r.y, 0.0, r.y + r.h);
        for (stop, a) in [0.0, 0.5, 1.0].into_iter().zip(stops) {
            g.add_color_stop_rgba(stop, ink, ink, ink, a * p);
        }
        g
    };
    let (outer, inner) = if dark {
        (line([0.62, 0.34, 0.42], 1.0), line([0.30, 0.0, 0.16], 1.0))
    } else {
        (line([0.30, 0.52, 0.40], 0.05), line([0.95, 0.0, 0.80], 1.0))
    };
    cr.set_line_width(1.0);
    r.inset(1.4).capsule(cr);
    let _ = cr.set_source(&inner);
    let _ = cr.stroke();
    r.inset(0.5).capsule(cr);
    let _ = cr.set_source(&outer);
    let _ = cr.stroke();
}

/// Dibuja en la cápsula `r` lo que pinta `scene` (en las mismas coordenadas), curvado en el filo como
/// lo vería una lente: en los `rim` píxeles del borde se ve lo que hay hasta `bend` más adentro.
/// `scale` son los píxeles por píxel lógico con los que se calcula.
pub fn refract(cr: &Context, r: Rect, scale: f64, rim: f64, bend: f64, alpha: f64, scene: impl FnOnce(&Context)) {
    let (w, h) = ((r.w * scale).ceil() as i32, (r.h * scale).ceil() as i32);
    if w < 2 || h < 2 || alpha <= 0.0 {
        return;
    }
    let (Ok(mut src), Ok(mut out)) = (ImageSurface::create(Format::ARgb32, w, h), ImageSurface::create(Format::ARgb32, w, h)) else {
        return;
    };
    {
        let Ok(c) = Context::new(&src) else { return };
        c.scale(scale, scale);
        c.translate(-r.x, -r.y);
        scene(&c);
    }
    src.flush();
    let stride = src.stride() as usize;
    {
        let (Ok(from), Ok(mut to)) = (src.data(), out.data()) else { return };
        for py in 0..h {
            for px in 0..w {
                let (x, y) = ((px as f64 + 0.5) / scale, (py as f64 + 0.5) / scale);
                let (depth, nx, ny) = capsule_depth(x, y, r.w, r.h);
                let cover = (depth * scale + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let t = (1.0 - depth / rim).clamp(0.0, 1.0);
                let push = bend * t * t;
                let sample = bilinear(&from, stride, w, h, (x - nx * push) * scale - 0.5, (y - ny * push) * scale - 0.5);
                let at = py as usize * stride + px as usize * 4;
                for (byte, value) in to[at..at + 4].iter_mut().zip(sample) {
                    *byte = (value * cover).round() as u8;
                }
            }
        }
    }
    let _ = cr.save();
    cr.translate(r.x, r.y);
    cr.scale(1.0 / scale, 1.0 / scale);
    if cr.set_source_surface(&out, 0.0, 0.0).is_ok() {
        cr.source().set_filter(Filter::Bilinear);
        let _ = cr.paint_with_alpha(alpha);
    }
    let _ = cr.restore();
}

/// Dibuja en la cápsula `r` lo que pinta `scene` (opaca, en las mismas coordenadas), visto `zoom` veces
/// más pequeño desde el centro: el cristal del interruptor. Lleva un brillo arriba y abajo, franjas
/// cian y amarillas en las curvas y un filo fino, que aparecen con `p`.
pub(crate) fn minify(cr: &Context, r: Rect, scale: f64, zoom: f64, p: f64, dark: bool, scene: impl FnOnce(&Context)) {
    let (w, h) = ((r.w * scale).ceil() as i32, (r.h * scale).ceil() as i32);
    // Lo que abarca la lente, con un margen para el muestreo.
    let seen = r.grown(1.0 / zoom, 1.0 / zoom).inset(-1.0);
    let (sw, sh) = ((seen.w * scale).ceil() as i32, (seen.h * scale).ceil() as i32);
    if w < 2 || h < 2 {
        return;
    }
    let (Ok(mut src), Ok(mut out)) = (ImageSurface::create(Format::ARgb32, sw, sh), ImageSurface::create(Format::ARgb32, w, h)) else {
        return;
    };
    {
        let Ok(c) = Context::new(&src) else { return };
        c.scale(scale, scale);
        c.translate(-seen.x, -seen.y);
        scene(&c);
    }
    src.flush();
    let (from_stride, to_stride) = (src.stride() as usize, out.stride() as usize);
    let (glare, ink) = if dark { (0.16, 255.0) } else { (0.90, 0.0) };
    {
        let (Ok(from), Ok(mut to)) = (src.data(), out.data()) else { return };
        for py in 0..h {
            for px in 0..w {
                let (x, y) = ((px as f64 + 0.5) / scale, (py as f64 + 0.5) / scale);
                let (depth, nx, ny) = capsule_depth(x, y, r.w, r.h);
                let cover = (depth * scale + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let sx = seen.w / 2.0 + (x - r.w / 2.0) / zoom;
                let sy = seen.h / 2.0 + (y - r.h / 2.0) / zoom;
                let mut pixel = bilinear(&from, from_stride, sw, sh, sx * scale - 0.5, sy * scale - 0.5);
                // El cristal quita algo de luz, más hacia abajo.
                let shade = 1.0 - (0.01 + 0.05 * y / r.h) * p;
                // La luz se separa en las curvas: cian arriba a la derecha y abajo a la izquierda,
                // amarillo en las otras dos.
                let band = (1.0 - (depth - 1.7).abs() / 1.4).clamp(0.0, 1.0);
                let fringe = band * (2.0 * (nx * ny).abs()).sqrt().min(1.0) * p;
                let tint = if nx * ny < 0.0 { [1.0, 0.95, 0.56] } else { [0.78, 0.96, 1.0] };
                let shine = |near: f64, most: f64| most * (1.0 - near / (0.20 * r.h)).clamp(0.0, 1.0);
                let light = glare * p * shine(y, 1.0).max(shine(r.h - y, 0.6));
                let edge = (1.2 - depth).clamp(0.0, 1.0) * (0.25 + 0.20 * nx.abs()) * p;
                for (value, t) in pixel.iter_mut().zip(tint) {
                    *value *= shade * (1.0 + (t - 1.0) * fringe);
                    *value += (255.0 - *value) * light;
                    *value += (ink - *value) * edge;
                }
                let at = py as usize * to_stride + px as usize * 4;
                for (byte, value) in to[at..at + 4].iter_mut().zip(pixel) {
                    *byte = (value * cover).round() as u8;
                }
            }
        }
    }
    let _ = cr.save();
    cr.translate(r.x, r.y);
    cr.scale(1.0 / scale, 1.0 / scale);
    if cr.set_source_surface(&out, 0.0, 0.0).is_ok() {
        cr.source().set_filter(Filter::Good);
        let _ = cr.paint();
    }
    let _ = cr.restore();
}

/// Distancia de `(x, y)` al borde de una cápsula de `w` × `h` (positiva dentro) y la dirección hacia
/// fuera.
fn capsule_depth(x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64) {
    let r = w.min(h) / 2.0;
    // El punto más cercano del eje de la cápsula.
    let (ax, ay) = (x.clamp(r, (w - r).max(r)), y.clamp(r, (h - r).max(r)));
    let (dx, dy) = (x - ax, y - ay);
    let d = dx.hypot(dy);
    let (nx, ny) = if d > 1e-6 { (dx / d, dy / d) } else { (0.0, 0.0) };
    (r - d, nx, ny)
}

fn bilinear(data: &[u8], stride: usize, w: i32, h: i32, x: f64, y: f64) -> [f64; 4] {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let mut out = [0.0; 4];
    for (dx, dy, k) in [(0, 0, (1.0 - tx) * (1.0 - ty)), (1, 0, tx * (1.0 - ty)), (0, 1, (1.0 - tx) * ty), (1, 1, tx * ty)] {
        let px = (fx as i32 + dx).clamp(0, w - 1) as usize;
        let py = (fy as i32 + dy).clamp(0, h - 1) as usize;
        let at = py * stride + px * 4;
        for (value, byte) in out.iter_mut().zip(&data[at..at + 4]) {
            *value += k * f64::from(*byte);
        }
    }
    out
}

/// Coloca `glass` alrededor de su perilla o de su carril, de `w` × `h`, si se está viendo.
pub(crate) fn place(glass: &impl IsA<gtk4::Widget>, w: i32, h: i32) {
    let glass = glass.as_ref();
    if glass.is_visible() {
        glass.measure(gtk4::Orientation::Horizontal, -1);
        glass.size_allocate(&gtk4::Allocation::new(-OVERFLOW, -OVERFLOW, w + 2 * OVERFLOW, h + 2 * OVERFLOW), -1);
    }
}

mod layout_imp {
    use gtk4::glib;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;

    pub(super) type Measure = Box<dyn Fn(gtk4::Orientation) -> (i32, i32)>;
    pub(super) type Place = Box<dyn Fn(i32, i32)>;

    #[derive(Default)]
    pub struct LensLayout {
        pub(super) measure: RefCell<Option<Measure>>,
        pub(super) place: RefCell<Option<Place>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LensLayout {
        const NAME: &'static str = "MuiLensLayout";
        type Type = super::LensLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for LensLayout {}

    impl LayoutManagerImpl for LensLayout {
        fn measure(&self, _: &gtk4::Widget, orientation: gtk4::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let (min, natural) = self.measure.borrow().as_ref().map_or((0, 0), |f| f(orientation));
            (min, natural, -1, -1)
        }

        fn allocate(&self, _: &gtk4::Widget, width: i32, height: i32, _: i32) {
            if let Some(place) = self.place.borrow().as_ref() {
                place(width, height);
            }
        }
    }
}

gtk4::glib::wrapper! {
    /// Reparto a medida: lo que mide el widget y dónde van sus hijos lo dicen dos funciones.
    pub struct LensLayout(ObjectSubclass<layout_imp::LensLayout>) @extends gtk4::LayoutManager;
}

impl LensLayout {
    pub(crate) fn new(measure: impl Fn(gtk4::Orientation) -> (i32, i32) + 'static, place: impl Fn(i32, i32) + 'static) -> Self {
        use gtk4::subclass::prelude::ObjectSubclassIsExt;
        let layout: Self = gtk4::glib::Object::new();
        layout.imp().measure.replace(Some(Box::new(measure)));
        layout.imp().place.replace(Some(Box::new(place)));
        layout
    }
}

/// El descendiente de `root` cuyo nodo CSS es `name`.
pub(crate) fn find_node(root: &gtk4::Widget, name: &str) -> Option<gtk4::Widget> {
    let mut child = root.first_child();
    while let Some(c) = child {
        if c.css_name() == name {
            return Some(c);
        }
        if let Some(found) = find_node(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

/// Si el usuario tiene activadas las animaciones de GTK.
pub(crate) fn animations_enabled(widget: &impl IsA<gtk4::Widget>) -> bool {
    widget.as_ref().settings().is_gtk_enable_animations()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_is_measured_from_the_nearest_edge() {
        let (d, nx, ny) = capsule_depth(13.0, 1.0, 26.0, 20.0);
        assert!((d - 1.0).abs() < 1e-9 && nx == 0.0 && ny == -1.0);
        let (d, nx, _) = capsule_depth(2.0, 10.0, 26.0, 20.0);
        assert!((d - 2.0).abs() < 1e-9 && nx == -1.0);
        assert!(capsule_depth(0.5, 0.5, 26.0, 20.0).0 < 0.0, "la esquina queda fuera");
    }

    /// Una franja que cruza la lente se ve igual en el centro y se ensancha pegada al filo.
    #[test]
    fn refraction_bends_only_the_rim() {
        let lens = Rect::new(0.0, 0.0, 26.0, 20.0);
        let mut target = ImageSurface::create(Format::ARgb32, 26, 20).unwrap();
        {
            let cr = Context::new(&target).unwrap();
            refract(&cr, lens, 4.0, 6.0, 5.0, 1.0, |c| {
                c.set_source_rgb(0.0, 0.0, 1.0);
                c.rectangle(-10.0, 7.0, 60.0, 6.0);
                let _ = c.fill();
            });
        }
        let stride = target.stride() as usize;
        let data = target.data().unwrap();
        let blue = |x: usize, y: usize| data[y * stride + x * 4];
        assert!(blue(13, 10) > 200, "la franja, en el centro");
        assert!(blue(13, 4) < 40, "encima de la franja no hay nada");
        assert!(blue(2, 5) > 60, "junto al filo la franja sube");
        assert_eq!(blue(0, 0), 0, "fuera de la lente no se pinta");
    }

    /// El carril se ve entero y más pequeño dentro de la lente, con el fondo alrededor.
    #[test]
    fn the_switch_glass_shows_a_smaller_track() {
        let lens = Rect::new(0.0, 0.0, 36.0, 24.0);
        let mut target = ImageSurface::create(Format::ARgb32, 36, 24).unwrap();
        {
            let cr = Context::new(&target).unwrap();
            minify(&cr, lens, 4.0, 0.74, 1.0, false, |c| {
                c.set_source_rgb(1.0, 1.0, 1.0);
                let _ = c.paint();
                c.set_source_rgb(0.0, 0.0, 1.0);
                c.rectangle(-20.0, 2.5, 80.0, 19.0);
                let _ = c.fill();
            });
        }
        let stride = target.stride() as usize;
        let data = target.data().unwrap();
        let red = |x: usize, y: usize| data[y * stride + x * 4 + 2];
        assert!(red(18, 12) < 30, "el carril, en el centro");
        assert!(red(18, 6) < 30 && red(18, 17) < 30, "mide 14 px de alto");
        assert!(red(18, 3) > 200 && red(18, 20) > 200, "el fondo, por encima y por debajo");
        assert_eq!(data[3], 0, "fuera de la lente no se pinta");
    }

    #[test]
    fn the_knob_turns_into_glass_and_back() {
        let m = Motion::default();
        m.held.set(true);
        let mut now = 0;
        let mut frames = 0;
        while m.advance(now, 0.0, true) {
            now += 16_667;
            frames += 1;
            assert!(frames < 60);
        }
        assert_eq!(m.glass(), 1.0);
        assert!((7..=10).contains(&frames), "{frames} fotogramas");
        m.held.set(false);
        while m.advance(now, 0.0, true) {
            now += 16_667;
        }
        assert!(!m.is_glass());
    }

    #[test]
    fn moving_fast_stretches_the_lens() {
        let m = Motion::default();
        m.held.set(true);
        let knob = Rect::new(0.0, 0.0, 20.0, 16.0);
        for i in 0..30 {
            m.advance(i * 16_667, i as f64 * 20.0, true);
        }
        let fast = m.lens_rect(knob, 1.3, 1.34);
        for i in 30..120 {
            m.advance(i * 16_667, 600.0, true);
        }
        let still = m.lens_rect(knob, 1.3, 1.34);
        assert!(fast.w > still.w && fast.h < still.h);
        assert!((still.w - 26.0).abs() < 1e-6);
    }

    #[test]
    fn without_animations_it_jumps() {
        let m = Motion::default();
        m.held.set(true);
        m.advance(0, 0.0, false);
        assert!(!m.advance(16_667, 0.0, false));
        assert_eq!(m.glass(), 1.0);
    }
}

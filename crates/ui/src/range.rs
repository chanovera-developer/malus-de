//! Rango (deslizador) estándar sobre `GtkScale`: riel fino, tramo lleno de acento y tirador
//! blanco en cápsula, con marcas, pasos e iconos a los lados opcionales. Su hoja (range.css) va
//! por debajo de las de las apps, que pueden ajustarlo.
//!
//! Mientras se arrastra, el tirador es una lente de cristal ([`crate::lens`]) que refracta el riel.
//!
//! La del Centro de Control es [`crate::range_bar`].

use crate::lens::{self, LensLayout, Motion, Rect};
use crate::paint;
use crate::shape;
use crate::tokens::Rgba;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DrawingArea, Image, Orientation, PositionType, Scale, StateFlags};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// Cuánto crece el tirador al hacerse lente (de 20 × 16 a 26 × 21,5 px en macOS).
const LENS_GROWTH: (f64, f64) = (1.30, 1.34);
/// Lo que dura el salto del icono de un extremo ([`bounce_ends`]); el de la animación en range.css.
const BUMP: Duration = Duration::from_millis(420);

/// Rango horizontal de `min` a `max` con paso `step`, sin el valor dibujado.
pub fn new(min: f64, max: f64, step: f64) -> Scale {
    let scale = Scale::with_range(Orientation::Horizontal, min, max, step);
    scale.set_draw_value(false);
    style(&scale);
    scale
}

/// Da a un `GtkScale` ya hecho el aspecto del rango estándar.
pub fn style(scale: &Scale) {
    crate::style::ensure();
    crate::style::ensure_range();
    if scale.has_css_class("mui-range") {
        return;
    }
    scale.add_css_class("mui-range");
    if scale.orientation() == Orientation::Horizontal {
        attach_lens(scale);
    }
}

/// Pone sobre el tirador la capa que lo dibuja como lente mientras está pulsado.
fn attach_lens(scale: &Scale) {
    let Some(slider) = lens::find_node(scale.upcast_ref(), "slider") else { return };
    let glass = DrawingArea::builder().can_target(false).visible(false).build();
    // La capa sobresale del tirador sin cambiarle el tamaño.
    let layer = glass.downgrade();
    slider.set_layout_manager(Some(LensLayout::new(
        |_| (0, 0),
        move |w, h| {
            if let Some(glass) = layer.upgrade() {
                lens::place(&glass, w, h);
            }
        },
    )));
    glass.set_parent(&slider);
    scale.connect_destroy({
        let glass = glass.clone();
        move |_| glass.unparent()
    });

    let motion = Rc::new(Motion::default());
    let (scale_weak, slider_weak, m) = (scale.downgrade(), slider.downgrade(), motion.clone());
    glass.set_draw_func(move |area, cr, w, h| {
        if let (Some(scale), Some(slider)) = (scale_weak.upgrade(), slider_weak.upgrade()) {
            paint_lens(cr, area, &scale, &slider, &m, w as f64, h as f64);
        }
    });
    // El trozo de riel que se ve por la lente cambia con el valor.
    scale.connect_value_changed({
        let glass = glass.downgrade();
        move |_| {
            if let Some(glass) = glass.upgrade().filter(|g| g.is_visible()) {
                glass.queue_draw();
            }
        }
    });
    let ticking = Rc::new(Cell::new(false));
    let (glass, slider) = (glass.downgrade(), slider.downgrade());
    scale.connect_state_flags_changed(move |scale, _| {
        let held = scale.is_sensitive() && scale.state_flags().contains(StateFlags::ACTIVE);
        if held == motion.is_held() {
            return;
        }
        motion.hold(held);
        if ticking.get() || (!motion.is_held() && !motion.is_glass()) {
            return;
        }
        ticking.set(true);
        motion.restart();
        let (motion, ticking, glass, slider) = (motion.clone(), ticking.clone(), glass.clone(), slider.clone());
        scale.add_tick_callback(move |scale, clock| {
            let (Some(glass), Some(slider)) = (glass.upgrade(), slider.upgrade()) else {
                return glib::ControlFlow::Break;
            };
            let x = slider.compute_point(scale, &gtk4::graphene::Point::zero()).map_or(0.0, |p| p.x() as f64);
            let moving = motion.advance(clock.frame_time(), x, lens::animations_enabled(scale));
            if motion.is_glass() {
                slider.add_css_class(lens::HIDDEN_KNOB);
            } else {
                slider.remove_css_class(lens::HIDDEN_KNOB);
            }
            glass.set_visible(motion.is_glass());
            if moving {
                glass.queue_draw();
            }
            if motion.is_held() || motion.is_glass() || moving {
                return glib::ControlFlow::Continue;
            }
            ticking.set(false);
            glib::ControlFlow::Break
        });
    });
}

/// La lente sobre el tirador, en una capa que lo rodea con [`lens::OVERFLOW`] de margen.
fn paint_lens(cr: &gtk4::cairo::Context, area: &DrawingArea, scale: &Scale, slider: &gtk4::Widget, motion: &Motion, w: f64, h: f64) {
    let o = lens::OVERFLOW as f64;
    let knob = Rect::new(o, o, w - 2.0 * o, h - 2.0 * o);
    if knob.w < 4.0 || knob.h < 4.0 {
        return;
    }
    let p = motion.glass();
    let dark = crate::glass::widget_is_dark(area);
    let r = motion.lens_rect(knob, LENS_GROWTH.0, LENS_GROWTH.1);
    // El riel y su tramo lleno, donde están ahora mismo.
    let node = |name: &str| {
        let node = lens::find_node(scale.upcast_ref(), name).filter(|n| n.is_mapped())?;
        let b = node.compute_bounds(slider)?;
        Some(Rect::new(b.x() as f64 + o, b.y() as f64 + o, b.width() as f64, b.height() as f64))
    };
    let track = node("trough").map(|t| Rect::new(t.x, knob.y + knob.h / 2.0 - thickness(scale) / 2.0, t.w, thickness(scale)));
    let filled = node("highlight");

    lens::paint_shadow(cr, r, p);
    let (edge, middle) = if dark { (0.20, 0.05) } else { (0.88, 0.40) };
    lens::paint_veil(cr, r, p, edge, middle);
    if let Some(track) = track {
        let ink = if dark { Rgba::new(1.0, 1.0, 1.0, 0.24) } else { Rgba::new(0.0, 0.0, 0.0, 0.20) };
        let accent = paint::theme_accent(area).scaled(0.95);
        let device = f64::from(area.scale_factor()).max(1.0) * 2.0;
        lens::refract(cr, r, device, r.h * 0.30, r.h * 0.26, p, |c| {
            track.capsule(c);
            shape::fill(c, ink);
            if let Some(filled) = filled.filter(|f| f.w > 0.5) {
                Rect::new(filled.x, track.y, filled.w, track.h).capsule(c);
                shape::fill(c, accent);
            }
        });
    }
    lens::paint_rim(cr, r, p, dark);
}

/// Grosor del riel: el del tramo lleno, que la hoja de estilo deja del mismo alto.
fn thickness(scale: &Scale) -> f64 {
    lens::find_node(scale.upcast_ref(), "highlight").map_or(3.0, |n| f64::from(n.height()).max(2.0))
}

/// Con el tirador cogido, `start` y `end` (los iconos de los lados) dan un salto al llegar el valor
/// a su extremo, como en macOS.
pub fn bounce_ends(scale: &Scale, start: &impl IsA<gtk4::Widget>, end: &impl IsA<gtk4::Widget>) {
    bounce_ends_with(scale, start, end, "mui-range-bump", BUMP);
}

/// Lo mismo con el salto de la clase CSS `class`, que dura `length`.
pub fn bounce_ends_with(
    scale: &Scale,
    start: &impl IsA<gtk4::Widget>,
    end: &impl IsA<gtk4::Widget>,
    class: &'static str,
    length: Duration,
) {
    let ends = [start.as_ref().downgrade(), end.as_ref().downgrade()];
    let last = Cell::new(scale.value());
    scale.connect_value_changed(move |scale| {
        let (value, before) = (scale.value(), last.replace(scale.value()));
        let adj = scale.adjustment();
        let end = if value <= adj.lower() && before > value {
            &ends[0]
        } else if value >= adj.upper() - adj.page_size() && before < value {
            &ends[1]
        } else {
            return;
        };
        let Some(icon) = end.upgrade().filter(|_| scale.state_flags().contains(StateFlags::ACTIVE)) else { return };
        if icon.has_css_class(class) {
            return;
        }
        icon.add_css_class(class);
        glib::timeout_add_local_once(length, move || icon.remove_css_class(class));
    });
}

/// Marcas debajo del riel en `marks` (valor y, si lo hay, su rótulo: «80 %», «32 px»).
pub fn add_marks(scale: &Scale, marks: &[(f64, Option<&str>)]) {
    for (value, label) in marks {
        scale.add_mark(*value, PositionType::Bottom, *label);
    }
}

/// Convierte el rango en uno por pasos: el ratón, el teclado y `set_value` caen siempre en el
/// valor de `stops` más cercano (las marcas, como en la recarga de la batería: 80, 85 … 100 %).
pub fn snap_to(scale: &Scale, stops: &[f64]) {
    if stops.is_empty() {
        return;
    }
    let stops = stops.to_vec();
    scale.connect_change_value(move |scale, _, value| {
        let stop = nearest(&stops, value);
        if (scale.value() - stop).abs() > f64::EPSILON {
            scale.set_value(stop);
        }
        glib::Propagation::Stop
    });
}

/// El rango con un icono a cada lado (el pequeño a la izquierda y el grande a la derecha, como el
/// tamaño de los iconos del escritorio). Devuelve la caja que los contiene.
pub fn with_icons(scale: &Scale, start_icon: &str, end_icon: &str) -> GtkBox {
    crate::style::ensure_range();
    let row = GtkBox::new(Orientation::Horizontal, 8);
    let icon = |name: &str, px: i32| {
        Image::builder().icon_name(name).pixel_size(px).valign(Align::Center).css_classes(["mui-range-icon"]).build()
    };
    scale.set_hexpand(true);
    let (start, end) = (icon(start_icon, 12), icon(end_icon, 18));
    bounce_ends(scale, &start, &end);
    row.append(&start);
    row.append(scale);
    row.append(&end);
    row
}

/// El valor de `stops` más cercano a `value` (`stops` no vacío).
fn nearest(stops: &[f64], value: f64) -> f64 {
    stops
        .iter()
        .copied()
        .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
        .unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::nearest;

    #[test]
    fn snaps_to_the_closest_stop() {
        let stops = [80.0, 85.0, 90.0, 95.0, 100.0];
        assert_eq!(nearest(&stops, 81.0), 80.0);
        assert_eq!(nearest(&stops, 83.0), 85.0);
        assert_eq!(nearest(&stops, 120.0), 100.0);
        assert_eq!(nearest(&stops, 10.0), 80.0);
    }
}

//! Rango (deslizador) estándar sobre `GtkScale`: riel fino, tramo lleno de acento y tirador
//! blanco en cápsula, con marcas, pasos e iconos a los lados opcionales. Su hoja (range.css) va
//! por debajo de las de las apps, que pueden ajustarlo.
//!
//! La variante del Centro de Control (barra blanca de 4 px sin tirador) llegará en la fase 4
//! del ADR 0022.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Image, Orientation, PositionType, Scale};

/// Rango horizontal de `min` a `max` con paso `step`, sin el valor dibujado.
pub fn new(min: f64, max: f64, step: f64) -> Scale {
    let scale = Scale::with_range(Orientation::Horizontal, min, max, step);
    scale.set_draw_value(false);
    style(&scale);
    scale
}

/// Da a un `GtkScale` ya hecho el aspecto del rango estándar.
pub fn style(scale: &Scale) {
    crate::style::ensure_range();
    scale.add_css_class("mui-range");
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
    row.append(&icon(start_icon, 12));
    row.append(scale);
    row.append(&icon(end_icon, 18));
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

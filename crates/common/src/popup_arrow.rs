//! Perfil del pico de los globos de Malus, que dibuja `malus-de-ui` con Cairo.
//!
//! Coordenadas con el pico hacia arriba: el cuerpo empieza en `y = 0` y la punta queda en
//! `y = -height`. Flancos cóncavos que se funden con el borde y punta redondeada ([`TIP`]).

/// Ancho de la base del pico (el del dock y de Branches).
pub const BASE: f64 = 28.0;
/// Alto del pico, del cuerpo a la punta.
pub const HEIGHT: f64 = 11.0;
/// Redondeo de la punta del pico.
pub const TIP: f64 = 2.4;

/// Un punto `(x, y)`.
pub type Point = (f64, f64);

/// Semibase del pico en un cuerpo de ancho `body_width` y radio `radius`: el pico no se mete
/// en las esquinas. `None` si no cabe (menos de 8 px de base o 2 de alto).
pub fn half_base(base: f64, height: f64, body_width: f64, radius: f64) -> Option<f64> {
    let half = (base / 2.0).min((body_width / 2.0 - radius).max(0.0));
    (half >= 4.0 && height >= 2.0).then_some(half)
}

/// Centro del pico limitado a la parte recta del lado (entre las dos esquinas).
pub fn clamp_center(center: f64, half: f64, body_width: f64, radius: f64) -> f64 {
    center.clamp(radius + half, (body_width - radius - half).max(radius + half))
}

/// Los tres tramos cúbicos del pico, de izquierda a derecha: cada uno con sus dos puntos de
/// control y su punto final. El primero empieza en `(cx - half, 0)`.
pub fn segments(cx: f64, half: f64, height: f64) -> [[Point; 3]; 3] {
    let th = height;
    let tip = TIP.min(half * 0.5);
    [
        [(cx - half * 0.52, 0.0), (cx - half * 0.34, -th + tip * 1.1), (cx - tip, -th + tip * 0.62)],
        [(cx - tip * 0.45, -th), (cx + tip * 0.45, -th), (cx + tip, -th + tip * 0.62)],
        [(cx + half * 0.34, -th + tip * 1.1), (cx + half * 0.52, 0.0), (cx + half, 0.0)],
    ]
}

/// Contorno del pico como polígono, de `(cx - half, 0)` a `(cx + half, 0)` con `samples`
/// puntos por tramo (`3 * samples + 1` en total).
pub fn outline(cx: f64, half: f64, height: f64, samples: usize) -> Vec<Point> {
    let samples = samples.max(1);
    let mut points = Vec::with_capacity(3 * samples + 1);
    let mut start = (cx - half, 0.0);
    points.push(start);
    for [p1, p2, p3] in segments(cx, half, height) {
        for i in 1..=samples {
            let t = i as f64 / samples as f64;
            let m = 1.0 - t;
            let (a, b, c, d) = (m * m * m, 3.0 * m * m * t, 3.0 * m * t * t, t * t * t);
            points.push((
                a * start.0 + b * p1.0 + c * p2.0 + d * p3.0,
                a * start.1 + b * p1.1 + c * p2.1 + d * p3.1,
            ));
        }
        start = p3;
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_runs_from_base_to_base_through_the_tip() {
        let pts = outline(50.0, 14.0, HEIGHT, 6);
        assert_eq!(pts.len(), 19);
        assert_eq!(pts[0], (36.0, 0.0));
        let last = *pts.last().unwrap();
        assert!((last.0 - 64.0).abs() < 1e-9 && last.1.abs() < 1e-9);
        let top = pts.iter().map(|p| p.1).fold(f64::MAX, f64::min);
        assert!(top >= -HEIGHT - 1e-9 && top < -HEIGHT + 0.5);
        // Simétrico respecto del centro.
        for (a, b) in pts.iter().zip(pts.iter().rev()) {
            assert!((a.0 - 50.0 + (b.0 - 50.0)).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        }
    }

    #[test]
    fn arrow_stays_out_of_the_corners() {
        assert_eq!(half_base(BASE, HEIGHT, 200.0, 20.0), Some(14.0));
        assert_eq!(half_base(BASE, HEIGHT, 46.0, 20.0), None);
        assert_eq!(clamp_center(0.0, 14.0, 200.0, 20.0), 34.0);
        assert_eq!(clamp_center(500.0, 14.0, 200.0, 20.0), 166.0);
    }
}

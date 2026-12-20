//! Perfil del pico de los globos de Malus. Lo dibuja el cliente (`malus-de-ui`, con Cairo) y el
//! compositor lo sombrea con la misma silueta, así que las dos partes lo toman de aquí.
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

/// Lado del cuerpo del que sale el pico (y hacia el que apunta).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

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

/// Contorno del pico en el lado `side` de un cuerpo de `body_w` × `body_h`, en coordenadas
/// relativas a su esquina superior izquierda (la punta queda fuera del cuerpo). `center` se mide
/// a lo largo del lado: desde el borde izquierdo arriba y abajo, desde el superior a los lados.
/// Es el mismo perfil que [`outline`], girado.
pub fn outline_on_side(
    side: Side,
    center: f64,
    half: f64,
    height: f64,
    (body_w, body_h): (f64, f64),
    samples: usize,
) -> Vec<Point> {
    // En `outline` la x corre a lo largo del lado y la y es la distancia hacia fuera, negativa.
    outline(center, half, height, samples)
        .into_iter()
        .map(|(along, out)| match side {
            Side::Top => (along, out),
            Side::Bottom => (along, body_h - out),
            Side::Left => (out, along),
            Side::Right => (body_w - out, along),
        })
        .collect()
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
    fn outline_turns_to_each_side_of_the_body() {
        let body = (200.0, 100.0);
        let tip = |side| {
            let pts = outline_on_side(side, 40.0, 14.0, HEIGHT, body, 6);
            pts[pts.len() / 2]
        };
        let (x, y) = tip(Side::Top);
        assert!((x - 40.0).abs() < 1e-9 && y < -HEIGHT + 0.5);
        let (x, y) = tip(Side::Bottom);
        assert!((x - 40.0).abs() < 1e-9 && y > 100.0 + HEIGHT - 0.5);
        let (x, y) = tip(Side::Left);
        assert!(x < -HEIGHT + 0.5 && (y - 40.0).abs() < 1e-9);
        let (x, y) = tip(Side::Right);
        assert!(x > 200.0 + HEIGHT - 0.5 && (y - 40.0).abs() < 1e-9);
        // La base se apoya en el lado.
        let base = outline_on_side(Side::Right, 40.0, 14.0, HEIGHT, body, 6)[0];
        assert_eq!(base, (200.0, 26.0));
    }

    #[test]
    fn arrow_stays_out_of_the_corners() {
        assert_eq!(half_base(BASE, HEIGHT, 200.0, 20.0), Some(14.0));
        assert_eq!(half_base(BASE, HEIGHT, 46.0, 20.0), None);
        assert_eq!(clamp_center(0.0, 14.0, 200.0, 20.0), 34.0);
        assert_eq!(clamp_center(500.0, 14.0, 200.0, 20.0), 166.0);
    }
}

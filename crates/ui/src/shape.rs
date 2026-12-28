//! Formas de Malus (ADR 0022, punto 3), trazadas con Cairo:
//!
//! - [`squircle`] / [`squircle_corners`]: rectángulo con esquinas de superelipse n = 4.2, la
//!   forma de todos los bordes redondeados del sistema (nunca el `border-radius` circular).
//! - [`bubble`]: globo, cuerpo squircle con un pico hacia su botón, en un solo contorno (para
//!   que rellenos, filos y reflejos sigan la curva del pico en vez de cortarse en su base).
//! - Pintado común: [`fill`], [`hairline`], [`focus_ring`], [`soft_shadow`] y
//!   [`soft_bubble_shadow`].
//!
//! Solo trazan y pintan: no saben de widgets. Los componentes los usan en sus `DrawingArea`.

use malus_de_common::popup_arrow;
use crate::tokens::{Rgba, SQUIRCLE_EXPONENT};
use gtk4::cairo::Context;
use std::f64::consts::FRAC_PI_2;

/// Tramos por esquina: suficientes para que no se noten facetas a 2× en radios de 32 px.
const SEGMENTS: usize = 24;

/// Qué esquinas van redondeadas (las demás, en ángulo recto).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corners {
    pub top_left: bool,
    pub top_right: bool,
    pub bottom_right: bool,
    pub bottom_left: bool,
}

impl Corners {
    pub const ALL: Self = Self { top_left: true, top_right: true, bottom_right: true, bottom_left: true };
    pub const TOP: Self = Self { top_left: true, top_right: true, bottom_right: false, bottom_left: false };
    pub const BOTTOM: Self = Self { top_left: false, top_right: false, bottom_right: true, bottom_left: true };
}

/// Radio efectivo: nunca más que medio lado (más deformaría la forma) ni negativo.
pub fn clamp_radius(radius: f64, width: f64, height: f64) -> f64 {
    radius.min(width / 2.0).min(height / 2.0).max(0.0)
}

/// Punto de una esquina squircle de radio `r`, para `t` de 0 a 1 a lo largo del cuarto de
/// curva. Devuelve el desplazamiento desde el centro de la esquina, ambos ≥ 0: `(sen, cos)`
/// elevados a `2/n`.
fn corner_point(r: f64, t: f64) -> (f64, f64) {
    let a = FRAC_PI_2 * t;
    let p = 2.0 / SQUIRCLE_EXPONENT;
    (r * a.sin().powf(p), r * a.cos().powf(p))
}

/// Traza un rectángulo con esquinas de superelipse de exponente `n` (2 = circular): el de las piezas
/// que van sobre un cristal, para que su contorno sea el mismo que recorta el compositor.
pub fn superellipse(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, n: f64) {
    let r = clamp_radius(radius, width, height);
    cr.new_path();
    const STEPS: usize = 16;
    // Centro de cada esquina y cuadrante hacia el que mira, en el sentido de las agujas.
    let corners = [
        (x + width - r, y + r, 1.0, -1.0, false),
        (x + width - r, y + height - r, 1.0, 1.0, true),
        (x + r, y + height - r, -1.0, 1.0, false),
        (x + r, y + r, -1.0, -1.0, true),
    ];
    for (cx, cy, sx, sy, from_side) in corners {
        for i in 0..=STEPS {
            let t = i as f64 / STEPS as f64;
            let a = FRAC_PI_2 * if from_side { 1.0 - t } else { t };
            let (dx, dy) = (a.sin().powf(2.0 / n), a.cos().powf(2.0 / n));
            cr.line_to(cx + sx * r * dx, cy + sy * r * dy);
        }
    }
    cr.close_path();
}

/// Traza un rectángulo squircle con todas las esquinas redondeadas.
pub fn squircle(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    squircle_corners(cr, x, y, width, height, radius, Corners::ALL);
}

/// Traza un rectángulo squircle eligiendo qué esquinas se redondean. Empieza un trazo nuevo
/// y lo cierra.
pub fn squircle_corners(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, corners: Corners) {
    cr.new_path();
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let r = clamp_radius(radius, width, height);
    let pick = |on: bool| if on { r } else { 0.0 };
    let (tl, tr, br, bl) = (pick(corners.top_left), pick(corners.top_right), pick(corners.bottom_right), pick(corners.bottom_left));
    cr.move_to(x + tl, y);
    top_right_corner(cr, x + width, y, tr);
    cr.line_to(x + width, y + height - br);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(br, step as f64 / SEGMENTS as f64);
        cr.line_to(x + width - br + c, y + height - br + s);
    }
    cr.line_to(x + bl, y + height);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(bl, step as f64 / SEGMENTS as f64);
        cr.line_to(x + bl - s, y + height - bl + c);
    }
    cr.line_to(x, y + tl);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(tl, step as f64 / SEGMENTS as f64);
        cr.line_to(x + tl - c, y + tl - s);
    }
    cr.close_path();
}

/// Borde superior hasta la esquina superior derecha (de radio `r`, cuyo vértice es
/// `(right, top)`) y la curva de esa esquina.
fn top_right_corner(cr: &Context, right: f64, top: f64, r: f64) {
    cr.line_to(right - r, top);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(r, step as f64 / SEGMENTS as f64);
        cr.line_to(right - r + s, top + r - c);
    }
}

/// Lado del globo por el que sale el pico.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// Ancho de la base del pico (el del dock y de Branches).
pub const ARROW_BASE: f64 = popup_arrow::BASE;
/// Alto del pico, del cuerpo a la punta.
pub const ARROW_HEIGHT: f64 = popup_arrow::HEIGHT;
/// Redondeo de la punta del pico.
pub const ARROW_TIP: f64 = popup_arrow::TIP;

/// Medidas del pico de un globo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrow {
    pub side: Side,
    /// Posición del centro del pico a lo largo de su lado, desde el inicio del cuerpo (desde
    /// la izquierda en `Top`/`Bottom`, desde arriba en `Left`/`Right`).
    pub offset: f64,
    /// Ancho de la base.
    pub base: f64,
    /// Altura, desde el cuerpo hasta la punta.
    pub height: f64,
}

impl Arrow {
    /// El pico de los menús de Malus ([`ARROW_BASE`] × [`ARROW_HEIGHT`]), centrado en `offset`.
    pub fn standard(side: Side, offset: f64) -> Self {
        Self { side, offset, base: ARROW_BASE, height: ARROW_HEIGHT }
    }
}

/// Traza un globo: cuerpo squircle en `(x, y, width, height)` y el pico por fuera de él. El
/// pico no se mete en las esquinas: su centro se limita a la parte recta del lado; si no cabe
/// (menos de 8 px de base o 2 de alto), el globo se queda sin pico.
///
/// El pico tiene el perfil de los menús del dock y de Branches: flancos cóncavos que se funden
/// con el borde y punta redondeada ([`ARROW_TIP`]).
pub fn bubble(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, arrow: Arrow) {
    cr.new_path();
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    // Se traza siempre con el pico arriba, en un sistema girado para el lado pedido. Cairo
    // guarda el trazo en coordenadas de dispositivo, así que sobrevive al `restore`.
    let (lw, lh) = match arrow.side {
        Side::Top | Side::Bottom => (width, height),
        Side::Left | Side::Right => (height, width),
    };
    let _ = cr.save();
    match arrow.side {
        Side::Top => cr.translate(x, y),
        Side::Bottom => {
            cr.translate(x + width, y + height);
            cr.rotate(std::f64::consts::PI);
        }
        Side::Left => {
            cr.translate(x, y + height);
            cr.rotate(-FRAC_PI_2);
        }
        Side::Right => {
            cr.translate(x + width, y);
            cr.rotate(FRAC_PI_2);
        }
    }
    // En `Bottom` y `Left` el giro invierte el sentido del lado: el desplazamiento se mide
    // desde el otro extremo.
    let offset = match arrow.side {
        Side::Top | Side::Right => arrow.offset,
        Side::Bottom | Side::Left => lw - arrow.offset,
    };
    let r = clamp_radius(radius, lw, lh);
    cr.move_to(r, 0.0);
    // El perfil es el de `malus_de_common::popup_arrow`, que el compositor usa para sombrearlo.
    if let Some(half) = popup_arrow::half_base(arrow.base, arrow.height, lw, r) {
        let cx = popup_arrow::clamp_center(offset, half, lw, r);
        cr.line_to(cx - half, 0.0);
        for [(x1, y1), (x2, y2), (x3, y3)] in popup_arrow::segments(cx, half, arrow.height) {
            cr.curve_to(x1, y1, x2, y2, x3, y3);
        }
    }
    top_right_corner(cr, lw, 0.0, r);
    cr.line_to(lw, lh - r);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(r, step as f64 / SEGMENTS as f64);
        cr.line_to(lw - r + c, lh - r + s);
    }
    cr.line_to(r, lh);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(r, step as f64 / SEGMENTS as f64);
        cr.line_to(r - s, lh - r + c);
    }
    cr.line_to(0.0, r);
    for step in 1..=SEGMENTS {
        let (s, c) = corner_point(r, step as f64 / SEGMENTS as f64);
        cr.line_to(r - c, r - s);
    }
    cr.close_path();
    let _ = cr.restore();
}

/// Rellena el trazo actual con `color` y lo descarta.
pub fn fill(cr: &Context, color: Rgba) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    let _ = cr.fill();
}

/// Rellena el trazo actual con `color` y lo conserva (para perfilarlo o rellenarlo otra vez).
pub fn fill_preserve(cr: &Context, color: Rgba) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    let _ = cr.fill_preserve();
}

/// Perfila el trazo actual con `color` (al grosor de línea vigente) y lo conserva.
pub fn stroke_preserve(cr: &Context, color: Rgba) {
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    let _ = cr.stroke_preserve();
}

/// Filo de 1 px de un squircle, por dentro del rectángulo (para que no se corte en el borde
/// del área de dibujo).
pub fn hairline(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, color: Rgba) {
    squircle(cr, x + 0.5, y + 0.5, width - 1.0, height - 1.0, radius - 0.5);
    cr.set_line_width(1.0);
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    let _ = cr.stroke();
}

/// Grosor del anillo de foco de teclado de los controles pequeños (botones, filas de menú).
pub const FOCUS_RING_WIDTH: f64 = 2.0;
/// Grosor del anillo de foco de superficies grandes (mosaicos) y campos, el de los campos de
/// cristal.
pub const FOCUS_RING_WIDTH_LARGE: f64 = 2.5;

/// Anillo de foco de teclado de grosor `line` (al 85 % de `accent`) por dentro del rectángulo.
#[allow(clippy::too_many_arguments)]
pub fn focus_ring(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, line: f64, accent: Rgba) {
    let h = line / 2.0;
    squircle(cr, x + h, y + h, width - line, height - line, radius - h);
    cr.set_line_width(line);
    cr.set_source_rgba(accent.r, accent.g, accent.b, 0.85 * accent.a);
    let _ = cr.stroke();
}

/// Sombra suave bajo un squircle `(x, y, width, height)`, dibujada en el margen de `spread`
/// píxeles que tiene alrededor: capas concéntricas cada vez más tenues, algo más marcada hacia
/// abajo. Para superficies dibujadas por la app (menús); las ventanas las sombrea el
/// compositor.
pub fn soft_shadow(cr: &Context, x: f64, y: f64, width: f64, height: f64, radius: f64, spread: f64) {
    const LAYERS: usize = 8;
    for i in 0..LAYERS {
        let k = spread * i as f64 / LAYERS as f64;
        squircle(cr, x - k, y - k + 2.0, width + 2.0 * k, height + 2.0 * k, radius + k);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.035 * (1.0 - i as f64 / LAYERS as f64));
        let _ = cr.fill();
    }
}

/// Como [`soft_shadow`], pero bajo un globo: las capas siguen también el pico, que crece con
/// el cuerpo (su punta sale `k` px más y su base se ensancha) en lugar de quedarse sin sombra.
#[allow(clippy::too_many_arguments)]
pub fn soft_bubble_shadow(
    cr: &Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
    arrow: Arrow,
    spread: f64,
) {
    const LAYERS: usize = 8;
    for i in 0..LAYERS {
        let k = spread * i as f64 / LAYERS as f64;
        // El cuerpo empieza `k` px antes, así que el centro del pico se aleja `k` de su inicio.
        let grown = Arrow { offset: arrow.offset + k, base: arrow.base + k * 1.6, ..arrow };
        bubble(cr, x - k, y - k + 2.0, width + 2.0 * k, height + 2.0 * k, radius + k, grown);
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.035 * (1.0 - i as f64 / LAYERS as f64));
        let _ = cr.fill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::cairo::{Format, ImageSurface};

    /// Pinta con `draw` en una imagen de `w × h` y devuelve una función que dice si un píxel
    /// quedó pintado (alfa > 50 %).
    fn render(w: i32, h: i32, draw: impl Fn(&Context)) -> impl Fn(i32, i32) -> bool {
        let mut surface = ImageSurface::create(Format::ARgb32, w, h).unwrap();
        {
            let cr = Context::new(&surface).unwrap();
            draw(&cr);
            cr.set_source_rgba(0.0, 0.0, 0.0, 1.0);
            let _ = cr.fill();
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().unwrap().to_vec();
        move |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= w || y >= h {
                return false;
            }
            // ARGB32 en orden nativo (little endian): el alfa es el cuarto byte.
            data[y as usize * stride + x as usize * 4 + 3] > 128
        }
    }

    #[test]
    fn bubble_shadow_reaches_past_the_arrow_tip() {
        // Alfa del píxel (x, y) tras pintar `draw` en una imagen de 200 × 200.
        let alpha_at = |draw: &dyn Fn(&Context), x: usize, y: usize| {
            let mut surface = ImageSurface::create(Format::ARgb32, 200, 200).unwrap();
            {
                let cr = Context::new(&surface).unwrap();
                draw(&cr);
            }
            surface.flush();
            let stride = surface.stride() as usize;
            let alpha = surface.data().unwrap()[y * stride + x * 4 + 3];
            alpha
        };
        // Cuerpo en (40, 60) de 120 × 80, pico arriba centrado: la punta queda en y = 49.
        let arrow = Arrow::standard(Side::Top, 60.0);
        let with_arrow = |cr: &Context| soft_bubble_shadow(cr, 40.0, 60.0, 120.0, 80.0, 12.0, arrow, 8.0);
        let body_only = |cr: &Context| soft_shadow(cr, 40.0, 60.0, 120.0, 80.0, 12.0, 8.0);
        assert!(alpha_at(&with_arrow, 100, 47) > 0, "sombra junto a la punta");
        assert_eq!(alpha_at(&body_only, 100, 47), 0, "el cuerpo solo no llega tan arriba");
    }

    #[test]
    fn squircle_corners_are_fuller_than_circular_ones() {
        // A 45° de una esquina de radio 40, el arco circular pasa a 40·(1 − 1/√2) ≈ 11.7 px de
        // cada borde; la superelipse n = 4.2 llega más lejos (≈ 6.6 px): el píxel (9, 9) queda
        // dentro del squircle y fuera del círculo.
        let painted = render(100, 100, |cr| squircle(cr, 0.0, 0.0, 100.0, 100.0, 40.0));
        assert!(painted(9, 9));
        assert!(!painted(1, 1), "el vértice queda fuera");
        assert!(painted(50, 1) && painted(1, 50), "los lados son rectos");
    }

    #[test]
    fn radius_is_clamped_to_half_the_side() {
        assert_eq!(clamp_radius(100.0, 40.0, 20.0), 10.0);
        assert_eq!(clamp_radius(-3.0, 40.0, 20.0), 0.0);
        // Una cápsula: sigue dentro de su rectángulo y llena el centro.
        let painted = render(60, 30, |cr| squircle(cr, 10.0, 5.0, 40.0, 20.0, 999.0));
        assert!(painted(30, 15));
        assert!(!painted(9, 15) && !painted(51, 15) && !painted(30, 4) && !painted(30, 26));
    }

    #[test]
    fn square_corners_stay_square() {
        let painted = render(50, 50, |cr| squircle_corners(cr, 0.0, 0.0, 50.0, 50.0, 20.0, Corners::BOTTOM));
        assert!(painted(0, 0) && painted(49, 0), "arriba, en ángulo recto");
        assert!(!painted(0, 49) && !painted(49, 49), "abajo, redondeadas");
    }

    #[test]
    fn bubble_has_its_arrow_outside_the_body() {
        // Cuerpo en y = 20..80; pico arriba centrado en x = 50, de 11 px de alto.
        let painted = render(100, 100, |cr| {
            bubble(cr, 0.0, 20.0, 100.0, 60.0, 16.0, Arrow::standard(Side::Top, 50.0))
        });
        assert!(painted(50, 12), "cerca de la punta");
        assert!(!painted(50, 6), "más allá de la punta");
        assert!(!painted(20, 15), "fuera del pico, por encima del cuerpo");
        assert!(painted(50, 50));
    }

    #[test]
    fn bubble_arrow_follows_the_requested_side() {
        let below = render(100, 100, |cr| bubble(cr, 0.0, 20.0, 100.0, 60.0, 16.0, Arrow::standard(Side::Bottom, 30.0)));
        assert!(below(30, 87) && !below(70, 87), "abajo, a 30 px de la izquierda");
        let left = render(100, 100, |cr| bubble(cr, 20.0, 0.0, 60.0, 100.0, 16.0, Arrow::standard(Side::Left, 40.0)));
        assert!(left(12, 40) && !left(12, 70), "a la izquierda, a 40 px de arriba");
        let right = render(100, 100, |cr| bubble(cr, 20.0, 0.0, 60.0, 100.0, 16.0, Arrow::standard(Side::Right, 40.0)));
        assert!(right(87, 40) && !right(87, 70), "a la derecha, a 40 px de arriba");
    }

    #[test]
    fn bubble_arrow_never_enters_a_corner() {
        // Pedido en x = 0: se corre hasta donde empieza la parte recta (radio + media base).
        let painted = render(100, 100, |cr| bubble(cr, 0.0, 20.0, 100.0, 60.0, 16.0, Arrow::standard(Side::Top, 0.0)));
        assert!(painted(30, 13), "el pico queda en 16 + 14 = 30");
        assert!(!painted(3, 13));
    }
}

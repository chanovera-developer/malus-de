//! Alt+Tab «Ventanas en fila»: las ventanas en vivo a su tamaño real, una al lado de otra y sin
//! taparse, con la elegida en el centro.
//!
//! Solo cambia la colocación: la animación, el oscurecido y el dibujo son los de las tarjetas
//! ([`crate::app_switcher`]).

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::app_switcher::{DeckCardLayout, HEADER_GAP_LOGICAL, HEADER_HEIGHT_LOGICAL, HEADER_ICON_LOGICAL};

/// Separación entre ventanas.
const GAP: i32 = 40;
/// Una ventana más ancha que esta parte de la pantalla taparía a sus vecinas (las maximizadas)...
const WIDE: f64 = 0.85;
/// ...y se reduce hasta ocupar esta otra.
const WIDE_FIT: f64 = 0.70;
/// Aire por encima del encabezado y por debajo de la ventana.
const MARGIN: i32 = 12;
/// Margen del encabezado con el borde de su ventana y con el de la pantalla.
const HEADER_INSET: i32 = 12;
/// Oscurecido de las que no están elegidas.
const SIDE_DIM: f64 = 0.18;

const HEADER_SPACE: i32 = HEADER_HEIGHT_LOGICAL + HEADER_GAP_LOGICAL;

/// Escala de una ventana en la fila: 1 salvo que ocupe casi toda la pantalla.
fn row_scale(window: Size<i32, Logical>, output: Size<i32, Logical>) -> f64 {
    let (w, h) = (window.w.max(1) as f64, window.h.max(1) as f64);
    let out_w = output.w as f64;
    let by_width = if w > out_w * WIDE { out_w * WIDE_FIT / w } else { 1.0 };
    let max_h = (output.h - HEADER_SPACE - MARGIN * 2).max(1) as f64;
    by_width.min(max_h / h).min(1.0)
}

/// Coloca las ventanas en el orden de `items`. `visual_focus` es el índice de la elegida, con
/// decimales mientras la fila se desliza.
pub fn compute_row_layout(
    output_geo: Rectangle<i32, Logical>,
    visual_focus: f64,
    items: &[(u64, Size<i32, Logical>)],
) -> Vec<DeckCardLayout> {
    if items.is_empty() {
        return Vec::new();
    }

    // La fila se mide en enteros y se desplaza entera: las separaciones no tiemblan al deslizarse.
    let mut next_x = 0;
    let cards: Vec<(i32, Size<i32, Logical>, f64)> = items
        .iter()
        .map(|&(_, size)| {
            let k = row_scale(size, output_geo.size);
            let card = Size::from((
                (size.w.max(1) as f64 * k).round().max(1.0) as i32,
                (size.h.max(1) as f64 * k).round().max(1.0) as i32,
            ));
            let x = next_x;
            next_x += card.w + GAP;
            (x, card, k)
        })
        .collect();

    let last = items.len() - 1;
    let focus = visual_focus.clamp(0.0, last as f64);
    let center_of = |i: usize| cards[i].0 as f64 + cards[i].1.w as f64 * 0.5;
    let (from, to) = (center_of(focus.floor() as usize), center_of(focus.ceil() as usize));
    let screen_center = output_geo.loc.x as f64 + output_geo.size.w as f64 * 0.5;
    let shift = (screen_center - (from + (to - from) * focus.fract())).round() as i32;
    // Dónde se detendrá la fila: decide cuánto encabezado cabe, para no rehacerlo en cada fotograma.
    let rest_shift = (screen_center - center_of(focus.round() as usize)).round() as i32;

    let screen_left = output_geo.loc.x + HEADER_INSET;
    let screen_right = output_geo.loc.x + output_geo.size.w - HEADER_INSET;
    let center_y = output_geo.loc.y + (output_geo.size.h + HEADER_SPACE) / 2;

    cards
        .iter()
        .enumerate()
        .map(|(index, &(x, size, k))| {
            let delta = index as f64 - focus;
            let near = delta.abs().min(1.0);
            let rect = Rectangle::new(Point::from((x + shift, center_y - size.h / 2)), size);

            let full_w = (size.w - HEADER_INSET * 2).max(HEADER_ICON_LOGICAL);
            let rest_x = x + rest_shift;
            let shown = (rest_x + size.w - HEADER_INSET).min(screen_right)
                - (rest_x + HEADER_INSET).max(screen_left);
            // La que se queda fuera solo se ve de paso: conserva el encabezado entero.
            let header_max_w = if shown > 0 {
                shown.clamp(HEADER_ICON_LOGICAL + 4, full_w.max(HEADER_ICON_LOGICAL + 4))
            } else {
                full_w
            };
            // El encabezado acompaña a su ventana sin salirse por la izquierda de la pantalla.
            let header_x = (rect.loc.x + HEADER_INSET)
                .max(screen_left)
                .min(rect.loc.x + size.w - HEADER_INSET - header_max_w)
                .max(rect.loc.x);

            DeckCardLayout {
                index,
                window_id: items[index].0,
                rect,
                depth_scale: k,
                delta,
                depth_dim: (SIDE_DIM * near) as f32,
                // El radio es el de la ventana, no el de las tarjetas.
                corner_radius_logical: 0.0,
                header_pos: Point::from((header_x, rect.loc.y - HEADER_SPACE)),
                header_max_w,
                header_align_right: false,
                show_title: true,
                header_alpha: (1.0 - 0.3 * near) as f32,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La DP-1 de 3840×2160 al 175 %, colocada a la derecha de otra.
    fn screen() -> Rectangle<i32, Logical> {
        Rectangle::new((2510, 0).into(), (2194, 1234).into())
    }

    fn items(sizes: &[(i32, i32)]) -> Vec<(u64, Size<i32, Logical>)> {
        sizes.iter().enumerate().map(|(i, &s)| (i as u64 + 1, s.into())).collect()
    }

    fn center_x(r: Rectangle<i32, Logical>) -> i32 {
        r.loc.x + r.size.w / 2
    }

    #[test]
    fn windows_keep_their_real_size_and_never_overlap() {
        let sizes = [(1403, 815), (1169, 893), (1000, 760), (400, 300), (1097, 1121)];
        for step in 0..=40 {
            let row = compute_row_layout(screen(), step as f64 / 10.0, &items(&sizes));
            for (card, size) in row.iter().zip(sizes) {
                assert_eq!((card.rect.size.w, card.rect.size.h), size);
                assert_eq!(card.depth_scale, 1.0);
            }
            for pair in row.windows(2) {
                assert_eq!(pair[1].rect.loc.x - (pair[0].rect.loc.x + pair[0].rect.size.w), GAP);
            }
        }
    }

    #[test]
    fn only_screen_filling_windows_shrink_and_let_the_neighbours_show() {
        let row = compute_row_layout(screen(), 1.0, &items(&[(1403, 815), (2194, 1121), (1169, 893)]));
        let brave = &row[1];
        assert_eq!(brave.rect.size.w, 1536);
        let aspect = brave.rect.size.w as f64 / brave.rect.size.h as f64;
        assert!((aspect - 2194.0 / 1121.0).abs() < 0.01, "conserva la proporción");
        assert_eq!((row[0].rect.size.w, row[2].rect.size.w), (1403, 1169));

        let s = screen();
        let left_shown = row[0].rect.loc.x + row[0].rect.size.w - s.loc.x;
        let right_shown = s.loc.x + s.size.w - row[2].rect.loc.x;
        assert!(left_shown > 250 && right_shown > 250, "{left_shown} {right_shown}");
    }

    #[test]
    fn the_selected_window_is_centred_and_fits_with_its_header() {
        let sizes = [(1403, 815), (2194, 1234), (900, 1400), (1865, 1160)];
        let s = screen();
        for i in 0..sizes.len() {
            let card = &compute_row_layout(s, i as f64, &items(&sizes))[i];
            assert!((center_x(card.rect) - (s.loc.x + s.size.w / 2)).abs() <= 1);
            assert!(card.header_pos.y >= s.loc.y + MARGIN - 1);
            assert!(card.rect.loc.y + card.rect.size.h <= s.loc.y + s.size.h - MARGIN + 1);
            assert_eq!(card.depth_dim, 0.0);
            assert_eq!(card.header_alpha, 1.0);
        }
    }

    #[test]
    fn neighbour_headers_stay_on_screen_and_on_their_window() {
        let s = screen();
        for sizes in [[(1403, 815), (2194, 1121), (1169, 893)], [(1000, 760), (1403, 815), (1000, 760)]] {
            let row = compute_row_layout(s, 1.0, &items(&sizes));
            for card in &row {
                let (x0, x1) = (card.header_pos.x, card.header_pos.x + card.header_max_w);
                assert!(x0 >= s.loc.x + HEADER_INSET && x1 <= s.loc.x + s.size.w - HEADER_INSET);
                assert!(x0 >= card.rect.loc.x && x1 <= card.rect.loc.x + card.rect.size.w);
                assert!(card.header_max_w > 200, "cabe el icono y parte del título");
            }
        }
    }

    #[test]
    fn the_row_slides_without_jumps() {
        let list = items(&[(1403, 815), (2194, 1121), (1169, 893), (300, 200)]);
        let mut before = compute_row_layout(screen(), 0.0, &list)[0].rect.loc.x;
        for step in 1..=300 {
            let x = compute_row_layout(screen(), step as f64 / 100.0, &list)[0].rect.loc.x;
            assert!((1..=17).contains(&(before - x)), "paso {step}: {before} → {x}");
            before = x;
        }
        assert!(compute_row_layout(screen(), 0.0, &[]).is_empty());
    }
}

//! Dónde queda cada pantalla: pegadas unas a otras, sin huecos por los que no pase el puntero ni
//! trozos encimados, en fila, en columna o como se hayan ordenado.

/// Lo que tienen que compartir dos pantallas vecinas para que el puntero pase de una a otra.
const MIN_CONTACT: i32 = 60;
/// A qué distancia de otro borde se encaja una pantalla al arrastrarla, en píxeles lógicos.
pub const SNAP: i32 = 48;

/// Una pantalla en el escritorio, en píxeles lógicos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// En qué lado de otra está una pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

impl Side {
    /// Comparten un borde vertical: lo que se ajusta es la altura.
    pub fn is_beside(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
}

impl Rect {
    fn right(&self) -> i32 {
        self.x + self.w
    }

    fn bottom(&self) -> i32 {
        self.y + self.h
    }

    /// Separación en cada eje; negativa si se solapan en él.
    fn gaps(&self, other: &Rect) -> (i32, i32) {
        (
            (other.x - self.right()).max(self.x - other.right()),
            (other.y - self.bottom()).max(self.y - other.bottom()),
        )
    }

    fn overlaps(&self, other: &Rect) -> bool {
        let (dx, dy) = self.gaps(other);
        dx < 0 && dy < 0
    }

    /// En qué lado de `self` está `other`. Si están encimadas, por donde menos lo están.
    pub fn side_of(&self, other: &Rect) -> Side {
        let (dx, dy) = self.gaps(other);
        let before = |a: i32, b: i32, c: i32, d: i32| 2 * c + d < 2 * a + b;
        if dx >= dy {
            if before(self.x, self.w, other.x, other.w) { Side::Left } else { Side::Right }
        } else if before(self.y, self.h, other.y, other.h) {
            Side::Above
        } else {
            Side::Below
        }
    }
}

/// Coloca pantallas de tamaño `sizes` conservando el orden que tenían en `before`, con la `root`
/// como referencia y la esquina superior izquierda del conjunto en el origen.
pub fn arrange(before: &[Rect], sizes: &[(i32, i32)], root: usize) -> Vec<(i32, i32)> {
    let n = before.len().min(sizes.len());
    if n == 0 {
        return Vec::new();
    }
    let root = root.min(n - 1);
    let sized = |i: usize, x: i32, y: i32| Rect { x, y, w: sizes[i].0.max(1), h: sizes[i].1.max(1) };
    let mut placed: Vec<Option<Rect>> = vec![None; n];
    placed[root] = Some(sized(root, 0, 0));
    for _ in 1..n {
        // La que esté más cerca de una ya colocada; a igual distancia, la que más borde comparta.
        let next = (0..n)
            .filter(|&i| placed[i].is_none())
            .flat_map(|i| (0..n).filter(|&p| placed[p].is_some()).map(move |p| (i, p)))
            .min_by_key(|&(i, p)| {
                let (dx, dy) = before[p].gaps(&before[i]);
                (dx.max(dy).max(0), dx.min(dy))
            });
        let Some((child, parent)) = next else { break };
        let Some(anchor) = placed[parent] else { break };
        let (old, was) = (before[parent], before[child]);
        let side = old.side_of(&was);
        let mut spot = sized(child, 0, 0);
        // Si las dos cambian en la misma proporción, lo que se ve alineado lo sigue estando.
        let grown = |i: usize| f64::from(sizes[i].1) / f64::from(before[i].h.max(1));
        let ratio = if (grown(parent) - grown(child)).abs() < 0.005 { grown(parent) } else { 1.0 };
        let kept = |offset: i32| (f64::from(offset) * ratio).round() as i32;
        if side.is_beside() {
            spot.x = if side == Side::Left { anchor.x - spot.w } else { anchor.right() };
            spot.y = anchor.y + in_contact(kept(was.y - old.y), spot.h, anchor.h);
        } else {
            spot.y = if side == Side::Above { anchor.y - spot.h } else { anchor.bottom() };
            spot.x = anchor.x + in_contact(kept(was.x - old.x), spot.w, anchor.w);
        }
        for _ in 0..n {
            let Some(hit) = placed.iter().flatten().find(|r| r.overlaps(&spot)) else { break };
            match side {
                Side::Left => spot.x = hit.x - spot.w,
                Side::Right => spot.x = hit.right(),
                Side::Above => spot.y = hit.y - spot.h,
                Side::Below => spot.y = hit.bottom(),
            }
        }
        placed[child] = Some(spot);
    }
    let rects: Vec<Rect> = placed.into_iter().flatten().collect();
    let left = rects.iter().map(|r| r.x).min().unwrap_or(0);
    let top = rects.iter().map(|r| r.y).min().unwrap_or(0);
    rects.iter().map(|r| (r.x - left, r.y - top)).collect()
}

/// Desplazamiento a lo largo del borde común, sin que las dos dejen de tocarse.
fn in_contact(offset: i32, own: i32, anchor: i32) -> i32 {
    let contact = MIN_CONTACT.min(own).min(anchor);
    offset.clamp(contact - own, anchor - contact)
}

/// Encaja un borde o un centro de la pantalla que se arrastra con los de las demás.
pub fn snap(moving: Rect, others: &[Rect], reach: i32) -> Rect {
    let nearest = |candidates: Vec<i32>| {
        candidates.into_iter().filter(|d| d.abs() <= reach).min_by_key(|d| d.abs()).unwrap_or(0)
    };
    let along = |a: i32, aw: i32, b: i32, bw: i32| [b - a, b + bw - (a + aw), b + bw - a, b - (a + aw), b + bw / 2 - (a + aw / 2)];
    let dx = nearest(others.iter().flat_map(|o| along(moving.x, moving.w, o.x, o.w)).collect());
    let dy = nearest(others.iter().flat_map(|o| along(moving.y, moving.h, o.y, o.h)).collect());
    Rect { x: moving.x + dx, y: moving.y + dy, ..moving }
}

/// Dos marcas a lo largo del borde común, en píxeles del panel: dónde se dibujaron en la pantalla de
/// referencia y dónde han quedado en la otra para que a la vista sean la misma línea.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeMatch {
    pub reference: (f64, f64),
    pub adjusted: (f64, f64),
}

impl EyeMatch {
    /// Escala de la pantalla ajustada y cuánto empieza después (o antes) que la de referencia, en
    /// píxeles lógicos. `None` si las marcas no dan una medida que se pueda usar.
    pub fn solve(&self, reference_scale: f64) -> Option<(f64, i32)> {
        let span = |(a, b): (f64, f64)| b - a;
        let (reference, adjusted) = (span(self.reference), span(self.adjusted));
        if reference < 50.0 || adjusted < 50.0 {
            return None;
        }
        let scale = (reference_scale * adjusted / reference * 10_000.0).round() / 10_000.0;
        if !(0.5..=3.0).contains(&scale) {
            return None;
        }
        // Con la media de las dos marcas, el redondeo de la escala se reparte entre ambas.
        let middle = |(a, b): (f64, f64)| (a + b) / 2.0;
        let offset = middle(self.reference) / reference_scale - middle(self.adjusted) / scale;
        Some((scale, offset.round() as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    fn sizes(rects: &[Rect]) -> Vec<(i32, i32)> {
        rects.iter().map(|r| (r.w, r.h)).collect()
    }

    #[test]
    fn a_good_arrangement_is_left_alone() {
        let side = [rect(0, 420, 2194, 1234), rect(2194, 0, 2510, 1412)];
        assert_eq!(arrange(&side, &sizes(&side), 0), [(0, 420), (2194, 0)]);
        assert_eq!(arrange(&side, &sizes(&side), 1), [(0, 420), (2194, 0)]);
        let stacked = [rect(300, 1080, 1440, 900), rect(0, 0, 1920, 1080)];
        assert_eq!(arrange(&stacked, &sizes(&stacked), 0), [(300, 1080), (0, 0)]);
        let three = [rect(0, 0, 1000, 800), rect(1000, 0, 1000, 800), rect(1000, -600, 1000, 600)];
        assert_eq!(arrange(&three, &sizes(&three), 0), [(0, 600), (1000, 600), (1000, 0)]);
    }

    #[test]
    fn changing_a_size_closes_gaps_and_overlaps_without_reordering() {
        let row = [rect(0, 0, 1000, 800), rect(1000, 0, 1000, 800), rect(2000, 0, 1000, 800)];
        assert_eq!(arrange(&row, &[(500, 400), (1000, 800), (1000, 800)], 1), [(0, 0), (500, 0), (1500, 0)]);
        assert_eq!(arrange(&row, &[(3000, 2400), (1000, 800), (1000, 800)], 0), [(0, 0), (3000, 0), (4000, 0)]);
        let uneven = [rect(0, 300, 1000, 800), rect(1000, 0, 1000, 800)];
        assert_eq!(arrange(&uneven, &[(2000, 1600), (2000, 1600)], 0), [(0, 600), (2000, 0)]);
        let column = [rect(0, 0, 1920, 1080), rect(0, 1080, 1920, 1080)];
        assert_eq!(arrange(&column, &[(3840, 2160), (1920, 1080)], 0), [(0, 0), (0, 2160)]);
    }

    #[test]
    fn far_or_shifted_screens_end_up_touching() {
        let far = [rect(0, 0, 1000, 800), rect(100_000, 3000, 1000, 800)];
        assert_eq!(arrange(&far, &sizes(&far), 0), [(0, 0), (1000, 740)]);
        let rects: Vec<Rect> = arrange(&far, &sizes(&far), 0).into_iter().map(|(x, y)| rect(x, y, 1000, 800)).collect();
        assert!(!rects[0].overlaps(&rects[1]));
        assert_eq!(arrange(&[], &[], 0), []);
    }

    #[test]
    fn overlapping_screens_separate_by_the_shortest_way() {
        let a = rect(0, 0, 1000, 800);
        assert_eq!(a.side_of(&rect(900, 100, 1000, 800)), Side::Right);
        assert_eq!(a.side_of(&rect(100, 700, 1000, 800)), Side::Below);
        assert_eq!(a.side_of(&rect(100, -700, 1000, 800)), Side::Above);
        assert_eq!(a.side_of(&rect(-950, 20, 1000, 800)), Side::Left);
        // Solo se tocan en la esquina: vale como «al lado».
        assert_eq!(a.side_of(&rect(1000, 800, 1000, 800)), Side::Right);
    }

    #[test]
    fn dragging_snaps_to_edges_and_centres_within_reach() {
        let others = [rect(0, 0, 1000, 800)];
        assert_eq!(snap(rect(1010, 15, 500, 400), &others, 20), rect(1000, 0, 500, 400));
        assert_eq!(snap(rect(1010, 205, 500, 400), &others, 20), rect(1000, 200, 500, 400));
        assert_eq!(snap(rect(1100, 100, 500, 400), &others, 20), rect(1100, 100, 500, 400));
    }

    #[test]
    fn two_marks_give_the_scale_and_the_height() {
        // Dos paneles de la misma resolución, el ajustado un 25 % más denso y 100 px más arriba.
        let seen = EyeMatch { reference: (500.0, 1500.0), adjusted: (750.0, 2000.0) };
        let (scale, offset) = seen.solve(1.5).unwrap();
        assert_eq!(scale, 1.875);
        assert_eq!(offset, (500.0_f64 / 1.5 - 750.0 / 1.875).round() as i32);
        // Las dos marcas caen en el mismo punto lógico de cada pantalla.
        for (a, b) in [(500.0, 750.0), (1500.0, 2000.0)] {
            assert!((a / 1.5 - (offset as f64 + b / scale)).abs() < 1.0);
        }
        assert_eq!(EyeMatch { reference: (500.0, 1500.0), adjusted: (500.0, 1500.0) }.solve(2.0), Some((2.0, 0)));
    }

    #[test]
    fn marks_that_cannot_be_right_are_refused() {
        assert_eq!(EyeMatch { reference: (500.0, 1500.0), adjusted: (900.0, 910.0) }.solve(1.5), None);
        assert_eq!(EyeMatch { reference: (500.0, 1500.0), adjusted: (1500.0, 500.0) }.solve(1.5), None);
        assert_eq!(EyeMatch { reference: (0.0, 100.0), adjusted: (0.0, 2000.0) }.solve(1.5), None);
    }
}

//! Separar el sujeto del fondo y elegir zonas por color.
//!
//! macOS quita el fondo con una red neuronal. Aquí se aprenden los colores del borde (fondo) y
//! los del centro (sujeto) y se reparten los píxeles respetando los contornos de la imagen. Va
//! bien con fondos lisos o distintos del sujeto; con fondos revueltos, peor.

use crate::raster::Raster;

/// Zona conectada de color parecido al del punto (selección automática). `tolerance` de 0 a 1.
pub fn flood(img: &Raster, x: usize, y: usize, tolerance: f64) -> Vec<bool> {
    let (w, h) = (img.width, img.height);
    let mut out = vec![false; w * h];
    if x >= w || y >= h {
        return out;
    }
    let seed = img.pixel(x, y);
    let limit = (tolerance.clamp(0.0, 1.0) * 255.0) as i32;
    let near = |i: usize| {
        let p = &img.px[i * 4..i * 4 + 4];
        (0..4).map(|c| (i32::from(p[c]) - i32::from(seed[c])).abs()).max().unwrap_or(0) <= limit
    };
    let mut stack = vec![(x, y)];
    while let Some((x, y)) = stack.pop() {
        let row = y * w;
        if out[row + x] || !near(row + x) {
            continue;
        }
        let mut l = x;
        while l > 0 && !out[row + l - 1] && near(row + l - 1) {
            l -= 1;
        }
        let mut r = x;
        while r + 1 < w && !out[row + r + 1] && near(row + r + 1) {
            r += 1;
        }
        for i in l..=r {
            out[row + i] = true;
        }
        for ny in [y.wrapping_sub(1), y + 1] {
            if ny >= h {
                continue;
            }
            let mut inside = false;
            for i in l..=r {
                let k = ny * w + i;
                let ok = !out[k] && near(k);
                if ok && !inside {
                    stack.push((i, ny));
                }
                inside = ok;
            }
        }
    }
    out
}

type Rgb = [f32; 3];

fn dist(a: &Rgb, b: &Rgb) -> f32 {
    (0..3).map(|c| (a[c] - b[c]).powi(2)).sum()
}

/// Colores representativos de un grupo de píxeles (k-medias) con su peso.
fn palette(px: &[Rgb], k: usize) -> Vec<(Rgb, f32)> {
    if px.is_empty() {
        return Vec::new();
    }
    let mut centers: Vec<Rgb> = vec![px[px.len() / 2]];
    while centers.len() < k {
        // El siguiente, el píxel más lejano de los que ya hay.
        let far = px.iter().step_by((px.len() / 2000).max(1)).max_by(|a, b| {
            let d = |p: &Rgb| centers.iter().map(|c| dist(p, c)).fold(f32::MAX, f32::min);
            d(a).total_cmp(&d(b))
        });
        match far {
            Some(p) => centers.push(*p),
            None => break,
        }
    }
    let mut counts = vec![0f32; centers.len()];
    for _ in 0..8 {
        let mut sums = vec![[0f32; 3]; centers.len()];
        counts.iter_mut().for_each(|c| *c = 0.0);
        for p in px {
            let i = (0..centers.len()).min_by(|&a, &b| dist(p, &centers[a]).total_cmp(&dist(p, &centers[b]))).unwrap_or(0);
            counts[i] += 1.0;
            (0..3).for_each(|c| sums[i][c] += p[c]);
        }
        for (c, (s, n)) in centers.iter_mut().zip(sums.iter().zip(&counts)) {
            if *n > 0.0 {
                *c = s.map(|v| v / n);
            }
        }
    }
    let total = px.len() as f32;
    centers.into_iter().zip(counts).filter(|(_, n)| *n > total * 0.01).map(|(c, n)| (c, n / total)).collect()
}

fn cost(p: &Rgb, model: &[(Rgb, f32)]) -> f32 {
    model.iter().map(|(c, w)| dist(p, c) / 0.004 - w.ln()).fold(f32::MAX, f32::min)
}

fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tmp = vec![0f32; src.len()];
    let mut out = vec![0f32; src.len()];
    let pass = |src: &[f32], out: &mut [f32], n: usize, m: usize, step: usize, stride: usize| {
        for j in 0..m {
            let at = |i: usize| src[j * stride + i * step];
            let mut sum: f32 = (0..=r.min(n - 1)).map(at).sum();
            let mut cnt = r.min(n - 1) + 1;
            for i in 0..n {
                out[j * stride + i * step] = sum / cnt as f32;
                if i + r + 1 < n {
                    sum += at(i + r + 1);
                    cnt += 1;
                }
                if i >= r {
                    sum -= at(i - r);
                    cnt -= 1;
                }
            }
        }
    };
    pass(src, &mut tmp, w, h, 1, w);
    pass(&tmp, &mut out, h, w, w, 1);
    out
}

/// Suaviza `p` sin cruzar los contornos de `guide` (filtro guiado).
fn guided(guide: &[f32], p: &[f32], w: usize, h: usize, r: usize, eps: f32) -> Vec<f32> {
    let mul = |a: &[f32], b: &[f32]| -> Vec<f32> { a.iter().zip(b).map(|(x, y)| x * y).collect() };
    let (mi, mp) = (box_blur(guide, w, h, r), box_blur(p, w, h, r));
    let (cii, cip) = (box_blur(&mul(guide, guide), w, h, r), box_blur(&mul(guide, p), w, h, r));
    let a: Vec<f32> = (0..p.len()).map(|i| (cip[i] - mi[i] * mp[i]) / (cii[i] - mi[i] * mi[i] + eps)).collect();
    let b: Vec<f32> = (0..p.len()).map(|i| mp[i] - a[i] * mi[i]).collect();
    let (ma, mb) = (box_blur(&a, w, h, r), box_blur(&b, w, h, r));
    (0..p.len()).map(|i| ma[i] * guide[i] + mb[i]).collect()
}

/// Opacidad del sujeto (un byte por píxel), o `None` si no se distingue del fondo.
pub fn subject(img: &Raster) -> Option<Vec<u8>> {
    let scale = (360.0 / img.width.max(img.height) as f64).min(1.0);
    let small = img.flattened().resized((img.width as f64 * scale) as usize, (img.height as f64 * scale) as usize);
    let (w, h) = (small.width, small.height);
    if w < 16 || h < 16 {
        return None;
    }
    let px: Vec<Rgb> = small.px.chunks_exact(4).map(|p| [f32::from(p[2]) / 255.0, f32::from(p[1]) / 255.0, f32::from(p[0]) / 255.0]).collect();
    let luma: Vec<f32> = px.iter().map(|p| 0.3 * p[0] + 0.59 * p[1] + 0.11 * p[2]).collect();
    let ring = (w.min(h) / 14).max(2);
    let on_ring = |i: usize| {
        let (x, y) = (i % w, i / w);
        // El borde de abajo suele cortar al sujeto: no cuenta como fondo en su parte central.
        x < ring || y < ring || x >= w - ring || (y >= h - ring && (x < w / 5 || x > w * 4 / 5))
    };
    let mut back: Vec<Rgb> = (0..px.len()).filter(|&i| on_ring(i)).map(|i| px[i]).collect();
    let mut front: Vec<Rgb> = (0..px.len())
        .filter(|&i| ((i % w) as f32 / w as f32 - 0.5).abs() < 0.22 && ((i / w) as f32 / h as f32 - 0.55).abs() < 0.25)
        .map(|i| px[i])
        .collect();
    let mut prob = vec![0f32; px.len()];
    for round in 0..6 {
        let (bm, fm) = (palette(&back, 6), palette(&front, 6));
        // Lo del centro que se parece al fondo no enseña nada del sujeto.
        let fm: Vec<_> = if round == 0 { fm.into_iter().filter(|(c, _)| bm.iter().all(|(b, _)| dist(b, c) > 0.006)).collect() } else { fm };
        if bm.is_empty() || fm.is_empty() {
            return None;
        }
        for (i, p) in px.iter().enumerate() {
            let d = (cost(p, &bm) - cost(p, &fm)).clamp(-12.0, 12.0);
            let edge = if on_ring(i) { -3.0 } else { 0.0 };
            prob[i] = 1.0 / (1.0 + (-(d + edge) * 0.8).exp());
        }
        prob = guided(&luma, &prob, w, h, 5, 1e-3);
        back = (0..px.len()).filter(|&i| prob[i] < 0.3 || (on_ring(i) && prob[i] < 0.6)).map(|i| px[i]).collect();
        front = (0..px.len()).filter(|&i| prob[i] > 0.7).map(|i| px[i]).collect();
    }
    // Solo la mancha grande (y lo que quede cerca de su tamaño), sin agujeros sueltos.
    let mut solid: Vec<bool> = prob.iter().map(|&p| p > 0.5).collect();
    keep_large(&mut solid, w, h, true, 0.12);
    keep_large(&mut solid, w, h, false, 0.02);
    let area = solid.iter().filter(|&&s| s).count() as f32 / solid.len() as f32;
    if !(0.01..0.97).contains(&area) {
        return None;
    }
    let mask: Vec<f32> = solid.iter().zip(&prob).map(|(&s, &p)| if s { p.max(0.5) * 2.0 - 0.0 } else { 0.0 }.min(1.0)).collect();

    // A tamaño completo, el contorno se ajusta otra vez a los bordes de la imagen original.
    let (fw, fh) = (img.width, img.height);
    let full: Vec<f32> = (0..fw * fh)
        .map(|i| {
            let x = ((i % fw) as f32 + 0.5) * w as f32 / fw as f32 - 0.5;
            let y = ((i / fw) as f32 + 0.5) * h as f32 / fh as f32 - 0.5;
            let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
            let (x0, y0) = (x as usize, y as usize);
            let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
            let (tx, ty) = (x - x0 as f32, y - y0 as f32);
            let top = mask[y0 * w + x0] * (1.0 - tx) + mask[y0 * w + x1] * tx;
            let low = mask[y1 * w + x0] * (1.0 - tx) + mask[y1 * w + x1] * tx;
            top * (1.0 - ty) + low * ty
        })
        .collect();
    let guide: Vec<f32> =
        img.px.chunks_exact(4).map(|p| (0.11 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.3 * f32::from(p[2])) / 255.0).collect();
    let r = ((1.0 / scale) * 2.0).round().max(2.0) as usize;
    let fine = guided(&guide, &full, fw, fh, r, 4e-4);
    Some(fine.iter().map(|&v| (((v - 0.25) * 2.0).clamp(0.0, 1.0) * 255.0) as u8).collect())
}

/// Invierte las manchas de valor `value` que no llegan a `min` veces la mayor.
fn keep_large(m: &mut [bool], w: usize, h: usize, value: bool, min: f32) {
    let mut label = vec![0u32; m.len()];
    let mut sizes = vec![0usize];
    for s in 0..m.len() {
        if m[s] != value || label[s] != 0 {
            continue;
        }
        let id = sizes.len() as u32;
        let (mut stack, mut n) = (vec![s], 0);
        label[s] = id;
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, y) = (i % w, i / w);
            let mut go = |k: usize| {
                if m[k] == value && label[k] == 0 {
                    label[k] = id;
                    stack.push(k);
                }
            };
            if x > 0 {
                go(i - 1);
            }
            if x + 1 < w {
                go(i + 1);
            }
            if y > 0 {
                go(i - w);
            }
            if y + 1 < h {
                go(i + w);
            }
        }
        sizes.push(n);
    }
    let limit = (sizes.iter().copied().max().unwrap_or(0) as f32 * min) as usize;
    for (v, l) in m.iter_mut().zip(&label) {
        if *l != 0 && sizes[*l as usize] < limit {
            *v = !value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disc() -> Raster {
        let px = (0..200 * 160)
            .flat_map(|i| {
                let (x, y) = ((i % 200) as f64 - 100.0, (i / 200) as f64 - 85.0);
                if x * x + y * y < 45.0 * 45.0 { [40, 60, 210, 255] } else { [225, 230 - (i % 7) as u8, 220, 255] }
            })
            .collect();
        Raster::new(200, 160, px)
    }

    #[test]
    fn separates_a_subject_from_a_plain_background() {
        let m = subject(&disc()).expect("hay sujeto");
        assert!(m[85 * 200 + 100] > 230, "centro");
        assert!(m[5 * 200 + 5] < 20 && m[85 * 200 + 10] < 20, "fondo");
        let area = m.iter().filter(|&&v| v > 127).count() as f64;
        assert!((area / (std::f64::consts::PI * 45.0 * 45.0) - 1.0).abs() < 0.1, "{area}");
    }

    #[test]
    fn flood_stays_inside_the_color() {
        let m = flood(&disc(), 100, 85, 0.1);
        assert!(m[85 * 200 + 120] && !m[85 * 200 + 160]);
    }
}

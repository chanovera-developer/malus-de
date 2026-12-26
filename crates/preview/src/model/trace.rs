//! Trazado de rayos progresivo: luz del ambiente, sol con sombras y reflejos.

use super::render::{brdf, lighting, surface, threads, tonemap, world, Camera, World};
use super::{add, cross, dot, had, mix, mul, sub, unit, Scene, View, V3};
use crate::raster::Raster;

struct Node {
    lo: V3,
    hi: V3,
    /// Hoja: primer triángulo y cuántos. Rama: hijo izquierdo y 0 (el derecho va detrás).
    first: u32,
    count: u32,
}

struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

fn grow(a: &mut (V3, V3), p: V3) {
    for i in 0..3 {
        a.0[i] = a.0[i].min(p[i]);
        a.1[i] = a.1[i].max(p[i]);
    }
}

impl Bvh {
    fn new(w: &World) -> Self {
        let mid: Vec<V3> = w.tris.iter().map(|t| mul(t.iter().fold([0.0; 3], |a, &i| add(a, w.pos[i as usize])), 1.0 / 3.0)).collect();
        let mut b = Self { nodes: Vec::with_capacity(w.tris.len() / 2 + 1), order: (0..w.tris.len() as u32).collect() };
        b.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: 0, count: b.order.len() as u32 });
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let (first, count) = (b.nodes[n].first as usize, b.nodes[n].count as usize);
            let mut bx = ([f32::MAX; 3], [f32::MIN; 3]);
            let mut cx = bx;
            for &t in &b.order[first..first + count] {
                w.tris[t as usize].iter().for_each(|&i| grow(&mut bx, w.pos[i as usize]));
                grow(&mut cx, mid[t as usize]);
            }
            (b.nodes[n].lo, b.nodes[n].hi) = bx;
            let ext = sub(cx.1, cx.0);
            let axis = (0..3).max_by(|&i, &j| ext[i].total_cmp(&ext[j])).unwrap_or(0);
            if count <= 4 || ext[axis] <= 0.0 {
                continue;
            }
            let half = count / 2;
            b.order[first..first + count].select_nth_unstable_by(half, |a, c| mid[*a as usize][axis].total_cmp(&mid[*c as usize][axis]));
            let left = b.nodes.len() as u32;
            b.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: first as u32, count: half as u32 });
            b.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: (first + half) as u32, count: (count - half) as u32 });
            (b.nodes[n].first, b.nodes[n].count) = (left, 0);
            stack.extend([left as usize, left as usize + 1]);
        }
        b
    }

    /// Triángulo más cercano: distancia, índice y coordenadas.
    fn hit(&self, w: &World, o: V3, d: V3, max: f32, any: bool) -> Option<(f32, usize, V3)> {
        let inv = d.map(|v| 1.0 / if v.abs() < 1e-12 { 1e-12 } else { v });
        let enter = |n: &Node, best: f32| {
            let (mut a, mut b) = (0.0f32, best);
            for i in 0..3 {
                let (x, y) = ((n.lo[i] - o[i]) * inv[i], (n.hi[i] - o[i]) * inv[i]);
                a = a.max(x.min(y));
                b = b.min(x.max(y));
            }
            (a <= b * 1.000_01).then_some(a)
        };
        let mut best = max;
        let mut out = None;
        let mut stack = [0u32; 64];
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if enter(n, best).is_none() {
                continue;
            }
            if n.count == 0 {
                let (l, r) = (n.first, n.first + 1);
                let near_left = enter(&self.nodes[l as usize], best).unwrap_or(f32::MAX) <= enter(&self.nodes[r as usize], best).unwrap_or(f32::MAX);
                if sp + 2 <= stack.len() {
                    (stack[sp], stack[sp + 1]) = if near_left { (r, l) } else { (l, r) };
                    sp += 2;
                }
                continue;
            }
            for &t in &self.order[n.first as usize..(n.first + n.count) as usize] {
                let [a, b, c] = w.tris[t as usize].map(|i| w.pos[i as usize]);
                let (e1, e2) = (sub(b, a), sub(c, a));
                let p = cross(d, e2);
                let det = dot(e1, p);
                if det.abs() < 1e-20 {
                    continue;
                }
                let k = 1.0 / det;
                let s = sub(o, a);
                let u = dot(s, p) * k;
                let q = cross(s, e1);
                let v = dot(d, q) * k;
                let z = dot(e2, q) * k;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && z > 0.0 && z < best {
                    best = z;
                    out = Some((z, t as usize, [1.0 - u - v, u, v]));
                    if any {
                        return out;
                    }
                }
            }
        }
        out
    }
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / 16_777_216.0
    }
}

/// Imagen que mejora con cada [`Tracer::step`].
pub struct Tracer {
    scene: Scene,
    view: View,
    w: usize,
    h: usize,
    world: World,
    bvh: Bvh,
    acc: Vec<[f32; 4]>,
    pub samples: u32,
    eps: f32,
}

impl Tracer {
    pub fn new(scene: Scene, view: View, w: usize, h: usize) -> Self {
        let world = world(&scene);
        let bvh = Bvh::new(&world);
        let (lo, hi) = scene.bounds();
        Self { eps: super::len(sub(hi, lo)) * 1e-4, view, w, h, acc: vec![[0.0; 4]; w * h], samples: 0, world, bvh, scene }
    }

    /// Una muestra más por píxel.
    pub fn step(&mut self) {
        let n = self.samples;
        self.samples += 1;
        let mut acc = std::mem::take(&mut self.acc);
        let this = &*self;
        let cam = Camera::new(&this.view, this.w, this.h);
        let queue = std::sync::Mutex::new(acc.chunks_mut(this.w * 8).enumerate().collect::<Vec<_>>());
        std::thread::scope(|s| {
            for _ in 0..threads() {
                s.spawn(|| loop {
                    let Some((k, rows)) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                    for (i, o) in rows.iter_mut().enumerate() {
                        let (x, y) = (i % this.w, k * 8 + i / this.w);
                        let mut rng = Rng(((x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663) ^ (n + 1).wrapping_mul(83_492_791)) | 1);
                        (0..4).for_each(|_| {
                            rng.next();
                        });
                        let d = cam.ray(x as f32 + rng.next(), y as f32 + rng.next());
                        let c = this.trace(cam.eye, d, y as f32 / this.h as f32, &mut rng);
                        (0..4).for_each(|j| o[j] += c[j]);
                    }
                });
            }
        });
        self.acc = acc;
    }

    fn trace(&self, mut o: V3, mut d: V3, y: f32, rng: &mut Rng) -> [f32; 4] {
        let l = lighting(self.view.env);
        let (mut out, mut thr) = ([0.0; 3], [1.0; 3]);
        for bounce in 0..5 {
            let Some((t, tri, b)) = self.bvh.hit(&self.world, o, d, f32::MAX, false) else {
                if bounce == 0 {
                    if !self.view.background {
                        return [0.0; 4];
                    }
                    // Ya en espacio de pantalla: se deshace la curva para que case con el otro motor.
                    let c = mix(l.back.0, l.back.1, y * y * (3.0 - 2.0 * y)).map(|v| v.powf(2.2) / 0.92);
                    return [c[0], c[1], c[2], 1.0];
                }
                out = add(out, had(thr, l.sample(d, 0.3)));
                break;
            };
            let (_, mut n, base, m) = surface(&self.scene, &self.world, tri, b);
            if dot(n, d) > 0.0 {
                n = mul(n, -1.0);
            }
            let rgb = [base[0], base[1], base[2]];
            let p = add(add(o, mul(d, t)), mul(n, self.eps));
            out = add(out, had(thr, m.emissive));
            let v = mul(d, -1.0);
            // Sol con un disco pequeño: sombras de borde suave.
            let sun = unit(add(l.sun, mul([rng.next() - 0.5, rng.next() - 0.5, rng.next() - 0.5], 0.09)));
            if dot(n, sun) > 0.0 && self.bvh.hit(&self.world, p, sun, f32::MAX, true).is_none() {
                out = add(out, had(thr, had(brdf(rgb, m.metallic, m.roughness.max(0.12), n, v, sun), l.sun_color).map(|c| (c * 1.6).min(6.0))));
            }
            for k in &self.scene.lights {
                let e = sub(k.pos, p);
                let (dir, max, att) = if k.kind == super::LightKind::Distant { (unit(k.pos), f32::MAX, 1.0) } else { (unit(e), super::len(e), 1.0 / dot(e, e).max(1e-6)) };
                if self.bvh.hit(&self.world, p, dir, max, true).is_none() {
                    out = add(out, mul(had(thr, had(brdf(rgb, m.metallic, m.roughness, n, v, dir), k.color)), k.power * att));
                }
            }
            let f0 = mix([0.04; 3], rgb, m.metallic);
            let fr = f0.map(|x| x + (1.0 - x) * (1.0 - dot(n, v).max(0.0)).powi(5));
            let ps = ((fr[0] + fr[1] + fr[2]) / 3.0).max(m.metallic).clamp(0.05, 0.98);
            // Dirección al azar en el hemisferio, con más peso arriba.
            let (u1, u2) = (rng.next() * std::f32::consts::TAU, rng.next());
            let (r, z) = (u2.sqrt(), (1.0 - u2).sqrt());
            let tn = unit(cross(if n[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, n));
            let bt = cross(n, tn);
            let diff = add(add(mul(tn, r * u1.cos()), mul(bt, r * u1.sin())), mul(n, z));
            o = p;
            if rng.next() < ps {
                let refl = sub(mul(n, 2.0 * dot(n, v)), v);
                d = unit(mix(refl, diff, m.roughness * m.roughness));
                if dot(d, n) <= 0.0 {
                    break;
                }
                thr = had(thr, fr.map(|f| f / ps));
            } else {
                d = unit(diff);
                thr = had(thr, mul(rgb, (1.0 - m.metallic) / (1.0 - ps)));
            }
        }
        [out[0], out[1], out[2], 1.0]
    }

    pub fn image(&self) -> Raster {
        let n = self.samples.max(1) as f32;
        let px = self
            .acc
            .iter()
            .flat_map(|c| {
                let k = 1.0 / c[3].max(1e-6);
                let t = tonemap([c[0] * k, c[1] * k, c[2] * k]);
                [t[2], t[1], t[0], (c[3] / n * 255.0 + 0.5) as u8]
            })
            .collect();
        Raster::new(self.w, self.h, px)
    }
}

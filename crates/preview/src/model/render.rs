//! Dibujo por software en varios hilos.
//!
//! Primero se resuelve qué triángulo se ve en cada píxel (profundidad e índice) y después se
//! sombrea cada píxel una vez. Así cuesta lo mismo una malla simple que otra con mucho
//! solape, y no hace falta GPU: vale para miniaturas, impresión y máquinas virtuales.

use super::{add, cross, dot, had, len, mix, mul, sub, unit, Env, Material, Scene, View, V3};
use crate::raster::Raster;
use crate::settings::Engine;
use std::sync::Arc;

/// Luz de cada ambiente.
#[derive(Debug, Clone, Copy)]
pub struct Lighting {
    pub sky: V3,
    pub horizon: V3,
    pub ground: V3,
    /// Hacia la luz principal.
    pub sun: V3,
    pub sun_color: V3,
    /// Fondo: arriba y abajo.
    pub back: (V3, V3),
}

pub fn lighting(e: Env) -> Lighting {
    let l = |sky, horizon, ground, sun, sun_color, back| Lighting { sky, horizon, ground, sun: unit(sun), sun_color, back };
    match e {
        Env::Studio => l([1.0, 1.0, 1.02], [0.72, 0.73, 0.76], [0.36, 0.36, 0.38], [0.5, 0.9, 0.6], [1.5, 1.48, 1.45], ([0.80, 0.81, 0.83], [0.58, 0.59, 0.61])),
        Env::Cloudy => l([0.86, 0.92, 1.0], [0.78, 0.82, 0.87], [0.34, 0.34, 0.33], [0.2, 1.0, 0.3], [0.45, 0.47, 0.5], ([0.66, 0.72, 0.79], [0.48, 0.50, 0.52])),
        Env::Sunny => l([0.42, 0.63, 1.0], [0.74, 0.84, 0.96], [0.42, 0.38, 0.32], [0.55, 0.75, 0.35], [2.9, 2.7, 2.35], ([0.33, 0.56, 0.86], [0.66, 0.70, 0.70])),
        Env::Dusk => l([0.32, 0.30, 0.52], [1.0, 0.56, 0.34], [0.20, 0.16, 0.17], [0.9, 0.22, 0.3], [2.3, 1.15, 0.55], ([0.24, 0.22, 0.40], [0.78, 0.44, 0.32])),
        Env::Night => l([0.06, 0.08, 0.16], [0.09, 0.11, 0.18], [0.03, 0.03, 0.05], [-0.4, 0.8, 0.5], [0.42, 0.50, 0.72], ([0.03, 0.04, 0.09], [0.07, 0.08, 0.12])),
        Env::CityNight => l([0.07, 0.07, 0.14], [0.62, 0.40, 0.24], [0.14, 0.10, 0.10], [-0.8, 0.35, 0.5], [1.1, 0.72, 0.42], ([0.05, 0.05, 0.10], [0.25, 0.16, 0.13])),
        Env::Office => l([0.98, 0.95, 0.88], [0.60, 0.57, 0.52], [0.36, 0.31, 0.26], [0.1, 1.0, 0.25], [1.0, 0.96, 0.86], ([0.62, 0.60, 0.56], [0.42, 0.38, 0.34])),
    }
}

impl Lighting {
    /// Lo que llega del entorno en la dirección `d`; `rough` lo emborrona.
    pub fn sample(&self, d: V3, rough: f32) -> V3 {
        let k = 0.18 + rough * 0.75;
        let up = (d[1] / k).clamp(-1.0, 1.0);
        let t = up.abs() * up.abs() * (3.0 - 2.0 * up.abs());
        mix(self.horizon, if up > 0.0 { self.sky } else { self.ground }, t)
    }

    pub fn irradiance(&self, n: V3) -> V3 {
        let t = n[1] * 0.5 + 0.5;
        mix(mix(self.ground, self.horizon, (t * 2.0).min(1.0)), self.sky, (t * 2.0 - 1.0).max(0.0))
    }
}

pub fn tonemap(c: V3) -> [u8; 3] {
    c.map(|v| {
        let v = v.max(0.0) * 0.92;
        // Curva suave que apenas toca los medios tonos.
        let t = if v < 0.6 { v } else { 0.6 + 0.4 * (1.0 - (-(v - 0.6) / 0.4).exp()) };
        (t.powf(1.0 / 2.2) * 255.0 + 0.5) as u8
    })
}

pub fn linear(v: f32) -> f32 {
    v.max(0.0).powf(2.2)
}

/// Color de la textura en `uv`, bilineal y repetida, en lineal.
pub fn sample_texture(t: &Raster, uv: [f32; 2]) -> [f32; 4] {
    let (w, h) = (t.width as f32, t.height as f32);
    let (x, y) = (uv[0].rem_euclid(1.0) * w - 0.5, uv[1].rem_euclid(1.0) * h - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let get = |i: f32, j: f32| t.pixel((i.rem_euclid(w) as usize).min(t.width - 1), (j.rem_euclid(h) as usize).min(t.height - 1)).map(|v| f32::from(v) / 255.0);
    let (a, b, c, d) = (get(x.floor(), y.floor()), get(x.floor() + 1.0, y.floor()), get(x.floor(), y.floor() + 1.0), get(x.floor() + 1.0, y.floor() + 1.0));
    let m = |i: usize| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy;
    [linear(m(2)), linear(m(1)), linear(m(0)), m(3)]
}

/// Triángulos de toda la escena, ya en el mundo.
pub struct World {
    pub pos: Vec<V3>,
    pub nor: Vec<V3>,
    pub uv: Vec<[f32; 2]>,
    pub col: Vec<[f32; 4]>,
    pub tris: Vec<[u32; 3]>,
    pub mat: Vec<u32>,
    pub object: Vec<u32>,
    pub has_uv: bool,
    pub has_col: bool,
}

pub fn world(s: &Scene) -> World {
    let (v, t) = s.counts();
    let mut w = World {
        pos: Vec::with_capacity(v),
        nor: Vec::with_capacity(v),
        uv: Vec::new(),
        col: Vec::new(),
        tris: Vec::with_capacity(t),
        mat: Vec::with_capacity(t),
        object: Vec::with_capacity(t),
        has_uv: s.objects.iter().any(|o| !o.mesh.uv.is_empty()),
        has_col: s.objects.iter().any(|o| !o.mesh.col.is_empty()),
    };
    for (k, o) in s.objects.iter().enumerate() {
        let base = w.pos.len() as u32;
        let flip = o.transform.determinant() < 0.0;
        w.pos.extend(o.mesh.pos.iter().map(|p| o.transform.point(*p)));
        w.nor.extend(o.mesh.nor.iter().map(|n| o.transform.normal(*n)).map(|n| if flip { mul(n, -1.0) } else { n }));
        if w.has_uv {
            w.uv.extend((0..o.mesh.pos.len()).map(|i| o.mesh.uv.get(i).copied().unwrap_or_default()));
        }
        if w.has_col {
            w.col.extend((0..o.mesh.pos.len()).map(|i| o.mesh.col.get(i).copied().unwrap_or([1.0; 4])));
        }
        w.tris.extend(o.mesh.tris.iter().map(|t| if flip { [t[0] + base, t[2] + base, t[1] + base] } else { t.map(|i| i + base) }));
        w.mat.extend((0..o.mesh.tris.len()).map(|i| o.mesh.mats.get(i).copied().unwrap_or(o.material as u32)));
        w.object.extend(std::iter::repeat_n(k as u32, o.mesh.tris.len()));
    }
    w
}

struct Buffer {
    w: usize,
    h: usize,
    /// Profundidad inversa (mayor, más cerca) y triángulo + 1.
    z: Vec<f32>,
    id: Vec<u32>,
}

/// Punto de pantalla: x, y y 1/profundidad.
type Screen = [f32; 3];

fn raster(w: usize, h: usize, pts: &[Screen], tris: &[[u32; 3]], cull: bool) -> Buffer {
    let mut b = Buffer { w, h, z: vec![0.0; w * h], id: vec![0; w * h] };
    let threads = threads();
    // Franjas finas repartidas: el modelo suele estar en el centro.
    let band = (h / (threads * 3)).max(8);
    let work: Vec<(usize, &mut [f32], &mut [u32])> = b.z.chunks_mut(band * w).zip(b.id.chunks_mut(band * w)).enumerate().map(|(i, (z, d))| (i * band, z, d)).collect();
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); work.len()];
    for (i, t) in tris.iter().enumerate() {
        let p = t.map(|k| pts[k as usize]);
        // Lo que cruza el plano de la cámara no se recorta: se descarta.
        if p.iter().any(|p| p[2] <= 0.0) {
            continue;
        }
        let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
        if area == 0.0 || !area.is_finite() || cull && area > 0.0 {
            continue;
        }
        let (lo, hi) = (p[0][1].min(p[1][1]).min(p[2][1]), p[0][1].max(p[1][1]).max(p[2][1]));
        if hi < 0.0 || lo >= h as f32 {
            continue;
        }
        let (a, z) = ((lo.max(0.0) as usize) / band, ((hi.min(h as f32 - 1.0)) as usize) / band);
        lists[a..=z.min(work.len() - 1)].iter_mut().for_each(|l| l.push(i as u32));
    }
    let queue = std::sync::Mutex::new(work.into_iter().zip(lists).collect::<Vec<_>>());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let Some(((y0, z, id), list)) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                let y1 = y0 + z.len() / w;
                for i in list {
                    fill(pts, tris[i as usize], i + 1, w, (y0, y1), z, id);
                }
            });
        }
    });
    b
}

fn fill(pts: &[Screen], t: [u32; 3], id: u32, w: usize, (y0, y1): (usize, usize), zb: &mut [f32], ib: &mut [u32]) {
    let [mut a, mut b, c] = t.map(|k| pts[k as usize]);
    let mut area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area < 0.0 {
        std::mem::swap(&mut a, &mut b);
        area = -area;
    }
    let minx = a[0].min(b[0]).min(c[0]).max(0.0) as usize;
    let maxx = (a[0].max(b[0]).max(c[0]).min(w as f32 - 1.0)).max(0.0) as usize;
    let miny = (a[1].min(b[1]).min(c[1]).max(y0 as f32)) as usize;
    let maxy = (a[1].max(b[1]).max(c[1]).min(y1 as f32 - 1.0)).max(0.0) as usize;
    let inv = 1.0 / area;
    let edge = |p: Screen, q: Screen| (-(q[1] - p[1]) * inv, (q[0] - p[0]) * inv, p);
    let (e0, e1, e2) = (edge(b, c), edge(c, a), edge(a, b));
    for y in miny..=maxy {
        let py = y as f32 + 0.5;
        let at = |e: (f32, f32, Screen), px: f32| (px - e.2[0]) * e.0 + (py - e.2[1]) * e.1;
        let px = minx as f32 + 0.5;
        let (mut w0, mut w1, mut w2) = (at(e0, px), at(e1, px), at(e2, px));
        let row = (y - y0) * w;
        for x in minx..=maxx {
            if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                if z > zb[row + x] {
                    zb[row + x] = z;
                    ib[row + x] = id;
                }
            }
            w0 += e0.0;
            w1 += e1.0;
            w2 += e2.0;
        }
    }
}

pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(1).clamp(1, 16))
}

/// Cómo se pasa del mundo a la pantalla.
#[derive(Clone, Copy)]
pub struct Camera {
    pub eye: V3,
    pub right: V3,
    pub up: V3,
    pub back: V3,
    pub focal: f32,
    pub cx: f32,
    pub cy: f32,
}

impl Camera {
    pub fn new(v: &View, w: usize, h: usize) -> Self {
        let (right, up, back) = v.axes();
        // El campo se mide en el lado corto, para que el modelo quepa también a lo alto.
        let focal = w.min(h) as f32 * 0.5 / (v.fov * 0.5).tan();
        Self { eye: v.eye(), right, up, back, focal, cx: w as f32 * 0.5, cy: h as f32 * 0.5 }
    }

    pub fn project(&self, p: V3) -> Screen {
        let d = sub(p, self.eye);
        let z = -dot(d, self.back);
        if z <= 1e-6 {
            return [0.0, 0.0, -1.0];
        }
        let i = 1.0 / z;
        [self.cx + dot(d, self.right) * self.focal * i, self.cy - dot(d, self.up) * self.focal * i, i]
    }

    pub fn ray(&self, x: f32, y: f32) -> V3 {
        unit(sub(add(mul(self.right, (x - self.cx) / self.focal), mul(self.up, (self.cy - y) / self.focal)), self.back))
    }
}

/// Mapa de sombra de la luz principal.
struct Shadow {
    b: Buffer,
    r: V3,
    u: V3,
    d: V3,
    center: V3,
    scale: f32,
    radius: f32,
}

impl Shadow {
    fn new(w: &World, sun: V3, lo: V3, hi: V3) -> Self {
        const N: usize = 1024;
        let r = unit(cross(if sun[1].abs() > 0.95 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, sun));
        let u = cross(sun, r);
        let center = mul(add(lo, hi), 0.5);
        let radius = (len(sub(hi, lo)) * 0.5).max(1e-6);
        let scale = N as f32 * 0.49 / radius;
        let pts: Vec<Screen> = w
            .pos
            .iter()
            .map(|p| {
                let d = sub(*p, center);
                // Ortográfica; la «profundidad inversa» crece hacia la luz.
                [N as f32 * 0.5 + dot(d, r) * scale, N as f32 * 0.5 + dot(d, u) * scale, 2.0 + dot(d, sun) / radius]
            })
            .collect();
        Self { b: raster(N, N, &pts, &w.tris, false), r, u, d: sun, center, scale, radius }
    }

    /// De 0 (en sombra) a 1.
    fn light(&self, p: V3, n: V3) -> f32 {
        let q = sub(add(p, mul(n, self.radius * 0.006)), self.center);
        let half = self.b.w as f32 * 0.5;
        let (x, y, z) = (half + dot(q, self.r) * self.scale, half + dot(q, self.u) * self.scale, 2.0 + dot(q, self.d) / self.radius + 0.004);
        let mut lit = 0.0;
        for (dx, dy) in [(-1.6, -0.6), (0.6, -1.6), (1.6, 0.6), (-0.6, 1.6), (0.0, 0.0), (-2.6, 1.2), (2.6, -1.2), (1.2, 2.6)] {
            let (i, j) = ((x + dx) as isize, (y + dy) as isize);
            let inside = i >= 0 && j >= 0 && (i as usize) < self.b.w && (j as usize) < self.b.h;
            lit += f32::from(u8::from(!inside || self.b.z[j as usize * self.b.w + i as usize] <= z));
        }
        lit / 8.0
    }
}

/// Brillo de una luz con microfacetas (GGX) más difusa.
pub fn brdf(base: V3, metal: f32, rough: f32, n: V3, v: V3, l: V3) -> V3 {
    let nl = dot(n, l).max(0.0);
    if nl <= 0.0 {
        return [0.0; 3];
    }
    let h = unit(add(v, l));
    let a = (rough * rough).max(0.02);
    let nh = dot(n, h).max(0.0);
    let d = a * a / (std::f32::consts::PI * (nh * nh * (a * a - 1.0) + 1.0).powi(2)).max(1e-6);
    let nv = dot(n, v).max(0.05);
    let k = a * 0.5;
    let g = 1.0 / ((nl * (1.0 - k) + k) * (nv * (1.0 - k) + k)) * 0.25;
    let f0 = mix([0.04; 3], base, metal);
    let fc = (1.0 - dot(h, v).max(0.0)).powi(5);
    let f = f0.map(|x| x + (1.0 - x) * fc);
    let diff = mul(base, (1.0 - metal) / std::f32::consts::PI);
    mul(add(diff, mul(f, d * g)), nl)
}

pub fn surface(s: &Scene, w: &World, t: usize, b: V3) -> (V3, V3, [f32; 4], Material) {
    let tri = w.tris[t].map(|i| i as usize);
    let p = |a: &[V3]| add(add(mul(a[tri[0]], b[0]), mul(a[tri[1]], b[1])), mul(a[tri[2]], b[2]));
    let m = s.materials.get(w.mat[t] as usize).cloned().unwrap_or_default();
    let mut c = m.color;
    if w.has_uv {
        if let Some(tex) = m.texture.and_then(|t| s.textures.get(t)) {
            let uv = [0, 1].map(|i| w.uv[tri[0]][i] * b[0] + w.uv[tri[1]][i] * b[1] + w.uv[tri[2]][i] * b[2]);
            let q = sample_texture(tex, uv);
            (0..4).for_each(|i| c[i] *= q[i]);
        }
    }
    if w.has_col {
        (0..4).for_each(|i| c[i] *= w.col[tri[0]][i] * b[0] + w.col[tri[1]][i] * b[1] + w.col[tri[2]][i] * b[2]);
    }
    (p(&w.pos), unit(p(&w.nor)), c, m)
}

/// Peor calidad mientras se mueve, mejor al parar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Draft,
    Full,
}

/// Imagen definitiva con el motor de la vista.
pub fn render(scene: &Scene, view: &View, w: usize, h: usize) -> Raster {
    let (w, h) = (w.max(1), h.max(1));
    if view.engine == Engine::RayTracer && !scene.objects.is_empty() {
        let mut t = super::trace::Tracer::new(scene.clone(), *view, w, h);
        for _ in 0..24 {
            t.step();
        }
        return t.image();
    }
    draw(scene, &world(scene), view, w, h, Quality::Full)
}

pub fn draw(scene: &Scene, wd: &World, view: &View, w: usize, h: usize, q: Quality) -> Raster {
    // Con muchos píxeles ya no se notan los dientes: se ahorra el sobremuestreo.
    let ss = if q == Quality::Full && w * h < 5_000_000 { 2 } else { 1 };
    let (sw, sh) = (w * ss, h * ss);
    let cam = Camera::new(view, sw, sh);
    let light = lighting(view.env);
    let pts: Vec<Screen> = wd.pos.iter().map(|p| cam.project(*p)).collect();
    let buf = raster(sw, sh, &pts, &wd.tris, !view.double_sided);
    let (lo, hi) = scene.bounds();
    let shadow = (view.engine != Engine::Fast && q == Quality::Full && !wd.tris.is_empty()).then(|| Shadow::new(wd, light.sun, lo, hi));
    let radius = len(sub(hi, lo)) * 0.5;
    let selected = scene.objects.iter().position(|o| o.id == view.selected && view.selected != 0).map(|i| i as u32);

    let mut px = vec![0u8; w * h * 4];
    crate::raster::parallel_rows(&mut px, w * 4, |row, y| {
        for x in 0..w {
            let mut acc = [0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let (i, j) = (x * ss + sx, y * ss + sy);
                    let id = buf.id[j * sw + i];
                    if id == 0 {
                        if view.background {
                            let t = (j as f32 / sh as f32).clamp(0.0, 1.0);
                            let c = mix(light.back.0, light.back.1, t * t * (3.0 - 2.0 * t));
                            (0..3).for_each(|k| acc[k] += c[k] * 255.0);
                            acc[3] += 255.0;
                        }
                        continue;
                    }
                    let c = shade(scene, wd, &buf, &pts, &cam, &light, shadow.as_ref(), view, radius, i, j, id as usize - 1);
                    let c = tonemap(c);
                    (0..3).for_each(|k| acc[k] += f32::from(c[k]));
                    acc[3] += 255.0;
                }
            }
            let n = (ss * ss) as f32;
            let a = acc[3] / n;
            // Sin premultiplicar: el color, entre lo cubierto.
            let k = if acc[3] > 0.0 { 255.0 / acc[3] } else { 0.0 };
            let o = &mut row[x * 4..x * 4 + 4];
            (o[0], o[1], o[2], o[3]) = ((acc[2] * k) as u8, (acc[1] * k) as u8, (acc[0] * k) as u8, a as u8);
            if let Some(s) = selected {
                let own = |dx: isize, dy: isize| {
                    let (i, j) = ((x * ss) as isize + dx, (y * ss) as isize + dy);
                    i >= 0 && j >= 0 && (i as usize) < sw && (j as usize) < sh && {
                        let id = buf.id[j as usize * sw + i as usize];
                        id > 0 && wd.object[id as usize - 1] == s
                    }
                };
                let r = 2 * ss as isize;
                if !own(0, 0) && [(r, 0), (-r, 0), (0, r), (0, -r)].iter().any(|d| own(d.0, d.1)) {
                    o.copy_from_slice(&[255, 140, 40, 255]);
                }
            }
        }
    });
    if !scene.splats.is_empty() {
        splats(scene, &Camera::new(view, w, h), w, h, &mut px, &buf, ss, q);
    }
    Raster::new(w, h, px)
}

#[allow(clippy::too_many_arguments)]
fn shade(s: &Scene, w: &World, buf: &Buffer, pts: &[Screen], cam: &Camera, l: &Lighting, sh: Option<&Shadow>, view: &View, radius: f32, x: usize, y: usize, t: usize) -> V3 {
    let [a, b, c] = w.tris[t].map(|i| pts[i as usize]);
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let w1 = ((px - a[0]) * (c[1] - a[1]) - (py - a[1]) * (c[0] - a[0])) / area;
    let w2 = ((b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])) / area;
    // Con corrección de perspectiva.
    let (q0, q1, q2) = ((1.0 - w1 - w2) * a[2], w1 * b[2], w2 * c[2]);
    let k = 1.0 / (q0 + q1 + q2);
    let (p, mut n, base, m) = surface(s, w, t, [q0 * k, q1 * k, q2 * k]);
    let v = unit(sub(cam.eye, p));
    if dot(n, v) < 0.0 {
        n = mul(n, -1.0);
    }
    let rgb = [base[0], base[1], base[2]];
    let mut out = m.emissive;
    if view.engine == Engine::Fast {
        let d = dot(n, l.sun).max(0.0);
        return add(out, had(rgb, add(mul(l.irradiance(n), 0.55), mul(l.sun_color, d * 0.32))));
    }
    // Oclusión de contacto a partir de la profundidad.
    let z = 1.0 / buf.z[y * buf.w + x];
    let reach = (radius * 0.12 * cam.focal / z).clamp(3.0, 90.0);
    let mut occ = 0.0;
    if sh.is_some() {
        let spin = ((x * 7 + y * 13) % 16) as f32 * 0.3927;
        for i in 0..10 {
            let r = reach * (i as f32 + 0.6) / 10.0;
            let t = spin + i as f32 * 2.4;
            let (i, j) = (x as f32 + r * t.cos(), y as f32 + r * t.sin());
            if i < 0.0 || j < 0.0 || i >= buf.w as f32 || j >= buf.h as f32 {
                continue;
            }
            let iz = buf.z[j as usize * buf.w + i as usize];
            if iz > 0.0 {
                let q = 1.0 / iz;
                let d = sub(add(cam.eye, mul(cam.ray(i, j), q / dot(cam.ray(i, j), mul(cam.back, -1.0)))), p);
                let dist = len(d);
                occ += (dot(n, d) / dist.max(1e-9) - 0.12).max(0.0) / (1.0 + (dist / (radius * 0.12)).powi(2));
            }
        }
        occ /= 10.0;
    }
    let ao = (1.0 - occ * 1.9).clamp(0.12, 1.0);
    let lit = sh.map_or(1.0, |s| s.light(p, n));
    let f0 = mix([0.04; 3], rgb, m.metallic);
    let nv = dot(n, v).max(0.0);
    let fr = f0.map(|x| x + ((1.0 - m.roughness).max(x) - x) * (1.0 - nv).powi(5));
    let refl = sub(mul(n, 2.0 * dot(n, v)), v);
    out = add(out, mul(had(had(rgb, l.irradiance(n)), fr.map(|f| 1.0 - f)), (1.0 - m.metallic) * ao * 0.82));
    out = add(out, mul(had(l.sample(refl, m.roughness), fr), ao * (1.0 - m.roughness * 0.35)));
    out = add(out, mul(had(brdf(rgb, m.metallic, m.roughness, n, v, l.sun), l.sun_color), lit * 1.6));
    // Luz de relleno desde la cámara, para que nada quede en negro.
    out = add(out, mul(had(brdf(rgb, m.metallic, m.roughness.max(0.4), n, v, unit(add(v, [0.0, 0.3, 0.0]))), l.horizon), 0.35 * ao));
    for k in &s.lights {
        let d = sub(k.pos, p);
        let (dir, att) = if k.kind == super::LightKind::Distant { (unit(k.pos), 1.0) } else { (unit(d), 1.0 / dot(d, d).max(1e-6)) };
        out = add(out, mul(had(brdf(rgb, m.metallic, m.roughness, n, v, dir), k.color), k.power * att));
    }
    out
}

/// Manchas gaussianas de atrás adelante, mezcladas sobre lo ya dibujado.
#[allow(clippy::too_many_arguments)]
fn splats(s: &Scene, cam: &Camera, w: usize, h: usize, px: &mut [u8], buf: &Buffer, ss: usize, q: Quality) {
    struct P {
        x: f32,
        y: f32,
        iz: f32,
        r: f32,
        /// Inversa de la covarianza en pantalla.
        a: f32,
        b: f32,
        c: f32,
        color: V3,
        alpha: f32,
    }
    let skip = if q == Quality::Draft { (s.splats.len() / 350_000).max(1) } else { 1 };
    let mut v: Vec<P> = s
        .splats
        .iter()
        .step_by(skip)
        .filter_map(|g| {
            let p = cam.project(g.pos);
            if p[2] <= 0.0 {
                return None;
            }
            let d = sub(g.pos, cam.eye);
            let k = cam.focal * p[2];
            // Filas del jacobiano de la proyección, en el mundo.
            let (dx, dy) = (dot(d, cam.right) * p[2], dot(d, cam.up) * p[2]);
            let jx = mul(add(cam.right, mul(cam.back, dx)), k);
            let jy = mul(add(cam.up, mul(cam.back, dy)), -k);
            let c = &g.cov;
            let cm = |a: V3| [c[0] * a[0] + c[1] * a[1] + c[2] * a[2], c[1] * a[0] + c[3] * a[1] + c[4] * a[2], c[2] * a[0] + c[4] * a[1] + c[5] * a[2]];
            let (xx, xy, yy) = (dot(jx, cm(jx)) + 0.35, dot(jx, cm(jy)), dot(jy, cm(jy)) + 0.35);
            let det = xx * yy - xy * xy;
            if !(det > 1e-9) {
                return None;
            }
            let r = (3.0 * xx.max(yy).sqrt()).min(w.max(h) as f32);
            if p[0] + r < 0.0 || p[1] + r < 0.0 || p[0] - r > w as f32 || p[1] - r > h as f32 {
                return None;
            }
            Some(P { x: p[0], y: p[1], iz: p[2], r, a: yy / det, b: -xy / det, c: xx / det, color: g.color, alpha: g.alpha })
        })
        .collect();
    v.sort_unstable_by(|a, b| a.iz.total_cmp(&b.iz));
    let v = &v;
    let band = (h / (threads() * 3)).max(8);
    let queue = std::sync::Mutex::new(px.chunks_mut(band * w * 4).enumerate().collect::<Vec<_>>());
    std::thread::scope(|sc| {
        for _ in 0..threads() {
            sc.spawn(|| loop {
                let Some((k, rows)) = queue.lock().ok().and_then(|mut q| q.pop()) else { break };
                let (y0, y1) = (k * band, k * band + rows.len() / (w * 4));
                for p in v {
                    let (a, b) = ((p.y - p.r).max(y0 as f32) as usize, (p.y + p.r + 1.0).clamp(0.0, y1 as f32) as usize);
                    for y in a..b {
                        let dy = y as f32 + 0.5 - p.y;
                        for x in (p.x - p.r).max(0.0) as usize..(p.x + p.r + 1.0).clamp(0.0, w as f32) as usize {
                            let dx = x as f32 + 0.5 - p.x;
                            let e = p.a * dx * dx + 2.0 * p.b * dx * dy + p.c * dy * dy;
                            if e > 9.0 || buf.z[y * ss * buf.w + x * ss] > p.iz {
                                continue;
                            }
                            let al = p.alpha * (-0.5 * e).exp();
                            let o = &mut rows[((y - y0) * w + x) * 4..][..4];
                            for (i, c) in [p.color[2], p.color[1], p.color[0]].into_iter().enumerate() {
                                o[i] = (f32::from(o[i]) * (1.0 - al) + c * 255.0 * al + 0.5) as u8;
                            }
                            o[3] = (f32::from(o[3]) + (255.0 - f32::from(o[3])) * al + 0.5) as u8;
                        }
                    }
                }
            });
        }
    });
}

/// Objeto bajo un punto de la vista.
pub fn pick(scene: &Scene, view: &View, w: usize, h: usize, x: f64, y: f64) -> Option<u64> {
    let wd = world(scene);
    let cam = Camera::new(view, w.max(1), h.max(1));
    let pts: Vec<Screen> = wd.pos.iter().map(|p| cam.project(*p)).collect();
    let b = raster(w.max(1), h.max(1), &pts, &wd.tris, false);
    let id = *b.id.get((y.max(0.0) as usize) * b.w + x.max(0.0) as usize)?;
    (id > 0).then(|| scene.objects[wd.object[id as usize - 1] as usize].id)
}

/// Escena lista para dibujarse muchas veces.
#[derive(Clone)]
pub struct Prepared {
    pub scene: Arc<Scene>,
    pub world: Arc<World>,
}

impl Prepared {
    pub fn new(scene: Arc<Scene>) -> Self {
        let world = Arc::new(world(&scene));
        Self { scene, world }
    }

    pub fn draw(&self, view: &View, w: usize, h: usize, q: Quality) -> Raster {
        draw(&self.scene, &self.world, view, w.max(1), h.max(1), q)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{primitive, Primitive};
    use super::*;

    #[test]
    fn a_red_sphere_is_seen_in_the_middle() {
        let mut s = Scene::single("bola", primitive(Primitive::Sphere));
        s.materials[0].color = [0.8, 0.02, 0.02, 1.0];
        let v = View { background: false, ..View::fit(&s) };
        for engine in [Engine::Fast, Engine::Standard, Engine::RayTracer] {
            let r = render(&s, &View { engine, ..v }, 96, 72);
            let c = r.pixel(48, 36);
            assert!(c[2] > 90 && c[2] > c[0] * 2 && c[3] == 255, "{engine:?} {c:?}");
            assert_eq!(r.pixel(1, 1)[3], 0, "{engine:?}");
        }
        assert_eq!(pick(&s, &v, 96, 72, 48.0, 36.0), Some(s.objects[0].id));
        assert_eq!(pick(&s, &v, 96, 72, 1.0, 1.0), None);
    }

    #[test]
    fn a_splat_is_drawn_with_its_color() {
        let g = super::super::Splat { pos: [0.0; 3], cov: [0.01, 0.0, 0.0, 0.01, 0.0, 0.01], color: [0.0, 1.0, 0.0], alpha: 1.0 };
        let s = Scene { splats: Arc::new(vec![g]), ..Scene::default() };
        let v = View { distance: 3.0, background: false, ..View::default() };
        let c = render(&s, &v, 64, 64).pixel(32, 32);
        assert!(c[1] > 200 && c[3] > 200, "{c:?}");
    }
}

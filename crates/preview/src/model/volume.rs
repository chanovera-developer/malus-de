//! OpenVDB: humo y nubes como manchas; las superficies implícitas, como malla.

use super::{sub, Material, Mesh, Scene, Splat, V3};
use crate::{Error, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use vdb_rs::{Map, MetadataValue, VdbLevel, VdbReader};

/// Manchas como mucho: con más no se gana y se hace lento.
const MAX_SPLATS: usize = 260_000;

pub fn load(path: &Path) -> Result<Scene> {
    let open = || std::fs::File::open(path).map(std::io::BufReader::new).map_err(Error::new);
    let mut r = VdbReader::new(open()?).map_err(|e| Error::new(format!("{e:?}")))?;
    let mut names = r.available_grids();
    // La densidad manda; después, cualquier rejilla de números.
    names.sort_by_key(|n| (!n.starts_with("density"), !n.starts_with("surface"), n.clone()));
    let mut fail = Error::new("El volumen no tiene ninguna rejilla que se pueda dibujar");
    for n in names {
        let gd = r.grid_descriptors[&n].clone();
        if !gd.grid_type.contains("float") || gd.grid_type.contains("vec3") {
            continue;
        }
        let level_set = matches!(gd.meta_data.0.get("class"), Some(MetadataValue::String(c)) if c.contains("level set"));
        let half = gd.meta_data.is_half_float() || gd.grid_type.contains("HalfFloat");
        let voxels: Result<(Vec<(V3, f32, f32)>, f32)> = if half {
            r.read_grid::<half::f16>(&n).map(|g| (g.iter().map(|(p, v, l)| ([p.x, p.y, p.z], v.to_f32(), scale(l))).collect(), size(&g.transform))).map_err(|e| Error::new(format!("{e:?}")))
        } else {
            r.read_grid::<f32>(&n).map(|g| (g.iter().map(|(p, v, l)| ([p.x, p.y, p.z], v, scale(l))).collect(), size(&g.transform))).map_err(|e| Error::new(format!("{e:?}")))
        };
        match voxels {
            Ok((v, step)) if !v.is_empty() => {
                let mut s = if level_set { surface(&v, step) } else { cloud(&v, step) };
                s.info.push(("grid".into(), format!("{n} · {}", v.len())));
                if !s.is_empty() {
                    return Ok(s);
                }
            }
            Ok(_) => {}
            Err(e) => fail = e,
        }
    }
    Err(fail)
}

fn scale(l: VdbLevel) -> f32 {
    l.scale()
}

fn size(m: &Map) -> f32 {
    match m {
        Map::UniformScaleMap { voxel_size, .. } | Map::ScaleTranslateMap { voxel_size, .. } => voxel_size.x as f32,
    }
}

/// Densidad → manchas grises agrupadas en cubos hasta que quepan.
fn cloud(v: &[(V3, f32, f32)], step: f32) -> Scene {
    let max = v.iter().map(|x| x.1).fold(0.0, f32::max).max(1e-9);
    let mut k = 1.0f32;
    let cells = loop {
        let mut c: HashMap<[i32; 3], (V3, f32, f32)> = HashMap::new();
        for (p, d, s) in v.iter().filter(|x| x.1 > max * 0.004) {
            let k = k.max(*s);
            let e = c.entry(p.map(|x| (x / k).floor() as i32)).or_insert(([0.0; 3], 0.0, k));
            let center = p.map(|x| x + s * 0.5);
            (0..3).for_each(|i| e.0[i] += center[i] * d * s * s * s);
            e.1 += d * s * s * s;
        }
        if c.len() <= MAX_SPLATS || k > 64.0 {
            break c;
        }
        k *= 1.35;
    };
    let splats = cells
        .into_values()
        .map(|(p, d, k)| {
            let r = k * step * 0.62;
            let density = d / (k * k * k) / max;
            Splat { pos: p.map(|x| x / d * step), cov: [r * r, 0.0, 0.0, r * r, 0.0, r * r], color: [0.0; 3], alpha: (1.0 - (-density * k * 0.35).exp()).clamp(0.004, 0.95) }
        })
        .collect::<Vec<_>>();
    let mut s = Scene { splats: Arc::new(splats), ..Scene::default() };
    light(&mut s, step);
    s
}

/// Luz desde arriba: cuanta más densidad hay encima, más oscuro.
fn light(s: &mut Scene, step: f32) {
    let v = Arc::make_mut(&mut s.splats);
    let cell = step * 3.0 + v.first().map_or(0.0, |x| x.cov[0].sqrt());
    let key = |p: V3| ((p[0] / cell) as i32, (p[2] / cell) as i32);
    let mut order: Vec<usize> = (0..v.len()).collect();
    order.sort_by(|&a, &b| v[b].pos[1].total_cmp(&v[a].pos[1]));
    let mut over: HashMap<(i32, i32), f32> = HashMap::new();
    for i in order {
        let o = over.entry(key(v[i].pos)).or_insert(0.0);
        let l = 0.36 + 0.60 * (-*o * 0.10).exp();
        v[i].color = [l * 0.98, l * 0.99, l];
        *o += v[i].alpha;
    }
}

/// Paso por cero de un campo de distancias, con «redes de superficie».
fn surface(v: &[(V3, f32, f32)], step: f32) -> Scene {
    let grid: HashMap<[i32; 3], f32> = v.iter().filter(|x| x.2 == 1.0).map(|(p, d, _)| (p.map(|x| x as i32), *d)).collect();
    let mut m = Mesh::default();
    let mut vertex: HashMap<[i32; 3], u32> = HashMap::new();
    const E: [([i32; 3], [i32; 3]); 12] = [
        ([0, 0, 0], [1, 0, 0]), ([0, 1, 0], [1, 1, 0]), ([0, 0, 1], [1, 0, 1]), ([0, 1, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 1, 0]), ([1, 0, 0], [1, 1, 0]), ([0, 0, 1], [0, 1, 1]), ([1, 0, 1], [1, 1, 1]),
        ([0, 0, 0], [0, 0, 1]), ([1, 0, 0], [1, 0, 1]), ([0, 1, 0], [0, 1, 1]), ([1, 1, 0], [1, 1, 1]),
    ];
    let shift = |a: [i32; 3], b: [i32; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    for &c in grid.keys() {
        let (mut sum, mut n) = ([0f32; 3], 0f32);
        for (a, b) in E {
            let (Some(&x), Some(&y)) = (grid.get(&shift(c, a)), grid.get(&shift(c, b))) else { continue };
            if (x < 0.0) != (y < 0.0) {
                let t = x / (x - y);
                (0..3).for_each(|i| sum[i] += a[i] as f32 + (b[i] - a[i]) as f32 * t);
                n += 1.0;
            }
        }
        if n > 0.0 {
            vertex.insert(c, m.pos.len() as u32);
            m.pos.push([0, 1, 2].map(|i| (c[i] as f32 + sum[i] / n) * step));
        }
    }
    for (&c, &d) in &grid {
        for a in 0..3 {
            let mut e = [0; 3];
            e[a] = 1;
            let Some(&o) = grid.get(&shift(c, e)) else { continue };
            if (d < 0.0) == (o < 0.0) {
                continue;
            }
            let (mut u, mut w) = ([0; 3], [0; 3]);
            u[(a + 1) % 3] = -1;
            w[(a + 2) % 3] = -1;
            let q = [c, shift(c, u), shift(shift(c, u), w), shift(c, w)].map(|k| vertex.get(&k).copied());
            if let [Some(p), Some(q), Some(r), Some(s)] = q {
                let quad = if d < 0.0 { [p, q, r, s] } else { [s, r, q, p] };
                m.polygon(&quad, None);
            }
        }
    }
    // El gradiente da normales más suaves que las caras.
    m.nor = m
        .pos
        .iter()
        .map(|p| {
            let c = p.map(|x| (x / step).round() as i32);
            let g = |a: usize| {
                let mut e = [0; 3];
                e[a] = 1;
                let hi = grid.get(&shift(c, e)).copied();
                let lo = grid.get(&shift(c, e.map(|x: i32| -x))).copied();
                hi.zip(lo).map_or(0.0, |(h, l)| h - l)
            };
            super::unit([g(0), g(1), g(2)])
        })
        .collect();
    let _ = sub;
    let mut s = Scene { materials: vec![Material { roughness: 0.4, ..Material::default() }], ..Scene::default() };
    s.push("Superficie", m, 0, super::Mat4::ID);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(r: f32, f: impl Fn(f32) -> Option<f32>) -> Vec<(V3, f32, f32)> {
        let n = r as i32 + 3;
        let mut v = Vec::new();
        for x in -n..=n {
            for y in -n..=n {
                for z in -n..=n {
                    let d = ((x * x + y * y + z * z) as f32).sqrt() - r;
                    if let Some(d) = f(d) {
                        v.push(([x as f32, y as f32, z as f32], d, 1.0));
                    }
                }
            }
        }
        v
    }

    #[test]
    fn a_distance_field_becomes_a_closed_sphere() {
        let s = surface(&field(8.0, |d| (d.abs() < 3.0).then_some(d)), 0.1);
        let m = &s.objects[0].mesh;
        assert!(m.tris.len() > 500);
        for p in &m.pos {
            assert!((super::super::len(*p) - 0.8).abs() < 0.03, "{p:?}");
        }
        let out = m.tris.iter().filter(|t| super::super::dot(m.face_normal(t), m.pos[t[0] as usize]) > 0.0).count();
        assert_eq!(out, m.tris.len());
    }

    #[test]
    fn smoke_is_darker_below() {
        let s = cloud(&field(8.0, |d| (d < 0.0).then_some(1.0)), 1.0);
        let at = |up: bool| s.splats.iter().max_by(|a, b| if up { a.pos[1].total_cmp(&b.pos[1]) } else { b.pos[1].total_cmp(&a.pos[1]) }).unwrap().color[0];
        assert!(at(true) > at(false) + 0.05);
    }
}

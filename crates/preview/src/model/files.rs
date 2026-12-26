//! STL, OBJ, PLY (con nubes gaussianas), COLLADA y MaterialX.

use super::{linear, mul, texture_file, Mat4, Material, Mesh, Primitive, Scene, Splat, V3};
use crate::xml::{parse, NodeExt};
use crate::{Error, Result};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

fn bad() -> Error {
    Error::new("El modelo está dañado")
}

fn f32le(d: &[u8], at: usize) -> f32 {
    d.get(at..at + 4).map_or(0.0, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

// ---- STL ----

pub fn stl(d: &[u8]) -> Result<Scene> {
    let count = d.get(80..84).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut m = Mesh::default();
    let ascii = d.trim_ascii_start().starts_with(b"solid") && (count == 0 || 84 + count * 50 != d.len());
    if ascii {
        let text = String::from_utf8_lossy(d);
        let mut nums = Vec::new();
        for l in text.lines() {
            if let Some(v) = l.trim_start().strip_prefix("vertex") {
                nums.clear();
                nums.extend(v.split_whitespace().filter_map(|n| n.parse::<f32>().ok()));
                if let [x, y, z] = nums[..] {
                    m.pos.push([x, y, z]);
                }
            }
        }
    } else {
        for t in d.get(84..).ok_or_else(bad)?.chunks_exact(50).take(count.max(1)) {
            m.pos.extend((0..3).map(|k| [0, 1, 2].map(|i| f32le(t, 12 + k * 12 + i * 4))));
        }
    }
    m.tris = (0..m.pos.len() as u32 / 3).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect();
    let mut s = Scene::single("STL", m);
    // Los de impresión 3D vienen con «z» hacia arriba.
    s.z_up();
    Ok(s)
}

// ---- OBJ ----

fn mtl(model: &Path, name: &str, s: &mut Scene, index: &mut HashMap<String, usize>) {
    let Some(dir) = model.parent() else { return };
    let p = dir.join(name.trim());
    let ok = p.canonicalize().ok().zip(dir.canonicalize().ok()).is_some_and(|(p, d)| p.starts_with(d));
    let Some(text) = ok.then(|| std::fs::read(&p).ok()).flatten() else { return };
    for l in String::from_utf8_lossy(&text).lines() {
        let mut it = l.split_whitespace();
        let Some(key) = it.next() else { continue };
        let rest: Vec<&str> = it.collect();
        let num = |i: usize| rest.get(i).and_then(|v| v.parse::<f32>().ok());
        if key == "newmtl" {
            index.insert(rest.join(" "), s.materials.len());
            s.materials.push(Material { name: rest.join(" "), ..Material::default() });
            continue;
        }
        if index.is_empty() {
            continue;
        }
        let Some(m) = s.materials.last_mut() else { continue };
        match key {
            "Kd" => {
                if let (Some(r), Some(g), Some(b)) = (num(0), num(1), num(2)) {
                    m.color = [linear(r), linear(g), linear(b), m.color[3]];
                }
            }
            "Ke" => m.emissive = [num(0), num(1), num(2)].map(|v| v.unwrap_or(0.0)),
            "d" => m.color[3] = num(0).unwrap_or(1.0),
            "Tr" => m.color[3] = 1.0 - num(0).unwrap_or(0.0),
            "Ns" => m.roughness = (2.0 / (num(0).unwrap_or(10.0) + 2.0)).sqrt().clamp(0.08, 1.0),
            "Pr" => m.roughness = num(0).unwrap_or(0.5),
            "Pm" => m.metallic = num(0).unwrap_or(0.0),
            "map_Kd" => {
                // Las opciones («-s 1 1 1») van delante del nombre.
                let from = rest.iter().rposition(|t| t.starts_with('-') && t.len() > 1).map_or(0, |i| (i + 1..rest.len()).find(|&k| rest[k].parse::<f32>().is_err()).unwrap_or(rest.len()));
                if let Some(t) = texture_file(model, &rest[from..].join(" ")) {
                    m.texture = Some(s.textures.len());
                    m.color = [1.0, 1.0, 1.0, m.color[3]];
                    s.textures.push(Arc::new(t));
                }
            }
            _ => {}
        }
    }
}

pub fn obj(path: &Path, d: &[u8]) -> Result<Scene> {
    let text = String::from_utf8_lossy(d);
    let mut s = Scene { materials: vec![Material::default()], ..Scene::default() };
    let mut index = HashMap::new();
    let (mut v, mut vt, mut vn, mut vc) = (Vec::<V3>::new(), Vec::<[f32; 2]>::new(), Vec::<V3>::new(), Vec::<[f32; 4]>::new());
    let mut name = String::from("OBJ");
    let mut mat = 0usize;
    let mut m = Mesh::default();
    let mut seen: HashMap<(usize, usize, usize), u32> = HashMap::new();
    let (mut any_t, mut any_n) = (false, false);
    let flush = |s: &mut Scene, m: &mut Mesh, seen: &mut HashMap<_, _>, name: &str, t: bool, n: bool| {
        let mut out = std::mem::take(m);
        seen.clear();
        if !t {
            out.uv.clear();
        }
        if !n {
            out.nor.clear();
        }
        if out.col.iter().all(|c| *c == [1.0; 4]) {
            out.col.clear();
        }
        s.push(name, out, 0, Mat4::ID);
    };
    for l in text.lines() {
        let mut it = l.split_whitespace();
        let Some(key) = it.next() else { continue };
        let nums = |it: std::str::SplitWhitespace<'_>| it.filter_map(|n| n.parse::<f32>().ok()).collect::<Vec<_>>();
        match key {
            "v" => {
                let n = nums(it);
                if n.len() >= 3 {
                    v.push([n[0], n[1], n[2]]);
                    vc.push(if n.len() >= 6 { [linear(n[3]), linear(n[4]), linear(n[5]), 1.0] } else { [1.0; 4] });
                }
            }
            "vt" => {
                let n = nums(it);
                vt.push([n.first().copied().unwrap_or(0.0), 1.0 - n.get(1).copied().unwrap_or(0.0)]);
            }
            "vn" => {
                let n = nums(it);
                vn.push([n.first().copied().unwrap_or(0.0), n.get(1).copied().unwrap_or(0.0), n.get(2).copied().unwrap_or(0.0)]);
            }
            "f" => {
                let face: Vec<u32> = it
                    .filter_map(|c| {
                        let mut k = c.split('/').map(|n| n.parse::<i64>().ok());
                        let abs = |i: Option<i64>, n: usize| match i {
                            Some(i) if i > 0 => i as usize,
                            Some(i) if i < 0 => (n as i64 + i + 1).max(0) as usize,
                            _ => 0,
                        };
                        let key = (abs(k.next().flatten(), v.len()), abs(k.next().flatten(), vt.len()), abs(k.next().flatten(), vn.len()));
                        let p = *v.get(key.0.checked_sub(1)?)?;
                        any_t |= key.1 > 0;
                        any_n |= key.2 > 0;
                        Some(*seen.entry(key).or_insert_with(|| {
                            m.pos.push(p);
                            m.col.push(vc[key.0 - 1]);
                            m.uv.push(key.1.checked_sub(1).and_then(|i| vt.get(i)).copied().unwrap_or_default());
                            m.nor.push(key.2.checked_sub(1).and_then(|i| vn.get(i)).copied().unwrap_or([0.0, 1.0, 0.0]));
                            m.pos.len() as u32 - 1
                        }))
                    })
                    .collect();
                m.polygon(&face, Some(mat as u32));
            }
            "o" | "g" => {
                if !m.tris.is_empty() {
                    flush(&mut s, &mut m, &mut seen, &name, any_t, any_n);
                    (any_t, any_n) = (false, false);
                }
                name = it.collect::<Vec<_>>().join(" ");
            }
            "mtllib" => mtl(path, &it.collect::<Vec<_>>().join(" "), &mut s, &mut index),
            "usemtl" => mat = index.get(&it.collect::<Vec<_>>().join(" ")).copied().unwrap_or(0),
            _ => {}
        }
    }
    flush(&mut s, &mut m, &mut seen, &name, any_t, any_n);
    Ok(s)
}

// ---- PLY ----

#[derive(Clone, Copy, PartialEq)]
enum Num {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Num {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "char" | "int8" => Self::I8,
            "uchar" | "uint8" => Self::U8,
            "short" | "int16" => Self::I16,
            "ushort" | "uint16" => Self::U16,
            "int" | "int32" => Self::I32,
            "uint" | "uint32" => Self::U32,
            "float" | "float32" => Self::F32,
            "double" | "float64" => Self::F64,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::F64 => 8,
            _ => 4,
        }
    }

    fn read(self, d: &[u8], big: bool) -> f64 {
        let mut b = [0u8; 8];
        let n = self.size();
        b[..n].copy_from_slice(&d[..n]);
        if big {
            b[..n].reverse();
        }
        match self {
            Self::I8 => f64::from(b[0] as i8),
            Self::U8 => f64::from(b[0]),
            Self::I16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            Self::U16 => f64::from(u16::from_le_bytes([b[0], b[1]])),
            Self::I32 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Self::U32 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Self::F32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            Self::F64 => f64::from_le_bytes(b),
        }
    }
}

struct Prop {
    name: String,
    kind: Num,
    /// Tipo del contador si es una lista.
    list: Option<Num>,
}

struct Element {
    name: String,
    count: usize,
    props: Vec<Prop>,
}

/// Covarianza de una mancha con sus tres escalas y su giro (w, x, y, z).
fn covariance(scale: V3, q: [f32; 4]) -> [f32; 6] {
    let r = Mat4::quat([q[1], q[2], q[3], q[0]]).0;
    let s = scale.map(|v| v * v);
    let c = |i: usize, j: usize| (0..3).map(|k| r[i][k] * s[k] * r[j][k]).sum::<f32>();
    [c(0, 0), c(0, 1), c(0, 2), c(1, 1), c(1, 2), c(2, 2)]
}

fn splat_file(d: &[u8]) -> Scene {
    // Formato .splat: 32 bytes por mancha.
    let v = d
        .chunks_exact(32)
        .map(|c| {
            let q = [28, 29, 30, 31].map(|i| (f32::from(c[i]) - 128.0) / 128.0);
            Splat {
                pos: [0, 4, 8].map(|i| f32le(c, i)),
                cov: covariance([12, 16, 20].map(|i| f32le(c, i)), q),
                color: [24, 25, 26].map(|i| f32::from(c[i]) / 255.0),
                alpha: f32::from(c[27]) / 255.0,
            }
        })
        .collect();
    Scene { splats: Arc::new(v), ..Scene::default() }
}

/// Las capturas gaussianas vienen con «y» hacia abajo.
fn upright(mut s: Scene) -> Scene {
    s.apply(Mat4::rotate([1.0, 0.0, 0.0], std::f32::consts::PI));
    s
}

pub fn ply(d: &[u8], ext: &str) -> Result<Scene> {
    if ext == "splat" {
        return Ok(upright(splat_file(d)));
    }
    let end = d.windows(10).position(|w| w == b"end_header").ok_or_else(bad)?;
    let body = end + 10 + d[end + 10..].iter().position(|b| *b == b'\n').ok_or_else(bad)? + 1;
    let head = String::from_utf8_lossy(&d[..end]);
    let mut elements: Vec<Element> = Vec::new();
    let mut format = "";
    for l in head.lines() {
        let t: Vec<&str> = l.split_whitespace().collect();
        match t[..] {
            ["format", f, ..] => format = if f.contains("ascii") { "ascii" } else if f.contains("big") { "big" } else { "little" },
            ["element", n, c] => elements.push(Element { name: n.into(), count: c.parse().map_err(|_| bad())?, props: Vec::new() }),
            ["property", "list", c, k, n] => {
                let p = Prop { name: n.into(), kind: Num::parse(k).ok_or_else(bad)?, list: Num::parse(c) };
                elements.last_mut().ok_or_else(bad)?.props.push(p);
            }
            ["property", k, n] => {
                let p = Prop { name: n.into(), kind: Num::parse(k).ok_or_else(bad)?, list: None };
                elements.last_mut().ok_or_else(bad)?.props.push(p);
            }
            _ => {}
        }
    }
    let big = format == "big";
    let text = if format == "ascii" { String::from_utf8_lossy(&d[body..]) } else { "".into() };
    let mut words = text.split_ascii_whitespace();
    let mut at = body;
    let mut next = |k: Num| -> Result<f64> {
        if format == "ascii" {
            return words.next().and_then(|w| w.parse().ok()).ok_or_else(bad);
        }
        let b = d.get(at..at + k.size()).ok_or_else(bad)?;
        at += k.size();
        Ok(k.read(b, big))
    };
    let mut m = Mesh::default();
    let mut splats = Vec::new();
    for e in &elements {
        // Cada fila ocupa al menos un byte: un contador falso no reserva memoria.
        if e.count > d.len() {
            return Err(bad());
        }
        if e.name != "vertex" {
            let faces = e.name == "face" || e.name == "tristrips";
            let mut idx = Vec::new();
            for _ in 0..e.count {
                for p in &e.props {
                    let Some(c) = p.list else {
                        next(p.kind)?;
                        continue;
                    };
                    let n = next(c)? as usize;
                    if n > d.len() {
                        return Err(bad());
                    }
                    idx.clear();
                    for _ in 0..n {
                        idx.push(next(p.kind)? as i64 as u32);
                    }
                    if faces && p.name.starts_with("vert") {
                        m.polygon(&idx, None);
                    }
                }
            }
            continue;
        }
        let col = |names: &[&str]| e.props.iter().position(|p| names.contains(&p.name.as_str()));
        let (x, y, z) = (col(&["x"]).ok_or_else(bad)?, col(&["y"]).ok_or_else(bad)?, col(&["z"]).ok_or_else(bad)?);
        let nor = col(&["nx"]).zip(col(&["ny"])).zip(col(&["nz"]));
        let uv = col(&["s", "u", "texture_u"]).zip(col(&["t", "v", "texture_v"]));
        let rgb = col(&["red", "r", "diffuse_red"]).zip(col(&["green", "g", "diffuse_green"])).zip(col(&["blue", "b", "diffuse_blue"]));
        let alpha = col(&["alpha", "a"]);
        let sc = col(&["scale_0"]);
        let dc = col(&["f_dc_0"]);
        let rot = col(&["rot_0"]);
        let op = col(&["opacity"]);
        let mut row = vec![0f64; e.props.len()];
        for _ in 0..e.count {
            for (v, p) in row.iter_mut().zip(&e.props) {
                match p.list {
                    Some(c) => {
                        for _ in 0..next(c)? as usize {
                            next(p.kind)?;
                        }
                    }
                    None => *v = next(p.kind)?,
                }
            }
            let f = |i: usize| row.get(i).copied().unwrap_or(0.0) as f32;
            let pos = [f(x), f(y), f(z)];
            if let (Some(sc), Some(rot)) = (sc, rot) {
                let color = dc.map_or([0.6; 3], |c| [0, 1, 2].map(|i| (0.5 + 0.282_094_8 * f(c + i)).clamp(0.0, 1.0)));
                splats.push(Splat { pos, cov: covariance([0, 1, 2].map(|i| f(sc + i).exp()), [0, 1, 2, 3].map(|i| f(rot + i))), color, alpha: op.map_or(1.0, |o| 1.0 / (1.0 + (-f(o)).exp())) });
                continue;
            }
            m.pos.push(pos);
            if let Some(((a, b), c)) = nor {
                m.nor.push([f(a), f(b), f(c)]);
            }
            if let Some((a, b)) = uv {
                m.uv.push([f(a), 1.0 - f(b)]);
            }
            if let Some(((r, g), b)) = rgb {
                let k = if e.props[r].kind == Num::U8 { 1.0 / 255.0 } else { 1.0 };
                m.col.push([linear(f(r) * k), linear(f(g) * k), linear(f(b) * k), alpha.map_or(1.0, |a| f(a) * k)]);
            }
        }
    }
    if !splats.is_empty() {
        return Ok(upright(Scene { splats: Arc::new(splats), ..Scene::default() }));
    }
    if m.tris.is_empty() {
        // Nube de puntos: manchas redondas del tamaño del hueco medio entre puntos.
        let probe = Scene { splats: Arc::new(m.pos.iter().map(|p| Splat { pos: *p, cov: [0.0; 6], color: [0.0; 3], alpha: 1.0 }).collect()), ..Scene::default() };
        let (lo, hi) = probe.bounds();
        let r = super::len(super::sub(hi, lo)) / (m.pos.len() as f32).sqrt().max(1.0) * 0.35;
        let c = r * r;
        let v = m
            .pos
            .iter()
            .enumerate()
            .map(|(i, p)| Splat { pos: *p, cov: [c, 0.0, 0.0, c, 0.0, c], color: m.col.get(i).map_or([0.35, 0.40, 0.48], |c| [c[0], c[1], c[2]].map(|v| v.powf(1.0 / 2.2))), alpha: 0.95 })
            .collect();
        return Ok(Scene { splats: Arc::new(v), ..Scene::default() });
    }
    Ok(Scene::single("PLY", m))
}

// ---- COLLADA ----

fn floats(s: &str) -> Vec<f32> {
    s.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect()
}

pub fn dae(path: &Path, d: &[u8]) -> Result<Scene> {
    let text = String::from_utf8_lossy(d);
    let doc = parse(&text).ok_or_else(bad)?;
    let root = doc.root_element();
    type N<'a, 'i> = roxmltree::Node<'a, 'i>;
    let ids: HashMap<&str, N<'_, '_>> = root.descendants().filter_map(|n| Some((n.attr("id")?, n))).collect();
    let by = |u: Option<&str>| u.and_then(|u| ids.get(u.trim_start_matches('#')).copied());
    let mut s = Scene { materials: vec![Material::default()], ..Scene::default() };
    let mut mats: HashMap<String, usize> = HashMap::new();
    for m in root.all("material") {
        let Some(fx) = by(m.child("instance_effect").and_then(|e| e.attr("url"))) else { continue };
        let mut out = Material { name: m.attr("name").or(m.attr("id")).unwrap_or("").into(), ..Material::default() };
        if let Some(df) = fx.all("diffuse").first() {
            if let Some(c) = df.child("color") {
                let c = floats(&c.all_text());
                if c.len() >= 3 {
                    out.color = [linear(c[0]), linear(c[1]), linear(c[2]), c.get(3).copied().unwrap_or(1.0)];
                }
            }
            if let Some(t) = df.child("texture").and_then(|t| t.attr("texture")) {
                // muestreador → superficie → imagen, o la imagen directamente.
                let param = |sid: &str| fx.all("newparam").into_iter().find(|p| p.attr("sid") == Some(sid));
                let surface = param(t).and_then(|p| p.all("source").first().map(|s| s.all_text())).unwrap_or_else(|| t.into());
                let image = param(surface.trim()).and_then(|p| p.all("init_from").first().map(|s| s.all_text())).unwrap_or(surface);
                let file = by(Some(image.trim())).and_then(|i| i.all("init_from").first().map(|f| f.children().find(|c| c.is("ref")).map_or_else(|| f.all_text(), |r| r.all_text())));
                if let Some(img) = file.and_then(|f| texture_file(path, f.trim().trim_start_matches("file://"))) {
                    out.texture = Some(s.textures.len());
                    out.color = [1.0; 4];
                    s.textures.push(Arc::new(img));
                }
            }
        }
        if let Some(c) = fx.all("emission").first().and_then(|e| e.child("color")) {
            let c = floats(&c.all_text());
            if c.len() >= 3 {
                out.emissive = [linear(c[0]), linear(c[1]), linear(c[2])];
            }
        }
        mats.insert(m.attr("id").unwrap_or("").into(), s.materials.len());
        s.materials.push(out);
    }

    let source = |id: Option<&str>| -> (Vec<f32>, usize) {
        let Some(n) = by(id) else { return (Vec::new(), 1) };
        // `vertices` solo redirige a la fuente de posiciones.
        let n = if n.is("vertices") { by(n.kids("input").iter().find(|i| i.attr("semantic") == Some("POSITION")).and_then(|i| i.attr("source"))).unwrap_or(n) } else { n };
        let v = n.child("float_array").map(|f| floats(&f.all_text())).unwrap_or_default();
        (v, n.path("technique_common/accessor").and_then(|a| a.num("stride")).map_or(3, |s| s as usize).max(1))
    };
    let mesh_of = |g: N<'_, '_>, bind: &HashMap<String, usize>| -> Mesh {
        let mut m = Mesh::default();
        let Some(mesh) = g.child("mesh") else { return m };
        let (mut has_n, mut has_t) = (true, true);
        for p in mesh.children().filter(|c| matches!(c.tag_name().name(), "triangles" | "polylist" | "polygons")) {
            let inputs = p.kids("input");
            let stride = inputs.iter().filter_map(|i| i.num("offset")).fold(0.0, f64::max) as usize + 1;
            let find = |sem: &str| inputs.iter().find(|i| i.attr("semantic") == Some(sem)).map(|i| (i.num("offset").unwrap_or(0.0) as usize, source(i.attr("source"))));
            let Some(pos) = find("VERTEX") else { continue };
            let (nor, tex, col) = (find("NORMAL"), find("TEXCOORD"), find("COLOR"));
            has_n &= nor.is_some();
            has_t &= tex.is_some();
            let mat = p.attr("material").and_then(|m| bind.get(m)).copied().unwrap_or(0) as u32;
            let idx: Vec<Vec<usize>> = p.kids("p").iter().map(|p| p.all_text().split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect()).collect();
            let counts: Vec<usize> = p.child("vcount").map(|v| v.all_text().split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
            let mut emit = |face: &[usize]| {
                let ids: Vec<u32> = face
                    .chunks_exact(stride)
                    .map(|c| {
                        let get = |s: &(usize, (Vec<f32>, usize)), k: usize| s.1 .0.get(c[s.0] * s.1 .1 + k).copied().unwrap_or(0.0);
                        m.pos.push([0, 1, 2].map(|k| get(&pos, k)));
                        m.nor.push(nor.as_ref().map_or([0.0, 1.0, 0.0], |n| [0, 1, 2].map(|k| get(n, k))));
                        m.uv.push(tex.as_ref().map_or([0.0; 2], |t| [get(t, 0), 1.0 - get(t, 1)]));
                        m.col.push(col.as_ref().map_or([1.0; 4], |t| [linear(get(t, 0)), linear(get(t, 1)), linear(get(t, 2)), 1.0]));
                        m.pos.len() as u32 - 1
                    })
                    .collect();
                m.polygon(&ids, Some(mat));
            };
            for list in &idx {
                if p.is("polygons") {
                    emit(list);
                } else if p.is("triangles") {
                    list.chunks_exact(stride * 3).for_each(&mut emit);
                } else {
                    let mut at = 0;
                    for c in &counts {
                        if let Some(f) = list.get(at..at + c * stride) {
                            emit(f);
                        }
                        at += c * stride;
                    }
                }
            }
        }
        if !has_n {
            m.nor.clear();
        }
        if !has_t {
            m.uv.clear();
        }
        if m.col.iter().all(|c| *c == [1.0; 4]) {
            m.col.clear();
        }
        m
    };
    fn walk<'a, 'i: 'a>(n: N<'a, 'i>, parent: Mat4, depth: usize, f: &mut dyn FnMut(N<'a, 'i>, Mat4), by: &dyn Fn(Option<&str>) -> Option<N<'a, 'i>>) {
        if depth > 64 {
            return;
        }
        let mut t = parent;
        for c in n.children().filter(roxmltree::Node::is_element) {
            let v = || floats(&c.all_text());
            match c.tag_name().name() {
                "matrix" => {
                    let v = v();
                    if v.len() == 16 {
                        // COLLADA las escribe por filas.
                        t = t.then(Mat4([[v[0], v[1], v[2], v[3]], [v[4], v[5], v[6], v[7]], [v[8], v[9], v[10], v[11]], [v[12], v[13], v[14], v[15]]]));
                    }
                }
                "translate" => {
                    if let [x, y, z] = v()[..] {
                        t = t.then(Mat4::translate([x, y, z]));
                    }
                }
                "scale" => {
                    if let [x, y, z] = v()[..] {
                        t = t.then(Mat4::scale([x, y, z]));
                    }
                }
                "rotate" => {
                    if let [x, y, z, a] = v()[..] {
                        t = t.then(Mat4::rotate([x, y, z], a.to_radians()));
                    }
                }
                "node" => walk(c, t, depth + 1, f, by),
                "instance_node" => {
                    if let Some(k) = by(c.attr("url")) {
                        walk(k, t, depth + 1, f, by);
                    }
                }
                "instance_geometry" | "instance_controller" => f(c, t),
                _ => {}
            }
        }
    }
    let scene = by(root.path("scene/instance_visual_scene").and_then(|i| i.attr("url"))).or_else(|| root.all("visual_scene").first().copied());
    let mut found: Vec<(N<'_, '_>, Mat4)> = Vec::new();
    if let Some(v) = scene {
        walk(v, Mat4::ID, 0, &mut |n, t| found.push((n, t)), &by);
    }
    for (n, t) in found {
        let mut g = by(n.attr("url"));
        if n.is("instance_controller") {
            g = g.and_then(|c| by(c.child("skin").and_then(|s| s.attr("source"))));
        }
        let Some(g) = g else { continue };
        let bind: HashMap<String, usize> = n.all("instance_material").iter().filter_map(|m| Some((m.attr("symbol")?.to_string(), *mats.get(m.attr("target")?.trim_start_matches('#'))?))).collect();
        s.push(g.attr("name").unwrap_or("Malla"), mesh_of(g, &bind), 0, t);
    }
    if root.path("asset/up_axis").is_some_and(|u| u.all_text().trim() == "Z_UP") {
        s.z_up();
    }
    Ok(s)
}

// ---- MaterialX ----

/// Un material no tiene forma: se enseña sobre una esfera con su peana, como en macOS.
pub fn materialx(path: &Path, d: &[u8]) -> Result<Scene> {
    let text = String::from_utf8_lossy(d);
    let doc = parse(&text).ok_or_else(bad)?;
    let root = doc.root_element();
    let shader = root
        .descendants()
        .find(|n| n.is_element() && matches!(n.tag_name().name(), "standard_surface" | "open_pbr_surface" | "UsdPreviewSurface" | "gltf_pbr" | "surface_unlit" | "disney_principled"))
        .ok_or_else(|| Error::new("El archivo MaterialX no describe ninguna superficie conocida"))?;
    let input = |names: &[&str]| shader.kids("input").into_iter().find(|i| i.attr("name").is_some_and(|n| names.contains(&n)));
    let value = |names: &[&str]| -> Option<Vec<f32>> { input(names).and_then(|i| i.attr("value")).map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect()) };
    let one = |names: &[&str], d: f32| value(names).and_then(|v| v.first().copied()).unwrap_or(d);
    let mut m = Material { name: shader.attr("name").unwrap_or("").into(), ..Material::default() };
    let base = &["base_color", "diffuseColor", "color"][..];
    if let Some(c) = value(base).filter(|c| c.len() >= 3) {
        m.color = [c[0], c[1], c[2], 1.0];
    }
    let k = one(&["base", "base_weight"], 1.0);
    m.color = [m.color[0] * k, m.color[1] * k, m.color[2] * k, 1.0];
    m.metallic = one(&["metalness", "base_metalness", "metallic"], 0.0);
    m.roughness = one(&["specular_roughness", "roughness"], if shader.is("standard_surface") { 0.2 } else { 0.5 }).clamp(0.02, 1.0);
    if let Some(e) = value(&["emission_color", "emissiveColor", "emissive"]).filter(|e| e.len() >= 3) {
        m.emissive = mul([e[0], e[1], e[2]], one(&["emission", "emission_luminance"], if shader.is("standard_surface") { 0.0 } else { 1.0 }).min(4.0));
    }
    let mut s = Scene { materials: vec![m, Material { color: [0.18, 0.18, 0.19, 1.0], roughness: 0.6, ..Material::default() }], ..Scene::default() };
    // La textura del color, siguiendo la red de nodos hasta su archivo.
    if let Some(i) = input(base) {
        let named: HashMap<&str, _> = root.descendants().filter_map(|n| Some((n.attr("name")?, n))).collect();
        let mut queue: Vec<&str> = [i.attr("nodename"), i.attr("nodegraph"), i.attr("output")].into_iter().flatten().collect();
        for _ in 0..64 {
            let Some(n) = queue.pop().and_then(|q| named.get(q)) else { break };
            if let Some(f) = n.descendants().find(|c| c.is("input") && c.attr("name") == Some("file")).and_then(|f| f.attr("value")) {
                if let Some(t) = texture_file(path, f) {
                    s.materials[0].texture = Some(0);
                    s.materials[0].color = [1.0; 4];
                    s.textures.push(Arc::new(t));
                    break;
                }
            }
            queue.extend(n.descendants().filter(|c| c.is_element()).flat_map(|c| [c.attr("nodename"), c.attr("nodegraph")]).flatten());
        }
    }
    s.push(&s.materials[0].name.clone(), super::primitive(Primitive::Sphere), 0, Mat4::ID);
    s.push("Peana", super::primitive(Primitive::Cylinder), 1, Mat4::translate([0.0, -0.54, 0.0]).then(Mat4::scale([0.62, 0.10, 0.62])));
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obj_with_relative_indices_and_quads() {
        let s = obj(Path::new("/x/a.obj"), b"o cubo\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvn 0 0 1\nf -4/1/1 -3/1/1 -2/1/1 -1/1/1\n").unwrap();
        assert_eq!((s.objects[0].name.as_str(), s.counts()), ("cubo", (4, 2)));
        assert_eq!(s.objects[0].mesh.nor[0], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn stl_both_flavours() {
        let t = b"solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid";
        assert_eq!(stl(t).unwrap().counts().1, 1);
        let mut b = vec![0u8; 80];
        b[..5].copy_from_slice(b"solid");
        b.extend(1u32.to_le_bytes());
        for v in [0.0f32, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0, 0]);
        assert_eq!(stl(&b).unwrap().counts().1, 1);
    }

    #[test]
    fn ply_ascii_points_and_splats() {
        let p = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n0 0 0 255 0 0\n1 0 0 255 0 0\n0 1 0 255 0 0\n3 0 1 2\n";
        let s = ply(p, "ply").unwrap();
        assert_eq!((s.counts().1, s.objects[0].mesh.col[0][0]), (1, 1.0));
        let g = b"ply\nformat ascii 1.0\nelement vertex 1\nproperty float x\nproperty float y\nproperty float z\nproperty float f_dc_0\nproperty float f_dc_1\nproperty float f_dc_2\nproperty float opacity\nproperty float scale_0\nproperty float scale_1\nproperty float scale_2\nproperty float rot_0\nproperty float rot_1\nproperty float rot_2\nproperty float rot_3\nend_header\n1 2 3 1 0 0 10 -1 -1 -1 1 0 0 0\n";
        let s = ply(g, "ply").unwrap();
        assert_eq!(s.splats.len(), 1);
        assert!((s.splats[0].pos[1] + 2.0).abs() < 1e-5 && s.splats[0].alpha > 0.99);
        assert!(ply(b"ply\nformat ascii 1.0\nelement vertex 99999999\nproperty float x\nproperty float y\nproperty float z\nend_header\n", "ply").is_err());
    }

    #[test]
    fn collada_scene_with_transform() {
        let d = r##"<COLLADA><asset><up_axis>Y_UP</up_axis></asset><library_geometries><geometry id="g" name="cara"><mesh><source id="p"><float_array>0 0 0 1 0 0 0 1 0</float_array><technique_common><accessor stride="3"/></technique_common></source><vertices id="v"><input semantic="POSITION" source="#p"/></vertices><triangles count="1"><input semantic="VERTEX" source="#v" offset="0"/><p>0 1 2</p></triangles></mesh></geometry></library_geometries><library_visual_scenes><visual_scene id="s"><node><translate>0 0 5</translate><instance_geometry url="#g"/></node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
        let s = dae(Path::new("/x/a.dae"), d.as_bytes()).unwrap();
        assert_eq!((s.counts().1, s.bounds().0[2]), (1, 5.0));
    }
}

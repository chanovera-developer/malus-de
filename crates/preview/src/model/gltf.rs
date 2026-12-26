//! glTF 2.0 y GLB.

use super::{Mat4, Material, Mesh, Scene, V3};
use crate::{Error, Result};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

fn bad() -> Error {
    Error::new("El modelo glTF está dañado")
}

fn data_uri(u: &str) -> Option<Vec<u8>> {
    let (head, d) = u.strip_prefix("data:")?.split_once(',')?;
    head.contains("base64").then(|| glib::base64_decode(d))
}

struct Gltf {
    j: Value,
    buffers: Vec<Vec<u8>>,
}

impl Gltf {
    fn view(&self, i: usize) -> Option<(&[u8], usize)> {
        let v = &self.j["bufferViews"][i];
        let from = v["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = v["byteLength"].as_u64()? as usize;
        let b = self.buffers.get(v["buffer"].as_u64()? as usize)?;
        Some((b.get(from..from.checked_add(len)?)?, v["byteStride"].as_u64().unwrap_or(0) as usize))
    }

    /// Un accesor como filas de números, ya normalizados.
    fn accessor(&self, i: &Value) -> Option<Vec<[f32; 4]>> {
        let a = &self.j["accessors"][i.as_u64()? as usize];
        let n = match a["type"].as_str()? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => return None,
        };
        let count = a["count"].as_u64()? as usize;
        let norm = a["normalized"].as_bool().unwrap_or(false);
        let read = |kind: u64, d: &[u8]| -> Option<f32> {
            Some(match kind {
                5120 => f32::from(d[0] as i8) / if norm { 127.0 } else { 1.0 },
                5121 => f32::from(d[0]) / if norm { 255.0 } else { 1.0 },
                5122 => f32::from(i16::from_le_bytes([d[0], d[1]])) / if norm { 32767.0 } else { 1.0 },
                5123 => f32::from(u16::from_le_bytes([d[0], d[1]])) / if norm { 65535.0 } else { 1.0 },
                // Los índices pasan por aquí: exactos hasta 16 millones.
                5125 => f32::from_bits(u32::from_le_bytes([d[0], d[1], d[2], d[3]])),
                5126 => f32::from_le_bytes([d[0], d[1], d[2], d[3]]),
                _ => return None,
            })
        };
        let size = |k: u64| match k {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            _ => 4,
        };
        let kind = a["componentType"].as_u64()?;
        let mut out = Vec::new();
        if let Some(v) = a["bufferView"].as_u64() {
            let (d, stride) = self.view(v as usize)?;
            let d = d.get(a["byteOffset"].as_u64().unwrap_or(0) as usize..)?;
            let stride = if stride == 0 { n * size(kind) } else { stride };
            out.reserve(count.min(d.len()));
            for r in 0..count {
                let row = d.get(r * stride..r * stride + n * size(kind))?;
                let mut o = [0.0, 0.0, 0.0, 1.0];
                for (c, v) in o.iter_mut().enumerate().take(n) {
                    *v = read(kind, &row[c * size(kind)..])?;
                }
                out.push(o);
            }
        } else {
            if count > 50_000_000 {
                return None;
            }
            out.resize(count, [0.0, 0.0, 0.0, 1.0]);
        }
        let sp = &a["sparse"];
        if sp.is_object() {
            let m = sp["count"].as_u64()? as usize;
            let (ik, iv) = (sp["indices"]["componentType"].as_u64()?, sp["indices"]["bufferView"].as_u64()?);
            let id = self.view(iv as usize)?.0.get(sp["indices"]["byteOffset"].as_u64().unwrap_or(0) as usize..)?;
            let vd = self.view(sp["values"]["bufferView"].as_u64()? as usize)?.0.get(sp["values"]["byteOffset"].as_u64().unwrap_or(0) as usize..)?;
            for k in 0..m {
                let r = id.get(k * size(ik)..(k + 1) * size(ik))?;
                let at = r.iter().rev().fold(0usize, |a, b| a << 8 | usize::from(*b));
                let row = vd.get(k * n * size(kind)..(k + 1) * n * size(kind))?;
                let o = out.get_mut(at)?;
                for (c, v) in o.iter_mut().enumerate().take(n) {
                    *v = read(kind, &row[c * size(kind)..])?;
                }
            }
        }
        Some(out)
    }

    fn indices(&self, i: &Value) -> Option<Vec<u32>> {
        let kind = self.j["accessors"][i.as_u64()? as usize]["componentType"].as_u64()?;
        Some(self.accessor(i)?.into_iter().map(|v| if kind == 5125 { v[0].to_bits() } else { v[0] as u32 }).collect())
    }
}

pub fn load(path: &Path, d: &[u8]) -> Result<Scene> {
    let mut bin = None;
    let j: Value = if d.starts_with(b"glTF") {
        let mut at = 12;
        let mut json = None;
        while let Some(h) = d.get(at..at + 8) {
            let n = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
            let body = d.get(at + 8..(at + 8).checked_add(n).ok_or_else(bad)?).ok_or_else(bad)?;
            match &h[4..8] {
                b"JSON" => json = Some(serde_json::from_slice(body).map_err(|_| bad())?),
                b"BIN\0" => bin = Some(body.to_vec()),
                _ => {}
            }
            at += 8 + n;
        }
        json.ok_or_else(bad)?
    } else {
        serde_json::from_slice(d).map_err(|_| bad())?
    };
    for e in j["extensionsRequired"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if matches!(e, "KHR_draco_mesh_compression" | "EXT_meshopt_compression") {
            return Err(Error::new(format!("El modelo usa una compresión que no se puede leer ({e})")));
        }
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let file = |u: &str| -> Option<Vec<u8>> {
        if u.starts_with("data:") {
            return data_uri(u);
        }
        let u = glib::Uri::unescape_string(u, None)?;
        let p = dir.join(u.as_str()).canonicalize().ok()?;
        p.starts_with(dir.canonicalize().ok()?).then(|| std::fs::read(p).ok()).flatten()
    };
    let mut buffers = Vec::new();
    for b in j["buffers"].as_array().into_iter().flatten() {
        buffers.push(match b["uri"].as_str() {
            Some(u) => file(u).ok_or_else(|| Error::new(format!("Falta un archivo del modelo: {}", if u.starts_with("data:") { "datos" } else { u })))?,
            None => bin.take().ok_or_else(bad)?,
        });
    }
    let g = Gltf { j, buffers };
    let mut s = Scene::default();
    // Texturas: solo las de color.
    let mut tex: std::collections::HashMap<u64, Option<usize>> = Default::default();
    let mut texture = |s: &mut Scene, t: &Value| -> Option<usize> {
        let i = g.j["textures"][t["index"].as_u64()? as usize].clone();
        let src = i["source"].as_u64().or_else(|| i["extensions"].as_object()?.values().find_map(|e| e["source"].as_u64()))?;
        *tex.entry(src).or_insert_with(|| {
            let img = &g.j["images"][src as usize];
            let data = match img["uri"].as_str() {
                Some(u) => file(u),
                None => g.view(img["bufferView"].as_u64()? as usize).map(|v| v.0.to_vec()),
            }?;
            let r = crate::raster::decode_bytes(&data).ok()?;
            s.textures.push(Arc::new(r));
            Some(s.textures.len() - 1)
        })
    };
    for m in g.j["materials"].as_array().into_iter().flatten() {
        let p = &m["pbrMetallicRoughness"];
        let v = |x: &Value, i: usize, d: f32| x[i].as_f64().map_or(d, |v| v as f32);
        let mut out = Material {
            name: m["name"].as_str().unwrap_or("").into(),
            color: [0, 1, 2, 3].map(|i| v(&p["baseColorFactor"], i, 1.0)),
            metallic: p["metallicFactor"].as_f64().unwrap_or(1.0) as f32,
            roughness: p["roughnessFactor"].as_f64().unwrap_or(1.0) as f32,
            emissive: [0, 1, 2].map(|i| v(&m["emissiveFactor"], i, 0.0)),
            texture: texture(&mut s, &p["baseColorTexture"]),
        };
        // La luz propia pintada en una textura no se dibuja: mejor sin ella que todo encendido.
        if m["emissiveTexture"].is_object() {
            out.emissive = [0.0; 3];
        }
        // Metal y aspereza por textura: valores medios.
        if p["metallicRoughnessTexture"].is_object() {
            let avg = texture(&mut s, &p["metallicRoughnessTexture"]).map(|t| average(&s.textures[t]));
            if let Some(a) = avg {
                out.metallic *= a[2];
                out.roughness *= a[1];
            }
        }
        let sg = &m["extensions"]["KHR_materials_pbrSpecularGlossiness"];
        if sg.is_object() {
            out.color = [0, 1, 2, 3].map(|i| v(&sg["diffuseFactor"], i, 1.0));
            out.metallic = 0.0;
            out.roughness = 1.0 - sg["glossinessFactor"].as_f64().unwrap_or(1.0) as f32;
            out.texture = texture(&mut s, &sg["diffuseTexture"]);
        }
        s.materials.push(out);
    }
    let plain = s.materials.len();
    s.materials.push(Material::default());

    // Mallas compartidas por varios nodos: se leen una vez.
    let mut cache: std::collections::HashMap<usize, Mesh> = Default::default();
    let mut stack: Vec<(usize, Mat4, usize)> = {
        let sc = g.j["scene"].as_u64().unwrap_or(0) as usize;
        let roots = g.j["scenes"][sc]["nodes"].as_array();
        match roots {
            Some(r) => r.iter().filter_map(|n| Some((n.as_u64()? as usize, Mat4::ID, 0))).collect(),
            None => (0..g.j["nodes"].as_array().map_or(0, Vec::len)).map(|i| (i, Mat4::ID, 0)).collect(),
        }
    };
    while let Some((i, parent, depth)) = stack.pop() {
        let n = &g.j["nodes"][i];
        if depth > 128 || s.objects.len() > 200_000 {
            break;
        }
        let f = |k: &str| -> Option<Vec<f32>> { n[k].as_array().map(|a| a.iter().filter_map(|v| Some(v.as_f64()? as f32)).collect()) };
        let local = match f("matrix") {
            Some(m) if m.len() == 16 => Mat4::columns(&m),
            _ => {
                let v3 = |k: &str, d: V3| f(k).filter(|v| v.len() == 3).map_or(d, |v| [v[0], v[1], v[2]]);
                let q = f("rotation").filter(|v| v.len() == 4).map_or([0.0, 0.0, 0.0, 1.0], |v| [v[0], v[1], v[2], v[3]]);
                Mat4::translate(v3("translation", [0.0; 3])).then(Mat4::quat(q)).then(Mat4::scale(v3("scale", [1.0; 3])))
            }
        };
        let t = parent.then(local);
        stack.extend(n["children"].as_array().into_iter().flatten().filter_map(|c| Some((c.as_u64()? as usize, t, depth + 1))));
        let Some(mi) = n["mesh"].as_u64().map(|m| m as usize) else { continue };
        let name = n["name"].as_str().or(g.j["meshes"][mi]["name"].as_str()).unwrap_or("Malla").to_string();
        if !cache.contains_key(&mi) {
            let mut m = Mesh::default();
            let (mut all_n, mut all_t, mut any_c) = (true, true, false);
            for p in g.j["meshes"][mi]["primitives"].as_array().into_iter().flatten() {
                let a = &p["attributes"];
                let mode = p["mode"].as_u64().unwrap_or(4);
                if !(4..=6).contains(&mode) {
                    continue;
                }
                let Some(pos) = g.accessor(&a["POSITION"]) else { continue };
                let base = m.pos.len() as u32;
                let count = pos.len();
                let nor = g.accessor(&a["NORMAL"]).filter(|v| v.len() == count);
                let uv = g.accessor(&a["TEXCOORD_0"]).filter(|v| v.len() == count);
                let col = g.accessor(&a["COLOR_0"]).filter(|v| v.len() == count);
                all_n &= nor.is_some();
                all_t &= uv.is_some();
                any_c |= col.is_some();
                m.pos.extend(pos.iter().map(|v| [v[0], v[1], v[2]]));
                match nor {
                    Some(v) => m.nor.extend(v.iter().map(|v| [v[0], v[1], v[2]])),
                    None => m.nor.resize(m.pos.len(), [0.0, 1.0, 0.0]),
                }
                match uv {
                    Some(v) => m.uv.extend(v.iter().map(|v| [v[0], v[1]])),
                    None => m.uv.resize(m.pos.len(), [0.0; 2]),
                }
                match col {
                    Some(v) => m.col.extend(v),
                    None => m.col.resize(m.pos.len(), [1.0; 4]),
                }
                let idx = if p["indices"].is_null() { (0..count as u32).collect() } else { g.indices(&p["indices"]).ok_or_else(bad)? };
                let mat = p["material"].as_u64().map_or(plain, |m| m as usize) as u32;
                let mut tri = |a: u32, b: u32, c: u32| {
                    m.tris.push([a + base, b + base, c + base]);
                    m.mats.push(mat);
                };
                match mode {
                    4 => idx.chunks_exact(3).for_each(|t| tri(t[0], t[1], t[2])),
                    5 => idx.windows(3).enumerate().for_each(|(i, t)| if i % 2 == 0 { tri(t[0], t[1], t[2]) } else { tri(t[1], t[0], t[2]) }),
                    _ => idx.windows(2).skip(1).for_each(|t| tri(idx[0], t[0], t[1])),
                }
            }
            if !all_n {
                m.nor.clear();
            }
            if !all_t && m.uv.iter().all(|u| *u == [0.0; 2]) {
                m.uv.clear();
            }
            if !any_c {
                m.col.clear();
            }
            cache.insert(mi, m.finish());
        }
        s.push(&name, cache[&mi].clone(), plain, t);
    }
    Ok(s)
}

fn average(t: &crate::raster::Raster) -> [f32; 3] {
    let step = (t.width * t.height / 4096).max(1) * 4;
    let (mut a, mut n) = ([0f32; 3], 0f32);
    for p in t.px.chunks_exact(4).step_by(step / 4) {
        (0..3).for_each(|i| a[i] += f32::from(p[2 - i]) / 255.0);
        n += 1.0;
    }
    a.map(|v| v / n.max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_with_node_transform() {
        let mut b = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()));
        let j = format!(
            r#"{{"scenes":[{{"nodes":[0]}}],"nodes":[{{"translation":[0,0,2],"children":[1]}},{{"mesh":0,"scale":[2,2,2]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},{{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],"bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],"buffers":[{{"byteLength":42,"uri":"data:application/octet-stream;base64,{}"}}]}}"#,
            glib::base64_encode(&b)
        );
        let s = load(Path::new("/x/a.gltf"), j.as_bytes()).unwrap();
        assert_eq!((s.counts(), s.bounds()), ((3, 1), ([0.0, 0.0, 2.0], [2.0, 2.0, 2.0])));
    }
}

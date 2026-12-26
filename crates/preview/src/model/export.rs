//! Exportación de escenas: OBJ, STL, PLY, GLB y USDA.

use super::render::world;
use super::Scene;
use crate::{Error, Result};
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFormat {
    Usda,
    Glb,
    Obj,
    Stl,
    Ply,
}

impl ModelFormat {
    pub const ALL: [Self; 5] = [Self::Usda, Self::Glb, Self::Obj, Self::Stl, Self::Ply];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Usda => "usda",
            Self::Glb => "glb",
            Self::Obj => "obj",
            Self::Stl => "stl",
            Self::Ply => "ply",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Usda => "USD",
            Self::Glb => "glTF (GLB)",
            Self::Obj => "OBJ",
            Self::Stl => "STL",
            Self::Ply => "PLY",
        }
    }
}

pub fn write(s: &Scene, f: ModelFormat) -> Result<Vec<u8>> {
    if s.objects.is_empty() {
        return Err(Error::new("Solo se pueden exportar mallas"));
    }
    match f {
        ModelFormat::Usda => Ok(usda(s).into_bytes()),
        ModelFormat::Glb => glb(s),
        ModelFormat::Obj => Ok(obj(s).into_bytes()),
        ModelFormat::Stl => Ok(stl(s)),
        ModelFormat::Ply => Ok(ply(s)),
    }
}

fn stl(s: &Scene) -> Vec<u8> {
    let w = world(s);
    let mut o = vec![0u8; 80];
    o.extend((w.tris.len() as u32).to_le_bytes());
    for t in &w.tris {
        // Vuelta a «z» hacia arriba, como lo espera la impresión 3D.
        let p = t.map(|i| w.pos[i as usize]).map(|p| [p[0], -p[2], p[1]]);
        let n = super::unit(super::cross(super::sub(p[1], p[0]), super::sub(p[2], p[0])));
        [n, p[0], p[1], p[2]].iter().flatten().for_each(|v| o.extend(v.to_le_bytes()));
        o.extend([0, 0]);
    }
    o
}

fn ply(s: &Scene) -> Vec<u8> {
    let w = world(s);
    let mut o = format!(
        "ply\nformat binary_little_endian 1.0\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nproperty float nx\nproperty float ny\nproperty float nz\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n",
        w.pos.len(),
        w.tris.len()
    )
    .into_bytes();
    for (p, n) in w.pos.iter().zip(&w.nor) {
        p.iter().chain(n).for_each(|v| o.extend(v.to_le_bytes()));
    }
    for t in &w.tris {
        o.push(3);
        t.iter().for_each(|i| o.extend(i.to_le_bytes()));
    }
    o
}

fn obj(s: &Scene) -> String {
    let mut o = String::from("# Malus DE Vista Previa\n");
    let mut base = 1;
    for ob in &s.objects {
        let _ = writeln!(o, "o {}", ob.name.replace('\n', " "));
        for p in &ob.mesh.pos {
            let p = ob.transform.point(*p);
            let _ = writeln!(o, "v {} {} {}", p[0], p[1], p[2]);
        }
        for n in &ob.mesh.nor {
            let n = ob.transform.normal(*n);
            let _ = writeln!(o, "vn {} {} {}", n[0], n[1], n[2]);
        }
        for u in &ob.mesh.uv {
            let _ = writeln!(o, "vt {} {}", u[0], 1.0 - u[1]);
        }
        for t in &ob.mesh.tris {
            let c = t.map(|i| i as usize + base).map(|i| if ob.mesh.uv.is_empty() { format!("{i}//{i}") } else { format!("{i}/{i}/{i}") });
            let _ = writeln!(o, "f {}", c.join(" "));
        }
        base += ob.mesh.pos.len();
        // Los índices de textura cuentan aparte: si unos la llevan y otros no, se rellenan.
        if ob.mesh.uv.is_empty() && s.objects.iter().any(|x| !x.mesh.uv.is_empty()) {
            (0..ob.mesh.pos.len()).for_each(|_| o += "vt 0 0\n");
        }
    }
    o
}

fn usda(s: &Scene) -> String {
    let mut o = String::from("#usda 1.0\n(\n    defaultPrim = \"Escena\"\n    metersPerUnit = 1\n    upAxis = \"Y\"\n)\n\ndef Xform \"Escena\"\n{\n");
    let list = |v: &mut dyn Iterator<Item = String>| v.collect::<Vec<_>>().join(", ");
    for (i, ob) in s.objects.iter().enumerate() {
        let m = &ob.mesh;
        let used = m.mats.first().map_or(ob.material, |m| *m as usize);
        let c = s.materials.get(used).map_or([0.7; 4], |m| m.color);
        let t = ob.transform.0;
        // USD: vectores fila, así que va traspuesta.
        let rows: Vec<String> = (0..4).map(|c| format!("({}, {}, {}, {})", t[0][c], t[1][c], t[2][c], t[3][c])).collect();
        let _ = write!(
            o,
            "    def Mesh \"Objeto_{i}\"\n    {{\n        int[] faceVertexCounts = [{}]\n        int[] faceVertexIndices = [{}]\n        point3f[] points = [{}]\n        normal3f[] normals = [{}] (interpolation = \"vertex\")\n        color3f[] primvars:displayColor = [({}, {}, {})]\n        uniform token subdivisionScheme = \"none\"\n        matrix4d xformOp:transform = ({})\n        uniform token[] xformOpOrder = [\"xformOp:transform\"]\n    }}\n",
            list(&mut m.tris.iter().map(|_| "3".to_string())),
            list(&mut m.tris.iter().flatten().map(u32::to_string)),
            list(&mut m.pos.iter().map(|p| format!("({}, {}, {})", p[0], p[1], p[2]))),
            list(&mut m.nor.iter().map(|p| format!("({}, {}, {})", p[0], p[1], p[2]))),
            c[0],
            c[1],
            c[2],
            rows.join(", ")
        );
    }
    o + "}\n"
}

fn glb(s: &Scene) -> Result<Vec<u8>> {
    use serde_json::json;
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut acc) = (Vec::new(), Vec::new());
    let mut put = |bytes: &[u8], kind: u32, count: usize, ty: &str, extra: serde_json::Value| -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        bin.extend(bytes);
        let mut a = json!({"bufferView": views.len() - 1, "componentType": kind, "count": count, "type": ty});
        if let (Some(a), Some(e)) = (a.as_object_mut(), extra.as_object()) {
            a.extend(e.clone());
        }
        acc.push(a);
        acc.len() - 1
    };
    let (mut meshes, mut nodes) = (Vec::new(), Vec::new());
    for ob in &s.objects {
        let m = &ob.mesh;
        let f = |v: &mut dyn Iterator<Item = f32>| v.flat_map(f32::to_le_bytes).collect::<Vec<u8>>();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        m.pos.iter().for_each(|p| (0..3).for_each(|i| (lo[i], hi[i]) = (lo[i].min(p[i]), hi[i].max(p[i]))));
        let mut attrs = json!({
            "POSITION": put(&f(&mut m.pos.iter().flatten().copied()), 5126, m.pos.len(), "VEC3", json!({"min": lo, "max": hi})),
            "NORMAL": put(&f(&mut m.nor.iter().flatten().copied()), 5126, m.nor.len(), "VEC3", json!({})),
        });
        if !m.uv.is_empty() {
            attrs["TEXCOORD_0"] = json!(put(&f(&mut m.uv.iter().flatten().copied()), 5126, m.uv.len(), "VEC2", json!({})));
        }
        // Una parte por material.
        let mut by: std::collections::BTreeMap<u32, Vec<u8>> = Default::default();
        for (i, t) in m.tris.iter().enumerate() {
            by.entry(m.mats.get(i).copied().unwrap_or(ob.material as u32)).or_default().extend(t.iter().flat_map(|v| v.to_le_bytes()));
        }
        let prims: Vec<_> = by.iter().map(|(k, v)| json!({"attributes": attrs, "indices": put(v, 5125, v.len() / 4, "SCALAR", json!({})), "material": k})).collect();
        meshes.push(json!({"name": ob.name, "primitives": prims}));
        let t = ob.transform.0;
        let col: Vec<f32> = (0..4).flat_map(|c| (0..4).map(move |r| t[r][c])).collect();
        nodes.push(json!({"name": ob.name, "mesh": meshes.len() - 1, "matrix": col}));
    }
    let mut images = Vec::new();
    for t in &s.textures {
        let png = t.encode_png()?;
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": png.len()}));
        bin.extend(png);
        images.push(json!({"bufferView": views.len() - 1, "mimeType": "image/png"}));
    }
    let mats: Vec<_> = s
        .materials
        .iter()
        .map(|m| {
            let mut p = json!({"baseColorFactor": m.color, "metallicFactor": m.metallic, "roughnessFactor": m.roughness});
            if let Some(t) = m.texture {
                p["baseColorTexture"] = json!({"index": t});
            }
            json!({"name": m.name, "pbrMetallicRoughness": p, "emissiveFactor": m.emissive.map(|v| v.min(1.0)), "doubleSided": true})
        })
        .collect();
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let mut j = json!({
        "asset": {"version": "2.0", "generator": "Malus DE Vista Previa"}, "scene": 0,
        "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes, "meshes": meshes, "materials": mats, "accessors": acc, "bufferViews": views, "buffers": [{"byteLength": bin.len()}],
    });
    if !images.is_empty() {
        j["textures"] = (0..images.len()).map(|i| json!({"source": i})).collect();
        j["images"] = images.into();
    }
    let mut text = serde_json::to_vec(&j).map_err(Error::new)?;
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    let mut o = b"glTF".to_vec();
    o.extend(2u32.to_le_bytes());
    o.extend(((28 + text.len() + bin.len()) as u32).to_le_bytes());
    for (k, d) in [(b"JSON", &text), (b"BIN\0", &bin)] {
        o.extend((d.len() as u32).to_le_bytes());
        o.extend(k);
        o.extend(d);
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::super::{gltf, files, primitive, Mat4, Primitive};
    use super::*;
    use std::path::Path;

    #[test]
    fn every_format_opens_again_the_same_size() {
        let mut s = Scene::single("cubo", primitive(Primitive::Cube));
        s.push("bola", primitive(Primitive::Sphere), 0, Mat4::translate([0.0, 2.0, 0.0]));
        let (lo, hi) = s.bounds();
        let same = |b: Scene, what: &str| {
            let (l, h) = b.bounds();
            assert!((0..3).all(|i| (l[i] - lo[i]).abs() < 1e-3 && (h[i] - hi[i]).abs() < 1e-3), "{what}: {l:?} {h:?}");
            assert_eq!(b.counts().1, s.counts().1, "{what}");
        };
        let w = |f| write(&s, f).unwrap();
        same(files::stl(&w(ModelFormat::Stl)).unwrap(), "stl");
        same(files::ply(&w(ModelFormat::Ply), "ply").unwrap(), "ply");
        same(files::obj(Path::new("/x/a.obj"), &w(ModelFormat::Obj)).unwrap(), "obj");
        same(gltf::load(Path::new("/x/a.glb"), &w(ModelFormat::Glb)).unwrap(), "glb");
        let f = std::env::temp_dir().join(format!("malus-export-{}.usda", std::process::id()));
        std::fs::write(&f, w(ModelFormat::Usda)).unwrap();
        let u = super::super::usd::load(&f);
        std::fs::remove_file(&f).unwrap();
        same(u.unwrap().0, "usda");
    }
}

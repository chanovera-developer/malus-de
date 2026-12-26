//! USD, USDA, USDC y USDZ, sobre el crate `openusd`.

use super::{linear, Mat4, Material, Mesh, Primitive, Scene, Splat, V3};
use crate::{Error, Result};
use openusd::sdf;
use openusd::usd::{Prim, PrimPredicate, Stage, TimeCode};
use openusd::vt::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Valor por defecto del atributo o, si solo está animado, el del primer instante.
fn value(p: &Prim, name: &str) -> Option<Value> {
    let a = p.attribute(name);
    a.get::<Value>().ok().flatten().or_else(|| {
        let t = p.stage().start_time_code();
        a.get_at::<Value>(TimeCode::from(t)).ok().flatten()
    })
}

fn floats(v: Value) -> Vec<f32> {
    match v {
        Value::Float(f) => vec![f],
        Value::Double(f) => vec![f as f32],
        Value::Half(f) => vec![f.to_f32()],
        Value::Int(i) => vec![i as f32],
        Value::FloatVec(v) => v,
        Value::DoubleVec(v) => v.into_iter().map(|f| f as f32).collect(),
        Value::HalfVec(v) => v.into_iter().map(|f| f.to_f32()).collect(),
        Value::Vec3f(v) => vec![v.x, v.y, v.z],
        Value::Vec3d(v) => vec![v.x as f32, v.y as f32, v.z as f32],
        Value::Vec3h(v) => vec![v.x.to_f32(), v.y.to_f32(), v.z.to_f32()],
        Value::Vec4f(v) => vec![v.x, v.y, v.z, v.w],
        Value::Quatf(q) => vec![q.w, q.x, q.y, q.z],
        Value::Quatd(q) => vec![q.w as f32, q.x as f32, q.y as f32, q.z as f32],
        Value::Quath(q) => vec![q.w.to_f32(), q.x.to_f32(), q.y.to_f32(), q.z.to_f32()],
        Value::Matrix4d(m) => m.0.iter().map(|v| *v as f32).collect(),
        _ => Vec::new(),
    }
}

fn num(p: &Prim, name: &str, d: f32) -> f32 {
    value(p, name).map(floats).and_then(|v| v.first().copied()).unwrap_or(d)
}

fn vec3s(v: Value) -> Vec<V3> {
    match v {
        Value::Vec3fVec(v) => v.into_iter().map(|p| [p.x, p.y, p.z]).collect(),
        Value::Vec3dVec(v) => v.into_iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect(),
        Value::Vec3hVec(v) => v.into_iter().map(|p| [p.x.to_f32(), p.y.to_f32(), p.z.to_f32()]).collect(),
        Value::Vec3f(p) => vec![[p.x, p.y, p.z]],
        _ => Vec::new(),
    }
}

fn vec2s(v: Value) -> Vec<[f32; 2]> {
    match v {
        Value::Vec2fVec(v) => v.into_iter().map(|p| [p.x, p.y]).collect(),
        Value::Vec2dVec(v) => v.into_iter().map(|p| [p.x as f32, p.y as f32]).collect(),
        Value::Vec2hVec(v) => v.into_iter().map(|p| [p.x.to_f32(), p.y.to_f32()]).collect(),
        _ => Vec::new(),
    }
}

fn ints(v: Value) -> Vec<i32> {
    if let Value::IntVec(v) = v { v } else { Vec::new() }
}

fn token(p: &Prim, name: &str) -> String {
    match value(p, name) {
        Some(Value::Token(t)) => t.as_str().to_string(),
        Some(Value::String(s)) => s,
        _ => String::new(),
    }
}

fn kind(p: &Prim) -> String {
    p.type_name().ok().flatten().map(|t| t.as_str().to_string()).unwrap_or_default()
}

/// Transformación local. El segundo valor dice si olvida la de sus padres.
fn local(p: &Prim) -> (Mat4, bool) {
    let order: Vec<String> = match value(p, "xformOpOrder") {
        Some(Value::TokenVec(v)) => v.iter().map(|t| t.as_str().to_string()).collect(),
        _ => return (Mat4::ID, false),
    };
    let (mut m, mut reset) = (Mat4::ID, false);
    for op in order {
        if op == "!resetXformStack!" {
            (m, reset) = (Mat4::ID, true);
            continue;
        }
        let (name, inv) = op.strip_prefix("!invert!").map_or((op.as_str(), false), |n| (n, true));
        let Some(v) = value(p, name).map(floats) else { continue };
        let k = name.split(':').nth(1).unwrap_or("");
        let v3 = || if v.len() == 3 { [v[0], v[1], v[2]] } else { [v.first().copied().unwrap_or(0.0); 3] };
        let rot = |a: usize, deg: f32| Mat4::rotate([0, 1, 2].map(|i| f32::from(u8::from(i == a))), deg.to_radians());
        let one = v.first().copied().unwrap_or(0.0);
        let mut o = match k {
            "translate" => Mat4::translate(if inv { v3().map(|x| -x) } else { v3() }),
            "scale" => Mat4::scale(if inv { v3().map(|x| 1.0 / x) } else { v3() }),
            "rotateX" => rot(0, if inv { -one } else { one }),
            "rotateY" => rot(1, if inv { -one } else { one }),
            "rotateZ" => rot(2, if inv { -one } else { one }),
            "orient" if v.len() == 4 => {
                let s = if inv { -1.0 } else { 1.0 };
                Mat4::quat([v[1] * s, v[2] * s, v[3] * s, v[0]])
            }
            "transform" if v.len() == 16 && !inv => Mat4::columns(&v),
            _ if k.starts_with("rotate") && k.len() == 9 => {
                // rotateXYZ: primero X, luego Y, luego Z.
                let mut r = Mat4::ID;
                for c in k[6..].chars() {
                    let a = "XYZ".find(c).unwrap_or(0);
                    r = rot(a, v3()[a]).then(r);
                }
                r
            }
            _ => Mat4::ID,
        };
        if inv && k.starts_with("rotate") && k.len() == 9 {
            // La inversa de un giro es su traspuesta.
            let t = o.0;
            (0..3).for_each(|i| (0..3).for_each(|j| o.0[i][j] = t[j][i]));
        }
        m = m.then(o);
    }
    (m, reset)
}

struct Loader<'a> {
    stage: Stage,
    path: &'a Path,
    scene: Scene,
    materials: HashMap<String, usize>,
    textures: HashMap<String, Option<usize>>,
    zip: Option<Vec<u8>>,
}

impl Loader<'_> {
    fn texture(&mut self, file: &str) -> Option<usize> {
        if let Some(t) = self.textures.get(file) {
            return *t;
        }
        let img = match &self.zip {
            // Dentro del paquete: por su nombre, esté en la carpeta que esté.
            Some(z) => crate::zipread::Zip::open(z).ok().and_then(|z| {
                let want = file.rsplit(['[', '/']).next().unwrap_or(file).trim_end_matches(']').to_string();
                let clean = file.trim_start_matches("./");
                let n = z.names().find(|n| *n == clean).or_else(|| z.names().find(|n| n.rsplit('/').next() == Some(&want)))?.to_string();
                crate::raster::decode_bytes(&z.read(&n)?).ok()
            }),
            None => super::texture_file(self.path, file),
        };
        let t = img.map(|i| {
            self.scene.textures.push(Arc::new(i));
            self.scene.textures.len() - 1
        });
        self.textures.insert(file.into(), t);
        t
    }

    fn material(&mut self, path: &sdf::Path) -> usize {
        let key = path.to_string();
        if let Some(m) = self.materials.get(&key) {
            return *m;
        }
        let mut out = Material { name: path.name().unwrap_or_default().to_string(), ..Material::default() };
        if let Ok(p) = self.stage.prim(path.clone()) {
            let shaders: Vec<Prim> = p.filtered_descendants(PrimPredicate::DEFAULT_PROXIES).map(|r| r.flatten().collect()).unwrap_or_default();
            if let Some(s) = shaders.iter().find(|s| token(s, "info:id") == "UsdPreviewSurface") {
                let c = value(s, "inputs:diffuseColor").map(floats).filter(|c| c.len() >= 3).unwrap_or_else(|| vec![0.18; 3]);
                out.color = [c[0], c[1], c[2], num(s, "inputs:opacity", 1.0)];
                out.metallic = num(s, "inputs:metallic", 0.0);
                out.roughness = num(s, "inputs:roughness", 0.5).clamp(0.03, 1.0);
                let e = value(s, "inputs:emissiveColor").map(floats).unwrap_or_default();
                if e.len() >= 3 && !s.attribute("inputs:emissiveColor").has_authored_connections().unwrap_or(false) {
                    out.emissive = [e[0], e[1], e[2]];
                }
                let link = s.attribute("inputs:diffuseColor").connections().unwrap_or_default();
                if let Some(t) = link.first().and_then(|c| self.stage.prim(c.prim_path()).ok()) {
                    if let Some(Value::AssetPath(f)) = value(&t, "inputs:file") {
                        if let Some(i) = self.texture(f.authored_path.trim()) {
                            out.texture = Some(i);
                            out.color = [1.0, 1.0, 1.0, out.color[3]];
                        }
                    }
                }
                // Un número que viene de una textura no dice nada aquí: valores neutros.
                if s.attribute("inputs:metallic").has_authored_connections().unwrap_or(false) {
                    out.metallic = 0.0;
                }
            }
        }
        self.scene.materials.push(out);
        let i = self.scene.materials.len() - 1;
        self.materials.insert(key, i);
        i
    }

    fn mesh(&mut self, p: &Prim) -> Option<Mesh> {
        let pos = value(p, "points").map(vec3s)?;
        let counts = value(p, "faceVertexCounts").map(ints)?;
        let idx = value(p, "faceVertexIndices").map(ints)?;
        let left = token(p, "orientation") == "leftHanded";
        let holes: std::collections::HashSet<i32> = value(p, "holeIndices").map(ints).unwrap_or_default().into_iter().collect();
        // Atributos por vértice, por esquina o por cara.
        let nor = value(p, "normals").or_else(|| value(p, "primvars:normals")).map(vec3s).unwrap_or_default();
        let (st, st_idx) = ["primvars:st", "primvars:UVMap", "primvars:st0", "primvars:map1"]
            .iter()
            .find_map(|n| Some((vec2s(value(p, n)?), value(p, &format!("{n}:indices")).map(ints).unwrap_or_default())))
            .unwrap_or_default();
        let col = value(p, "primvars:displayColor").map(vec3s).unwrap_or_default();
        let col_idx = value(p, "primvars:displayColor:indices").map(ints).unwrap_or_default();
        let corners = idx.len();
        let at = |v: usize, corner: usize, face: usize, len: usize, map: &[i32]| -> Option<usize> {
            let n = if map.is_empty() { len } else { map.len() };
            let k = if n == corners { corner } else if n == pos.len() { v } else if n == counts.len() { face } else { 0 };
            let k = if map.is_empty() { k } else { usize::try_from(*map.get(k)?).ok()? };
            (k < len).then_some(k)
        };
        let mut subset = vec![None; counts.len()];
        for c in p.children().unwrap_or_default() {
            if kind(&c) == "GeomSubset" {
                if let Some(m) = bound(&c) {
                    let m = self.material(&m) as u32;
                    for f in value(&c, "indices").map(ints).unwrap_or_default() {
                        if let Some(s) = usize::try_from(f).ok().and_then(|f| subset.get_mut(f)) {
                            *s = Some(m);
                        }
                    }
                }
            }
        }
        let mixed = subset.iter().any(Option::is_some);
        let own = if mixed { bound(p).map(|m| self.material(&m) as u32).unwrap_or(0) } else { 0 };
        let mut m = Mesh::default();
        let mut c = 0;
        for (f, &n) in counts.iter().enumerate() {
            let n = n.max(0) as usize;
            let Some(face) = idx.get(c..c + n) else { break };
            if !holes.contains(&(f as i32)) {
                let base = m.pos.len() as u32;
                for (k, &v) in face.iter().enumerate() {
                    let v = usize::try_from(v).ok()?;
                    m.pos.push(*pos.get(v)?);
                    if !nor.is_empty() {
                        m.nor.push(at(v, c + k, f, nor.len(), &[]).map_or([0.0, 1.0, 0.0], |i| nor[i]));
                    }
                    if !st.is_empty() {
                        m.uv.push(at(v, c + k, f, st.len(), &st_idx).map_or([0.0; 2], |i| [st[i][0], 1.0 - st[i][1]]));
                    }
                    if !col.is_empty() {
                        m.col.push(at(v, c + k, f, col.len(), &col_idx).map_or([1.0; 4], |i| [col[i][0], col[i][1], col[i][2], 1.0]));
                    }
                }
                let mut ids: Vec<u32> = (0..n as u32).map(|k| base + k).collect();
                if left {
                    ids.reverse();
                }
                m.polygon(&ids, mixed.then(|| subset[f].unwrap_or(own)));
            }
            c += n;
        }
        Some(m)
    }

    fn walk(&mut self, p: &Prim, parent: Mat4, inherited: usize, depth: usize) {
        if depth > 200 || token(p, "visibility") == "invisible" || matches!(token(p, "purpose").as_str(), "guide" | "proxy") {
            return;
        }
        let (l, reset) = local(p);
        let t = if reset { l } else { parent.then(l) };
        let mat = bound(p).map_or(inherited, |m| self.material(&m));
        let name = p.path().name().unwrap_or_default().to_string();
        let k = kind(p);
        let axis = |m: Mat4| match token(p, "axis").as_str() {
            "X" => m.then(Mat4::rotate([0.0, 0.0, 1.0], -std::f32::consts::FRAC_PI_2)),
            "Y" => m,
            // El eje de fábrica es Z.
            _ => m.then(Mat4::rotate([1.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2)),
        };
        let shape = |s: &mut Scene, q: Primitive, m: Mat4| {
            let mut mesh = super::primitive(q);
            if let Some(c) = value(p, "primvars:displayColor").map(vec3s).and_then(|c| c.first().copied()) {
                mesh.col = vec![[c[0], c[1], c[2], 1.0]; mesh.pos.len()];
            }
            s.push(&name, mesh, mat, m);
        };
        let (r, h) = (num(p, "radius", 1.0), num(p, "height", 2.0));
        match k.as_str() {
            "Mesh" => {
                if let Some(m) = self.mesh(p) {
                    // Con color propio, el material neutro no lo tiñe.
                    if !m.col.is_empty() && mat == 0 {
                        self.scene.push(&name, m, 1, t);
                    } else {
                        let mut m = m;
                        if mat != 0 {
                            m.col.clear();
                        }
                        self.scene.push(&name, m, mat, t);
                    }
                }
            }
            "Sphere" => shape(&mut self.scene, Primitive::Sphere, t.then(Mat4::scale([r * 2.0; 3]))),
            "Cube" => shape(&mut self.scene, Primitive::Cube, t.then(Mat4::scale([num(p, "size", 2.0); 3]))),
            "Cylinder" => shape(&mut self.scene, Primitive::Cylinder, axis(t).then(Mat4::scale([r * 2.0, h, r * 2.0]))),
            "Cone" => shape(&mut self.scene, Primitive::Cone, axis(t).then(Mat4::scale([r * 2.0, h, r * 2.0]))),
            "Capsule" => {
                let (r, h) = (num(p, "radius", 0.5), num(p, "height", 1.0));
                shape(&mut self.scene, Primitive::Capsule, axis(t).then(Mat4::scale([r * 4.0, h * 0.5 + r * 2.0, r * 4.0]).then(Mat4::ID)));
            }
            "Plane" => shape(&mut self.scene, Primitive::Plane, axis(t).then(Mat4::scale([num(p, "width", 2.0), 1.0, num(p, "length", 2.0)]))),
            "Points" => {
                let pos = value(p, "points").map(vec3s).unwrap_or_default();
                let w = value(p, "widths").map(floats).unwrap_or_default();
                let c = value(p, "primvars:displayColor").map(vec3s).unwrap_or_default();
                let mut v = (*self.scene.splats).clone();
                for (i, q) in pos.iter().enumerate() {
                    let r = w.get(i).or(w.first()).copied().unwrap_or(0.01) * 0.3;
                    let c = c.get(i).or(c.first()).copied().unwrap_or([0.18; 3]).map(|x| x.powf(1.0 / 2.2));
                    v.push(Splat { pos: t.point(*q), cov: [r * r, 0.0, 0.0, r * r, 0.0, r * r], color: c, alpha: 0.95 });
                }
                self.scene.splats = Arc::new(v);
            }
            _ => {}
        }
        for c in p.filtered_children(PrimPredicate::DEFAULT_PROXIES).unwrap_or_default() {
            self.walk(&c, t, mat, depth + 1);
        }
    }
}

fn bound(p: &Prim) -> Option<sdf::Path> {
    ["material:binding", "material:binding:preview", "material:binding:full"].iter().find_map(|n| p.relationship(*n).targets().ok()?.into_iter().next())
}

/// La escena, ya en metros, y los metros que medía cada unidad del archivo.
pub fn load(path: &Path) -> Result<(Scene, f32)> {
    let abs = std::path::absolute(path).map_err(Error::new)?;
    let stage = Stage::open(&abs.to_string_lossy()).map_err(Error::new)?;
    let meta = |k: &str| stage.stage_metadata(k).ok().flatten();
    let unit = meta("metersPerUnit").map(floats).and_then(|v| v.first().copied()).unwrap_or(0.01);
    let z_up = matches!(meta("upAxis"), Some(Value::Token(t)) if t.as_str() == "Z");
    let zip = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("usdz")).then(|| std::fs::read(path).ok()).flatten();
    let root = stage.prim(sdf::Path::abs_root()).map_err(Error::new)?;
    let grey = Material { color: [linear(0.7), linear(0.7), linear(0.72), 1.0], ..Material::default() };
    let white = Material { color: [1.0; 4], ..Material::default() };
    let mut l = Loader { stage, path: &abs, scene: Scene { materials: vec![grey, white], ..Scene::default() }, materials: HashMap::new(), textures: HashMap::new(), zip };
    for p in root.filtered_children(PrimPredicate::DEFAULT_PROXIES).map_err(Error::new)? {
        l.walk(&p, Mat4::ID, 0, 0);
    }
    let mut s = l.scene;
    if z_up {
        s.z_up();
    }
    if (unit - 1.0).abs() > 1e-6 {
        s.apply(Mat4::scale([unit; 3]));
    }
    Ok((s, unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usda_mesh_material_and_transform() {
        let dir = std::env::temp_dir().join(format!("malus-usd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.usda");
        std::fs::write(
            &f,
            r#"#usda 1.0
(
    metersPerUnit = 1
    upAxis = "Y"
)
def Xform "Raiz" {
    double3 xformOp:translate = (0, 0, 3)
    uniform token[] xformOpOrder = ["xformOp:translate"]
    def Mesh "Cara" (prepend apiSchemas = ["MaterialBindingAPI"]) {
        rel material:binding = </Raiz/Rojo>
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0)]
    }
    def Sphere "Bola" { double radius = 0.5 }
    def Material "Rojo" {
        def Shader "S" {
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (1, 0, 0)
        }
    }
}
"#,
        )
        .unwrap();
        let (s, u) = load(&f).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((u, s.objects.len()), (1.0, 2));
        let cara = s.objects.iter().find(|o| o.name == "Cara").unwrap();
        assert_eq!(cara.transform.point([0.0; 3]), [0.0, 0.0, 3.0]);
        assert_eq!(s.materials[cara.material].color, [1.0, 0.0, 0.0, 1.0]);
    }
}

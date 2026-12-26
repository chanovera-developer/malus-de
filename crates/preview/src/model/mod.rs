//! Modelos 3D: escena común, cargadores, dibujo por software y exportación.
//!
//! Todo se pasa a metros aparte y con la «y» hacia arriba; cada formato dice cómo venía.

pub mod alembic;
pub mod export;
pub mod files;
pub mod gltf;
pub mod render;
pub mod trace;
pub mod usd;
pub mod volume;

use crate::raster::Raster;
use crate::settings::Engine;
use crate::{Error, Result};
use std::path::Path;
use std::sync::Arc;

pub use render::{linear, render};

pub type V3 = [f32; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn had(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn unit(a: V3) -> V3 {
    let l = len(a);
    if l > 1e-20 { mul(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}
pub fn mix(a: V3, b: V3, t: f32) -> V3 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Matriz por filas; los puntos son columnas (`p' = M·p`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Mat4 {
    pub const ID: Self = Self([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);

    pub fn translate(t: V3) -> Self {
        let mut m = Self::ID;
        (0..3).for_each(|i| m.0[i][3] = t[i]);
        m
    }

    pub fn scale(s: V3) -> Self {
        let mut m = Self::ID;
        (0..3).for_each(|i| m.0[i][i] = s[i]);
        m
    }

    /// Giro de `angle` radianes en torno a `axis`.
    pub fn rotate(axis: V3, angle: f32) -> Self {
        let [x, y, z] = unit(axis);
        let (s, c) = angle.sin_cos();
        let t = 1.0 - c;
        Self([
            [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// Cuaternión (x, y, z, w).
    pub fn quat(q: [f32; 4]) -> Self {
        let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt().max(1e-12);
        let [x, y, z, w] = q.map(|v| v / n);
        Self([
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - w * z), 2.0 * (x * z + w * y), 0.0],
            [2.0 * (x * y + w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - w * x), 0.0],
            [2.0 * (x * z - w * y), 2.0 * (y * z + w * x), 1.0 - 2.0 * (x * x + y * y), 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// Dieciséis números por columnas (glTF) o por filas con vectores fila (USD, Alembic).
    pub fn columns(m: &[f32]) -> Self {
        let mut o = Self::ID;
        for r in 0..4 {
            for c in 0..4 {
                o.0[r][c] = m.get(c * 4 + r).copied().unwrap_or(0.0);
            }
        }
        o
    }

    pub fn then(self, inner: Self) -> Self {
        let mut o = [[0.0; 4]; 4];
        for (r, row) in o.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = (0..4).map(|k| self.0[r][k] * inner.0[k][c]).sum();
            }
        }
        Self(o)
    }

    pub fn point(&self, p: V3) -> V3 {
        let m = &self.0;
        [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
    }

    pub fn vector(&self, p: V3) -> V3 {
        let m = &self.0;
        [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2])
    }

    /// Normales: con la matriz de cofactores, que aguanta escalas desiguales.
    pub fn normal(&self, n: V3) -> V3 {
        let r = |i: usize| [self.0[i][0], self.0[i][1], self.0[i][2]];
        let (a, b, c) = (r(0), r(1), r(2));
        unit([dot(cross(b, c), n), dot(cross(c, a), n), dot(cross(a, b), n)])
    }

    pub fn determinant(&self) -> f32 {
        let r = |i: usize| [self.0[i][0], self.0[i][1], self.0[i][2]];
        dot(r(0), cross(r(1), r(2)))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub pos: Vec<V3>,
    pub nor: Vec<V3>,
    pub uv: Vec<[f32; 2]>,
    pub col: Vec<[f32; 4]>,
    pub tris: Vec<[u32; 3]>,
    /// Material de cada triángulo si la malla mezcla varios; vacío, el del objeto.
    pub mats: Vec<u32>,
}

impl Mesh {
    /// Quita triángulos rotos y calcula las normales que falten (suaves por debajo de 40°).
    pub fn finish(mut self) -> Self {
        let n = self.pos.len() as u32;
        let ok: Vec<bool> = self.tris.iter().map(|t| t.iter().all(|&i| i < n)).collect();
        if ok.contains(&false) {
            if self.mats.len() == self.tris.len() {
                let mut k = ok.iter();
                self.mats.retain(|_| *k.next().unwrap_or(&false));
            }
            self.tris.retain(|t| t.iter().all(|&i| i < n));
        }
        if self.uv.len() != self.pos.len() {
            self.uv.clear();
        }
        if self.col.len() != self.pos.len() {
            self.col.clear();
        }
        if self.nor.len() != self.pos.len() {
            self.smooth(40.0);
        }
        self
    }

    fn face_normal(&self, t: &[u32; 3]) -> V3 {
        let [a, b, c] = t.map(|i| self.pos[i as usize]);
        cross(sub(b, a), sub(c, a))
    }

    fn smooth(&mut self, degrees: f32) {
        let limit = degrees.to_radians().cos();
        let faces: Vec<V3> = self.tris.iter().map(|t| self.face_normal(t)).collect();
        let units: Vec<V3> = faces.iter().map(|f| unit(*f)).collect();
        // Vértices en el mismo sitio (los STL los repiten todos).
        let mut at: std::collections::HashMap<[u32; 3], Vec<u32>> = std::collections::HashMap::new();
        for (f, t) in self.tris.iter().enumerate() {
            for &v in t {
                at.entry(self.pos[v as usize].map(|x| (x + 0.0).to_bits())).or_default().push(f as u32);
            }
        }
        let mut out = Self::default();
        let mut made: std::collections::HashMap<(u32, [i32; 3]), u32> = std::collections::HashMap::new();
        for (f, t) in self.tris.iter().enumerate() {
            let mut tri = [0u32; 3];
            for (k, &v) in t.iter().enumerate() {
                let p = self.pos[v as usize];
                let mut n = [0.0; 3];
                for &g in at[&p.map(|x| (x + 0.0).to_bits())].iter().take(64) {
                    if dot(units[g as usize], units[f]) >= limit {
                        n = add(n, faces[g as usize]);
                    }
                }
                let n = unit(n);
                let key = (v, n.map(|x| (x * 200.0) as i32));
                tri[k] = *made.entry(key).or_insert_with(|| {
                    out.pos.push(p);
                    out.nor.push(n);
                    if let Some(u) = self.uv.get(v as usize) {
                        out.uv.push(*u);
                    }
                    if let Some(c) = self.col.get(v as usize) {
                        out.col.push(*c);
                    }
                    out.pos.len() as u32 - 1
                });
            }
            out.tris.push(tri);
        }
        out.mats = std::mem::take(&mut self.mats);
        *self = out;
    }

    /// Añade una cara de cualquier número de lados, en abanico.
    pub fn polygon(&mut self, idx: &[u32], mat: Option<u32>) {
        for k in 1..idx.len().saturating_sub(1) {
            self.tris.push([idx[0], idx[k], idx[k + 1]]);
            if let Some(m) = mat {
                self.mats.push(m);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Material {
    pub name: String,
    pub color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: V3,
    pub texture: Option<usize>,
}

impl Default for Material {
    fn default() -> Self {
        Self { name: String::new(), color: [0.72, 0.73, 0.75, 1.0], metallic: 0.0, roughness: 0.5, emissive: [0.0; 3], texture: None }
    }
}

#[derive(Debug, Clone)]
pub struct Object {
    pub id: u64,
    pub name: String,
    pub mesh: Arc<Mesh>,
    pub material: usize,
    pub transform: Mat4,
}

/// Mancha gaussiana: centro, covarianza (xx, xy, xz, yy, yz, zz), color y opacidad.
#[derive(Debug, Clone, Copy)]
pub struct Splat {
    pub pos: V3,
    pub cov: [f32; 6],
    pub color: V3,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightKind {
    Distant,
    Sphere,
    Rect,
    Cylinder,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub id: u64,
    pub kind: LightKind,
    pub pos: V3,
    pub color: V3,
    pub power: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub objects: Vec<Object>,
    pub materials: Vec<Material>,
    pub textures: Vec<Arc<Raster>>,
    pub splats: Arc<Vec<Splat>>,
    pub lights: Vec<Light>,
    /// Lo que enseña el inspector.
    pub info: Vec<(String, String)>,
}

impl Scene {
    pub fn single(name: &str, mesh: Mesh) -> Self {
        let mut s = Self { materials: vec![Material::default()], ..Self::default() };
        s.push(name, mesh, 0, Mat4::ID);
        s
    }

    pub fn push(&mut self, name: &str, mesh: Mesh, material: usize, transform: Mat4) {
        let mesh = mesh.finish();
        if !mesh.tris.is_empty() {
            self.objects.push(Object { id: crate::annot::next_id(), name: name.into(), mesh: Arc::new(mesh), material, transform });
        }
    }

    /// Aplica `m` por fuera a todo (ejes y unidades del archivo).
    pub fn apply(&mut self, m: Mat4) {
        self.objects.iter_mut().for_each(|o| o.transform = m.then(o.transform));
        if !self.splats.is_empty() {
            let s = Arc::make_mut(&mut self.splats);
            for p in s {
                p.pos = m.point(p.pos);
                let c = p.cov;
                let c = [[c[0], c[1], c[2]], [c[1], c[3], c[4]], [c[2], c[4], c[5]]];
                // M·C·Mᵀ
                let mc: [V3; 3] = [0, 1, 2].map(|i| [0, 1, 2].map(|j| (0..3).map(|k| m.0[i][k] * c[k][j]).sum()));
                let r = |i: usize, j: usize| (0..3).map(|k| mc[i][k] * m.0[j][k]).sum::<f32>();
                p.cov = [r(0, 0), r(0, 1), r(0, 2), r(1, 1), r(1, 2), r(2, 2)];
            }
        }
    }

    /// Eje «z» hacia arriba → «y» hacia arriba.
    pub fn z_up(&mut self) {
        self.apply(Mat4::rotate([1.0, 0.0, 0.0], -std::f32::consts::FRAC_PI_2));
    }

    pub fn bounds(&self) -> (V3, V3) {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut take = |p: V3| {
            if p.iter().all(|v| v.is_finite()) {
                (0..3).for_each(|i| {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                });
            }
        };
        for o in &self.objects {
            o.mesh.pos.iter().for_each(|p| take(o.transform.point(*p)));
        }
        // Las manchas sueltas muy lejanas no deben alejar la cámara: del 1 al 99 %.
        if !self.splats.is_empty() {
            for i in 0..3 {
                let mut v: Vec<f32> = self.splats.iter().step_by((self.splats.len() / 20_000).max(1)).map(|s| s.pos[i]).collect();
                v.sort_by(f32::total_cmp);
                let n = v.len();
                lo[i] = lo[i].min(v[n / 100]);
                hi[i] = hi[i].max(v[n - 1 - n / 100]);
            }
        }
        if lo[0] > hi[0] { ([-0.5; 3], [0.5; 3]) } else { (lo, hi) }
    }

    pub fn counts(&self) -> (usize, usize) {
        self.objects.iter().fold((0, 0), |a, o| (a.0 + o.mesh.pos.len(), a.1 + o.mesh.tris.len()))
    }

    /// Materiales que lleva algún objeto; el de por defecto no cuenta si nadie lo usa.
    pub fn used_materials(&self) -> usize {
        let mut used = std::collections::BTreeSet::new();
        for o in &self.objects {
            if o.mesh.mats.is_empty() {
                used.insert(o.material);
            } else {
                used.extend(o.mesh.mats.iter().map(|&m| m as usize));
            }
        }
        used.len()
    }

    pub fn is_empty(&self) -> bool {
        self.objects.is_empty() && self.splats.is_empty()
    }

    fn describe(&mut self, unit_m: Option<f32>) {
        let (v, t) = self.counts();
        let (lo, hi) = self.bounds();
        let s = sub(hi, lo);
        let mut i = vec![("objects".to_string(), self.objects.len().to_string()), ("vertices".into(), v.to_string()), ("triangles".into(), t.to_string())];
        if !self.splats.is_empty() {
            i.push(("splats".into(), self.splats.len().to_string()));
        }
        i.push(("materials".into(), self.materials.len().to_string()));
        i.push(("textures".into(), self.textures.len().to_string()));
        i.push(("size".into(), format!("{:.3} × {:.3} × {:.3}", s[0], s[1], s[2])));
        if let Some(u) = unit_m {
            i.push(("unit".into(), format!("{u} m")));
        }
        self.info.splice(0..0, i);
    }
}

/// Luz y fondo alrededor del modelo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Env {
    #[default]
    Studio,
    Cloudy,
    Sunny,
    Dusk,
    Night,
    CityNight,
    Office,
}

impl Env {
    pub const ALL: [Self; 7] = [Self::Studio, Self::Cloudy, Self::Sunny, Self::Dusk, Self::Night, Self::CityNight, Self::Office];
}

/// Desde dónde y cómo se mira.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub target: V3,
    pub distance: f32,
    /// Radianes.
    pub yaw: f32,
    pub pitch: f32,
    /// Campo vertical, en radianes.
    pub fov: f32,
    pub env: Env,
    pub engine: Engine,
    pub double_sided: bool,
    pub background: bool,
    /// Objeto elegido, que se dibuja con contorno.
    pub selected: u64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            target: [0.0; 3],
            distance: 3.0,
            yaw: 0.6,
            pitch: 0.35,
            fov: 0.61,
            env: Env::Studio,
            engine: Engine::Standard,
            double_sided: true,
            background: true,
            selected: 0,
        }
    }
}

impl View {
    pub fn fit(scene: &Scene) -> Self {
        let mut v = Self::default();
        v.frame(scene);
        v
    }

    /// Encuadra la escena sin cambiar el ángulo.
    pub fn frame(&mut self, scene: &Scene) {
        let (lo, hi) = scene.bounds();
        self.target = mul(add(lo, hi), 0.5);
        let r = (len(sub(hi, lo)) * 0.5).max(1e-4);
        self.distance = r / (self.fov * 0.5).sin() * 1.02;
    }

    /// Ejes de la cámara: derecha, arriba y hacia atrás (de lo mirado a la cámara).
    pub fn axes(&self) -> (V3, V3, V3) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let back = [sy * cp, sp, cy * cp];
        let right = [cy, 0.0, -sy];
        (right, cross(back, right), back)
    }

    pub fn eye(&self) -> V3 {
        add(self.target, mul(self.axes().2, self.distance))
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx;
        self.pitch = (self.pitch + dy).clamp(-1.55, 1.55);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        let (r, u, _) = self.axes();
        let k = self.distance * (self.fov * 0.5).tan() * 2.0;
        self.target = add(self.target, add(mul(r, -dx * k), mul(u, dy * k)));
    }

    pub fn zoom(&mut self, k: f32) {
        self.distance = (self.distance / k).clamp(1e-5, 1e7);
    }
}

/// Figuras que se pueden añadir a una escena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    Capsule,
    Cone,
    Cube,
    Cylinder,
    Plane,
    Sphere,
}

/// Perfil de revolución en torno a «y»: pares (radio, altura) de abajo arriba.
fn lathe(profile: &[(f32, f32)], seg: usize) -> Mesh {
    let mut m = Mesh::default();
    for (i, w) in profile.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let base = m.pos.len() as u32;
        for s in 0..=seg {
            let t = std::f32::consts::TAU * s as f32 / seg as f32;
            let (sn, cs) = t.sin_cos();
            m.pos.push([a.0 * sn, a.1, a.0 * cs]);
            m.pos.push([b.0 * sn, b.1, b.0 * cs]);
            let u = s as f32 / seg as f32;
            let n = (profile.len() - 1) as f32;
            m.uv.push([u, 1.0 - i as f32 / n]);
            m.uv.push([u, 1.0 - (i + 1) as f32 / n]);
        }
        for s in 0..seg as u32 {
            let k = base + s * 2;
            if a.0 > 0.0 {
                m.tris.push([k, k + 2, k + 1]);
            }
            if b.0 > 0.0 {
                m.tris.push([k + 1, k + 2, k + 3]);
            }
        }
    }
    m
}

pub fn primitive(p: Primitive) -> Mesh {
    let arc = |cy: f32, r: f32, from: f32, to: f32, n: usize| -> Vec<(f32, f32)> {
        (0..=n)
            .map(|i| {
                let t = (from + (to - from) * i as f32 / n as f32).to_radians();
                ((r * t.cos()).max(0.0), cy + r * t.sin())
            })
            .map(|(x, y)| (if x < 1e-5 { 0.0 } else { x }, y))
            .collect()
    };
    match p {
        Primitive::Sphere => lathe(&arc(0.0, 0.5, -90.0, 90.0, 24), 48).finish(),
        Primitive::Cylinder => lathe(&[(0.0, -0.5), (0.5, -0.5), (0.5, 0.5), (0.0, 0.5)], 48).finish(),
        Primitive::Cone => lathe(&[(0.0, -0.5), (0.5, -0.5), (0.0, 0.5)], 48).finish(),
        Primitive::Capsule => {
            let mut v = arc(-0.25, 0.25, -90.0, 0.0, 12);
            v.extend(arc(0.25, 0.25, 0.0, 90.0, 12));
            lathe(&v, 40).finish()
        }
        Primitive::Plane => Mesh {
            pos: vec![[-0.5, 0.0, 0.5], [0.5, 0.0, 0.5], [0.5, 0.0, -0.5], [-0.5, 0.0, -0.5]],
            uv: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            tris: vec![[0, 1, 2], [0, 2, 3]],
            ..Mesh::default()
        }
        .finish(),
        Primitive::Cube => {
            let mut m = Mesh::default();
            for axis in 0..3 {
                for side in [-1.0f32, 1.0] {
                    let base = m.pos.len() as u32;
                    for (u, v) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                        let mut p = [0.0; 3];
                        p[axis] = side * 0.5;
                        p[(axis + 1) % 3] = u * side;
                        p[(axis + 2) % 3] = v;
                        m.pos.push(p);
                        m.uv.push([u + 0.5, 0.5 - v]);
                    }
                    m.polygon(&[base, base + 1, base + 2, base + 3], None);
                }
            }
            m.finish()
        }
    }
}

pub fn load(path: &Path) -> Result<Scene> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let read = || std::fs::read(path).map_err(Error::new);
    // Los lectores ajenos pueden entrar en pánico con un archivo roto: que no caiga la app.
    let guarded = |f: &dyn Fn() -> Result<Scene>| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(Error::new("El modelo está dañado")))
    };
    let mut unit_m = None;
    let mut s = match ext.as_str() {
        "stl" => files::stl(&read()?)?,
        "obj" => files::obj(path, &read()?)?,
        "ply" | "splat" => files::ply(&read()?, &ext)?,
        "dae" => files::dae(path, &read()?)?,
        "gltf" | "glb" => gltf::load(path, &read()?)?,
        "abc" => alembic::load(&read()?)?,
        "mtlx" => files::materialx(path, &read()?)?,
        "vdb" => guarded(&|| volume::load(path))?,
        _ => {
            let (s, u) = {
                let unit = std::cell::Cell::new(1.0);
                let s = guarded(&|| {
                    let (s, u) = usd::load(path)?;
                    unit.set(u);
                    Ok(s)
                })?;
                (s, unit.get())
            };
            unit_m = Some(u);
            s
        }
    };
    if s.is_empty() {
        return Err(Error::new("El modelo no tiene geometría"));
    }
    if s.materials.is_empty() {
        s.materials.push(Material::default());
    }
    s.describe(unit_m);
    Ok(s)
}

/// Imagen de textura junto al modelo; nunca fuera de su carpeta ni de la red.
pub(crate) fn texture_file(model: &Path, name: &str) -> Option<Raster> {
    let dir = model.parent()?.canonicalize().ok()?;
    let name = name.replace('\\', "/");
    let name = glib::Uri::unescape_string(&name, None).map_or(name.clone(), |s| s.to_string());
    let p = [dir.join(&name), dir.join(name.rsplit('/').next()?)].into_iter().find_map(|p| p.canonicalize().ok().filter(|p| p.starts_with(&dir) && p.is_file()))?;
    let data = std::fs::read(&p).ok()?;
    crate::raster::decode_bytes(&data).ok().or_else(|| crate::raster::ffmpeg_decode(&p, &[]).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_face_outwards_and_fit_in_a_unit_box() {
        for p in [Primitive::Capsule, Primitive::Cone, Primitive::Cube, Primitive::Cylinder, Primitive::Sphere] {
            let m = primitive(p);
            let out = m.tris.iter().filter(|t| {
                let c = mul(t.iter().fold([0.0; 3], |a, &i| add(a, m.pos[i as usize])), 1.0 / 3.0);
                dot(m.face_normal(t), c) > 0.0
            });
            assert_eq!(out.count(), m.tris.len(), "{p:?}");
            let (lo, hi) = Scene::single("x", m).bounds();
            assert!((0..3).all(|i| lo[i] >= -0.5001 && hi[i] <= 0.5001), "{p:?}");
        }
    }

    #[test]
    fn matrices_compose_and_keep_normals() {
        let m = Mat4::translate([1.0, 2.0, 3.0]).then(Mat4::rotate([0.0, 0.0, 1.0], std::f32::consts::FRAC_PI_2)).then(Mat4::scale([2.0, 1.0, 1.0]));
        let p = m.point([1.0, 0.0, 0.0]);
        assert!(len(sub(p, [1.0, 4.0, 3.0])) < 1e-5);
        assert!(len(sub(m.normal([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0])) < 1e-5);
        let q = Mat4::quat([0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2]);
        assert!(len(sub(q.point([1.0, 0.0, 0.0]), [0.0, 1.0, 0.0])) < 1e-5);
    }
}

//! Alembic en contenedor Ogawa: mallas y transformaciones, en su primer fotograma.
//!
//! El contenedor antiguo (HDF5) no se lee.

use super::{Mat4, Mesh, Scene, V3};
use crate::{Error, Result};

fn bad() -> Error {
    Error::new("El archivo Alembic está dañado")
}

/// Un hijo de un grupo: otro grupo o datos.
#[derive(Clone, Copy)]
enum Ref {
    Group(usize),
    Data(usize),
    Empty,
}

struct File<'a>(&'a [u8]);

impl<'a> File<'a> {
    fn u64(&self, at: usize) -> Option<u64> {
        self.0.get(at..at.checked_add(8)?).map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
    }

    fn group(&self, at: usize) -> Vec<Ref> {
        let n = self.u64(at).unwrap_or(0) as usize;
        if n > self.0.len() / 8 {
            return Vec::new();
        }
        (0..n)
            .map(|i| match self.u64(at + 8 + i * 8) {
                // El bit alto marca los datos; a cero, no hay nada.
                Some(v) if v << 1 == 0 => Ref::Empty,
                Some(v) if v >> 63 == 1 => Ref::Data((v & !(1 << 63)) as usize),
                Some(v) => Ref::Group(v as usize),
                None => Ref::Empty,
            })
            .collect()
    }

    fn data(&self, r: Ref) -> &'a [u8] {
        let Ref::Data(at) = r else { return &[] };
        let n = self.u64(at).unwrap_or(0) as usize;
        at.checked_add(8).and_then(|a| self.0.get(a..a.checked_add(n)?)).unwrap_or(&[])
    }

    fn kids(&self, r: Ref) -> Vec<Ref> {
        if let Ref::Group(at) = r { self.group(at) } else { Vec::new() }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Compound,
    Scalar,
    Array,
}

struct Prop {
    name: String,
    kind: Kind,
    /// Tipo de dato de Alembic (10 = float32, 11 = float64…).
    pod: u32,
    group: Ref,
}

fn props(f: &File<'_>, compound: Ref) -> Vec<Prop> {
    let kids = f.kids(compound);
    let Some(&last) = kids.last() else { return Vec::new() };
    let h = f.data(last);
    let mut at = 0;
    let mut out = Vec::new();
    let take = |at: &mut usize, n: usize| -> Option<u32> {
        let b = h.get(*at..*at + n)?;
        *at += n;
        Some(b.iter().rev().fold(0, |a, v| a << 8 | u32::from(*v)))
    };
    while at < h.len() {
        let Some(info) = take(&mut at, 4) else { break };
        let kind = match info & 3 {
            0 => Kind::Compound,
            1 => Kind::Scalar,
            _ => Kind::Array,
        };
        let hint = [1, 2, 4, 4][(info >> 2 & 3) as usize];
        if kind != Kind::Compound {
            if take(&mut at, hint).is_none() {
                break;
            }
            if info & 0x200 != 0 {
                (take(&mut at, hint), take(&mut at, hint));
            }
            if info & 0x100 != 0 {
                take(&mut at, hint);
            }
        }
        let Some(n) = take(&mut at, hint) else { break };
        let Some(name) = h.get(at..at + n as usize) else { break };
        at += n as usize;
        if info >> 20 & 0xFF == 0xFF {
            let Some(m) = take(&mut at, hint) else { break };
            at += m as usize;
        }
        let group = kids.get(out.len()).copied().unwrap_or(Ref::Empty);
        out.push(Prop { name: String::from_utf8_lossy(name).into_owned(), kind, pod: info >> 4 & 15, group });
    }
    out
}

fn size(pod: u32) -> usize {
    match pod {
        0..=2 => 1,
        3 | 4 | 9 => 2,
        5 | 6 | 10 => 4,
        _ => 8,
    }
}

/// Primera muestra de una propiedad, como números.
fn sample(f: &File<'_>, p: &Prop) -> Vec<f64> {
    // Los datos llevan delante 16 bytes de huella.
    let d = f.kids(p.group).first().map(|r| f.data(*r)).unwrap_or(&[]).get(16..).unwrap_or(&[]);
    d.chunks_exact(size(p.pod))
        .map(|b| match p.pod {
            0 | 1 => f64::from(b[0]),
            2 => f64::from(b[0] as i8),
            3 => f64::from(u16::from_le_bytes([b[0], b[1]])),
            4 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            5 => f64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            6 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            9 => f64::from(half(u16::from_le_bytes([b[0], b[1]]))),
            10 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
            11 => f64::from_le_bytes(b.try_into().unwrap_or_default()),
            _ => 0.0,
        })
        .collect()
}

fn half(h: u16) -> f32 {
    let (s, e, m) = (f32::from(h >> 15) * -2.0 + 1.0, i32::from(h >> 10 & 31), f32::from(h & 1023));
    match e {
        0 => s * m * 2f32.powi(-24),
        31 => s * f32::INFINITY,
        _ => s * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

fn xform(f: &File<'_>, c: Ref) -> Mat4 {
    let p = props(f, c);
    let (Some(ops), Some(vals)) = (p.iter().find(|p| p.name == ".ops"), p.iter().find(|p| p.name == ".vals")) else { return Mat4::ID };
    let v: Vec<f32> = sample(f, vals).into_iter().map(|v| v as f32).collect();
    let mut at = 0;
    let mut m = Mat4::ID;
    for op in sample(f, ops) {
        let k = op as u32 >> 4;
        let n = match k {
            0 | 1 => 3,
            2 => 4,
            3 => 16,
            _ => 1,
        };
        let Some(a) = v.get(at..at + n) else { break };
        at += n;
        let o = match k {
            0 => Mat4::scale([a[0], a[1], a[2]]),
            1 => Mat4::translate([a[0], a[1], a[2]]),
            2 => Mat4::rotate([a[0], a[1], a[2]], a[3].to_radians()),
            3 => Mat4::columns(a),
            _ => Mat4::rotate([4, 5, 6].map(|i| f32::from(u8::from(i == k))), a[0].to_radians()),
        };
        m = m.then(o);
    }
    m
}

/// Un parámetro de geometría: valores directos o `.vals` con `.indices`.
fn geom_param(f: &File<'_>, p: &Prop) -> (Vec<f32>, Vec<f64>) {
    let floats = |p: &Prop| sample(f, p).into_iter().map(|v| v as f32).collect::<Vec<_>>();
    if p.kind != Kind::Compound {
        return (floats(p), Vec::new());
    }
    let c = props(f, p.group);
    let get = |n: &str| c.iter().find(|p| p.name == n);
    (get(".vals").map(floats).unwrap_or_default(), get(".indices").map(|p| sample(f, p)).unwrap_or_default())
}

fn mesh(f: &File<'_>, geom: Ref) -> Option<Mesh> {
    let p = props(f, geom);
    let find = |n: &str| p.iter().find(|p| p.name == n);
    let pos: Vec<V3> = sample(f, find("P")?).chunks_exact(3).map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]).collect();
    let idx = sample(f, find(".faceIndices")?);
    let counts = sample(f, find(".faceCounts")?);
    let (n, ni) = find("N").map(|p| geom_param(f, p)).unwrap_or_default();
    let (uv, ui) = find("uv").map(|p| geom_param(f, p)).unwrap_or_default();
    let pick = |vals: &[f32], ids: &[f64], w: usize, corner: usize, v: usize| -> Option<usize> {
        let n = vals.len() / w;
        let k = if ids.is_empty() { n } else { ids.len() };
        let k = if k == idx.len() { corner } else if k == pos.len() { v } else { return None };
        let k = if ids.is_empty() { k } else { ids[k] as usize };
        (k < n).then_some(k * w)
    };
    let mut m = Mesh::default();
    let mut c = 0;
    for n_face in counts {
        let k = n_face.max(0.0) as usize;
        let Some(face) = idx.get(c..c + k) else { break };
        let base = m.pos.len() as u32;
        for (i, &v) in face.iter().enumerate() {
            let v = v as usize;
            m.pos.push(*pos.get(v)?);
            if let Some(a) = pick(&n, &ni, 3, c + i, v) {
                m.nor.push([n[a], n[a + 1], n[a + 2]]);
            }
            if let Some(a) = pick(&uv, &ui, 2, c + i, v) {
                m.uv.push([uv[a], 1.0 - uv[a + 1]]);
            }
        }
        // Alembic da las caras en el sentido de las agujas del reloj.
        let ids: Vec<u32> = (0..k as u32).rev().map(|i| base + i).collect();
        m.polygon(&ids, None);
        c += k;
    }
    Some(m)
}

fn object(f: &File<'_>, group: Ref, name: &str, parent: Mat4, s: &mut Scene, depth: usize) {
    let kids = f.kids(group);
    if depth > 200 || kids.len() < 2 {
        return;
    }
    let mut t = parent;
    for p in props(f, kids[0]) {
        match p.name.as_str() {
            ".xform" => t = parent.then(xform(f, p.group)),
            ".geom" => {
                if let Some(m) = mesh(f, p.group) {
                    s.push(name, m, 0, t);
                }
            }
            _ => {}
        }
    }
    // Nombres de los hijos; al final van dos huellas de 16 bytes.
    let h = f.data(*kids.last().unwrap_or(&Ref::Empty));
    let h = &h[..h.len().saturating_sub(32)];
    let mut at = 0;
    for k in &kids[1..kids.len() - 1] {
        let n = h.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let label = h.get(at + 4..(at + 4).saturating_add(n)).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        at = (at + 4).saturating_add(n);
        if h.get(at) == Some(&0xFF) {
            let m = h.get(at + 1..at + 5).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
            at = at.saturating_add(4 + m);
        }
        at = at.saturating_add(1);
        object(f, *k, &label, t, s, depth + 1);
    }
}

pub fn load(d: &[u8]) -> Result<Scene> {
    if d.starts_with(b"\x89HDF") {
        return Err(Error::new("Este Alembic usa el contenedor antiguo HDF5, que no se puede leer"));
    }
    if !d.starts_with(b"Ogawa") {
        return Err(bad());
    }
    let f = File(d);
    let root = f.u64(8).ok_or_else(bad)? as usize;
    let top = *f.group(root).get(2).ok_or_else(bad)?;
    let mut s = Scene { materials: vec![super::Material::default()], ..Scene::default() };
    object(&f, top, "", Mat4::ID, &mut s, 0);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        assert_eq!((half(0x3C00), half(0xC000), half(0x0000)), (1.0, -2.0, 0.0));
    }

    #[test]
    fn broken_files_give_errors() {
        assert!(load(b"nada").is_err());
        assert!(load(b"\x89HDF\r\n").is_err());
        let mut d = b"Ogawa\xff\x00\x01".to_vec();
        d.extend(u64::MAX.to_le_bytes());
        assert!(load(&d).is_err());
    }
}

//! Perfiles de color ICC: los del sistema y los del usuario, los que se crean al calibrar, y los
//! espacios estándar que traen algunos monitores en su propio menú.
//!
//! Solo se leen los de pantalla con matriz y curvas. Los de tablas (impresoras, o monitores medidos con
//! mucho detalle) se usan por su curva de calibración, si la traen.

use std::path::{Path, PathBuf};

/// Filas de una matriz de 3 × 3.
pub type Matrix = [[f64; 3]; 3];

/// Blanco del espacio de conexión de los perfiles (D50).
const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
const D65: (f64, f64) = (0.3127, 0.3290);
/// Puntos de las curvas de calibración que se escriben.
const VCGT_POINTS: usize = 256;
/// Un perfil de pantalla ocupa unos kilobytes; más de esto no se lee.
const MAX_FILE: u64 = 16 * 1024 * 1024;

/// Cómo pasa un canal de su valor a luz.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    Gamma(f64),
    Table(Vec<u16>),
    /// Función por tramos de ICC: `g, a, b, c, d, e, f`.
    Parametric([f64; 7]),
}

impl Curve {
    pub const SRGB: Curve = Curve::Parametric([2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.040_45, 0.0, 0.0]);
    const BT709: Curve = Curve::Parametric([1.0 / 0.45, 1.0 / 1.099, 0.099 / 1.099, 1.0 / 4.5, 0.081, 0.0, 0.0]);

    /// Luz (`0..=1`) de un valor.
    pub fn light(&self, value: f64) -> f64 {
        let v = value.clamp(0.0, 1.0);
        let light = match self {
            Curve::Gamma(g) => v.powf(*g),
            Curve::Table(points) => sample(points, v),
            Curve::Parametric([g, a, b, c, d, e, f]) => {
                if v >= *d { (a * v + b).max(0.0).powf(*g) + e } else { c * v + f }
            }
        };
        light.clamp(0.0, 1.0)
    }

    /// Valor que da esa luz. Las curvas de una pantalla nunca bajan, así que basta con acotar.
    pub fn value(&self, light: f64) -> f64 {
        if let Curve::Gamma(g) = self {
            return light.clamp(0.0, 1.0).powf(1.0 / g);
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if self.light(middle) < light { low = middle } else { high = middle }
        }
        (low + high) / 2.0
    }
}

/// Valor interpolado de una tabla de 16 bits.
fn sample(points: &[u16], at: f64) -> f64 {
    let Some(last) = points.len().checked_sub(1) else { return at };
    let spot = at.clamp(0.0, 1.0) * last as f64;
    let (i, part) = (spot.floor() as usize, spot.fract());
    let (a, b) = (f64::from(points[i]), f64::from(points[(i + 1).min(last)]));
    (a + (b - a) * part) / 65_535.0
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    /// Con lo que se recuerda: el nombre corto de un estándar o la ruta del archivo.
    pub id: String,
    pub name: String,
    /// Color de cada canal (columnas) en el espacio de conexión.
    pub colorants: Option<Matrix>,
    pub curves: [Curve; 3],
    /// Corrección que va directa a la gráfica (`vcgt`), rojo, verde y azul.
    pub calibration: Option<[Vec<u16>; 3]>,
}

/// Los que se ofrecen siempre, con el nombre de su norma.
const STANDARDS: [(&str, &str); 6] = [
    ("adobe-rgb", "Adobe RGB (1998)"),
    ("display-p3", "Display P3"),
    ("bt2020", "Rec. ITU-R BT.2020-1"),
    ("bt709", "Rec. ITU-R BT.709-5"),
    ("dci-p3", "SMPTE RP 431-2-2007 DCI (P3)"),
    ("srgb", "sRGB IEC61966-2.1"),
];

fn standard(id: &str) -> Option<Profile> {
    let name = STANDARDS.iter().find(|s| s.0 == id)?.1;
    let p3 = [(0.680, 0.320), (0.265, 0.690), (0.150, 0.060)];
    let srgb = [(0.640, 0.330), (0.300, 0.600), (0.150, 0.060)];
    let (points, white, curve) = match id {
        "adobe-rgb" => ([(0.640, 0.330), (0.210, 0.710), (0.150, 0.060)], D65, Curve::Gamma(563.0 / 256.0)),
        "display-p3" => (p3, D65, Curve::SRGB),
        "dci-p3" => (p3, (0.314, 0.351), Curve::Gamma(2.6)),
        "bt2020" => ([(0.708, 0.292), (0.170, 0.797), (0.131, 0.046)], D65, Curve::BT709),
        "bt709" => (srgb, D65, Curve::BT709),
        _ => (srgb, D65, Curve::SRGB),
    };
    Some(Profile {
        id: id.to_string(),
        name: name.to_string(),
        colorants: colorants(points, white),
        curves: std::array::from_fn(|_| curve.clone()),
        calibration: None,
    })
}

pub fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| (0..3).map(|c| m[r][c] * v[c]).sum())
}

pub fn invert(m: &Matrix) -> Option<Matrix> {
    let minor = |r: usize, c: usize| {
        let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    if !determinant.is_finite() || determinant.abs() < 1e-9 {
        return None;
    }
    Some(std::array::from_fn(|r| std::array::from_fn(|c| minor(c, r) / determinant)))
}

fn xyz((x, y): (f64, f64)) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Colores de los tres canales a partir de sus coordenadas `xy`, adaptados al blanco de conexión.
pub fn colorants(points: [(f64, f64); 3], white: (f64, f64)) -> Option<Matrix> {
    let columns = points.map(xyz);
    let raw: Matrix = std::array::from_fn(|r| std::array::from_fn(|c| columns[c][r]));
    let amount = apply(&invert(&raw)?, xyz(white));
    let own: Matrix = std::array::from_fn(|r| std::array::from_fn(|c| raw[r][c] * amount[c]));
    Some(multiply(&adaptation(xyz(white))?, &own))
}

/// Lleva los colores vistos con el blanco `from` a como se verían con el de conexión (Bradford).
fn adaptation(from: [f64; 3]) -> Option<Matrix> {
    const CONES: Matrix = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];
    let (a, b) = (apply(&CONES, from), apply(&CONES, D50));
    let gain: Matrix = std::array::from_fn(|r| std::array::from_fn(|c| if r == c { b[r] / a[r] } else { 0.0 }));
    Some(multiply(&invert(&CONES)?, &multiply(&gain, &CONES)))
}

impl Profile {
    /// Los estándares, por orden alfabético.
    pub fn standards() -> Vec<Profile> {
        STANDARDS.iter().filter_map(|(id, _)| standard(id)).collect()
    }

    /// El de `id`: un estándar o un archivo.
    pub fn load(id: &str) -> Option<Profile> {
        standard(id).or_else(|| Self::read(Path::new(id)))
    }

    /// Lee un archivo `.icc` o `.icm` de pantalla.
    pub fn read(path: &Path) -> Option<Profile> {
        if !path.is_absolute() || std::fs::metadata(path).ok()?.len() > MAX_FILE {
            return None;
        }
        let mut profile = Self::parse(&std::fs::read(path).ok()?)?;
        profile.id = path.to_string_lossy().into_owned();
        if profile.name.is_empty() {
            profile.name = path.file_stem()?.to_string_lossy().into_owned();
        }
        Some(profile)
    }

    fn parse(data: &[u8]) -> Option<Profile> {
        if data.get(36..40)? != b"acsp" || data.get(12..16)? != b"mntr" || data.get(16..20)? != b"RGB " {
            return None;
        }
        let u32_at = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
        let tag = |name: &[u8; 4]| -> Option<&[u8]> {
            (0..u32_at(128)?.min(200)).find_map(|i| {
                let at = 132 + i * 12;
                if data.get(at..at + 4)? != name {
                    return None;
                }
                let (from, size) = (u32_at(at + 4)?, u32_at(at + 8)?);
                data.get(from..from.checked_add(size)?)
            })
        };
        let point = |name| tag(name).and_then(read_xyz);
        let colorants = (|| {
            let columns = [point(b"rXYZ")?, point(b"gXYZ")?, point(b"bXYZ")?];
            Some(std::array::from_fn(|r| std::array::from_fn(|c| columns[c][r])))
        })()
        .filter(|m| invert(m).is_some());
        let curve = |name| tag(name).and_then(read_curve);
        let curves = (|| Some([curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?]))();
        let calibration = tag(b"vcgt").and_then(read_calibration);
        // Sin colores ni calibración no hay nada que aplicar.
        if (colorants.is_none() || curves.is_none()) && calibration.is_none() {
            return None;
        }
        Some(Profile {
            id: String::new(),
            name: tag(b"desc").and_then(read_text).unwrap_or_default(),
            colorants: colorants.filter(|_| curves.is_some()),
            curves: curves.unwrap_or_else(|| std::array::from_fn(|_| Curve::SRGB)),
            calibration,
        })
    }

    /// El archivo ICC (versión 2) del perfil, para que también lo entiendan otras aplicaciones.
    pub fn to_bytes(&self) -> Vec<u8> {
        let colorants = self.colorants.or_else(|| standard("srgb")?.colorants).unwrap_or([[0.0; 3]; 3]);
        let mut tags: Vec<(&[u8; 4], Vec<u8>)> = vec![
            (b"desc", write_text(&self.name)),
            (b"cprt", [b"text\0\0\0\0".as_slice(), b"CC0\0"].concat()),
            (b"wtpt", write_xyz(D50)),
        ];
        for (c, name) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().enumerate() {
            tags.push((name, write_xyz(std::array::from_fn(|r| colorants[r][c]))));
        }
        for (name, curve) in [b"rTRC", b"gTRC", b"bTRC"].into_iter().zip(&self.curves) {
            tags.push((name, write_curve(curve)));
        }
        if let Some(calibration) = &self.calibration {
            tags.push((b"vcgt", write_calibration(calibration)));
        }
        let mut table = (tags.len() as u32).to_be_bytes().to_vec();
        let mut body = Vec::new();
        let start = 128 + 4 + tags.len() * 12;
        for (name, content) in &tags {
            table.extend_from_slice(*name);
            table.extend_from_slice(&((start + body.len()) as u32).to_be_bytes());
            table.extend_from_slice(&(content.len() as u32).to_be_bytes());
            body.extend_from_slice(content);
            body.resize(body.len().next_multiple_of(4), 0);
        }
        let mut out = vec![0u8; 128];
        out[..4].copy_from_slice(&((start + body.len()) as u32).to_be_bytes());
        out[8..12].copy_from_slice(&[2, 0x40, 0, 0]);
        out[12..24].copy_from_slice(b"mntrRGB XYZ ");
        out[24..36].copy_from_slice(&[7, 0xea, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
        out[36..40].copy_from_slice(b"acsp");
        out[68..80].copy_from_slice(&write_xyz(D50)[8..]);
        out.extend(table);
        out.extend(body);
        out
    }
}

fn fixed(bytes: &[u8]) -> Option<f64> {
    Some(f64::from(i32::from_be_bytes(bytes.get(..4)?.try_into().ok()?)) / 65_536.0)
}

fn short(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?))
}

fn read_xyz(tag: &[u8]) -> Option<[f64; 3]> {
    if tag.get(..4)? != b"XYZ " {
        return None;
    }
    Some([fixed(tag.get(8..)?)?, fixed(tag.get(12..)?)?, fixed(tag.get(16..)?)?])
}

fn write_xyz(v: [f64; 3]) -> Vec<u8> {
    let mut out = b"XYZ \0\0\0\0".to_vec();
    out.extend(v.iter().flat_map(|c| ((c * 65_536.0).round() as i32).to_be_bytes()));
    out
}

fn read_curve(tag: &[u8]) -> Option<Curve> {
    match tag.get(..4)? {
        b"curv" => {
            let count = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
            Some(match count {
                0 => Curve::Gamma(1.0),
                1 => Curve::Gamma(f64::from(short(tag.get(12..)?)?) / 256.0).checked()?,
                _ => Curve::Table(tag.get(12..12 + count.checked_mul(2)?)?.chunks_exact(2).filter_map(short).collect()),
            })
        }
        b"para" => {
            let p = |i: usize| fixed(tag.get(12 + i * 4..)?);
            let g = p(0)?;
            let curve = match short(tag.get(8..)?)? {
                0 => Curve::Gamma(g),
                1 => Curve::Parametric([g, p(1)?, p(2)?, 0.0, -p(2)? / p(1)?, 0.0, 0.0]),
                2 => Curve::Parametric([g, p(1)?, p(2)?, 0.0, -p(2)? / p(1)?, p(3)?, p(3)?]),
                3 => Curve::Parametric([g, p(1)?, p(2)?, p(3)?, p(4)?, 0.0, 0.0]),
                4 => Curve::Parametric([g, p(1)?, p(2)?, p(3)?, p(4)?, p(5)?, p(6)?]),
                _ => return None,
            };
            curve.checked()
        }
        _ => None,
    }
}

impl Curve {
    /// Descarta los números con los que no se puede calcular.
    fn checked(self) -> Option<Self> {
        let good = match &self {
            Curve::Gamma(g) => (0.1..=10.0).contains(g),
            Curve::Table(points) => points.len() >= 2,
            Curve::Parametric(p) => (0.1..=10.0).contains(&p[0]) && p.iter().all(|v| v.is_finite()),
        };
        good.then_some(self)
    }
}

/// Las curvas se escriben como tabla, que entienden todos los programas; las de gamma, como gamma.
fn write_curve(curve: &Curve) -> Vec<u8> {
    let points: Vec<u16> = match curve {
        Curve::Gamma(g) => vec![(g * 256.0).round() as u16],
        Curve::Table(points) => points.clone(),
        Curve::Parametric(_) => (0..1024).map(|i| (curve.light(f64::from(i) / 1023.0) * 65_535.0).round() as u16).collect(),
    };
    let mut out = b"curv\0\0\0\0".to_vec();
    out.extend((points.len() as u32).to_be_bytes());
    out.extend(points.iter().flat_map(|p| p.to_be_bytes()));
    out
}

fn read_calibration(tag: &[u8]) -> Option<[Vec<u16>; 3]> {
    if tag.get(..4)? != b"vcgt" {
        return None;
    }
    if u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) == 1 {
        // Gamma, mínimo y máximo de cada canal.
        let p = |i: usize| fixed(tag.get(12 + i * 4..)?);
        let mut out: [Vec<u16>; 3] = Default::default();
        for (channel, points) in out.iter_mut().enumerate() {
            let (g, low, high) = (p(channel * 3)?, p(channel * 3 + 1)?, p(channel * 3 + 2)?);
            if !(0.1..=10.0).contains(&g) {
                return None;
            }
            *points = (0..VCGT_POINTS)
                .map(|i| low + (high - low) * (i as f64 / (VCGT_POINTS - 1) as f64).powf(g))
                .map(|v| (v.clamp(0.0, 1.0) * 65_535.0).round() as u16)
                .collect();
        }
        return Some(out);
    }
    let field = |at: usize| Some(usize::from(short(tag.get(at..)?)?));
    let (channels, count, size) = (field(12)?, field(14)?, field(16)?);
    if !matches!(channels, 1 | 3) || !(2..=4096).contains(&count) || !matches!(size, 1 | 2) {
        return None;
    }
    let read = |channel: usize| -> Option<Vec<u16>> {
        let from = 18 + channel * count * size;
        let raw = tag.get(from..from + count * size)?;
        Some(if size == 1 { raw.iter().map(|b| u16::from(*b) * 257).collect() } else { raw.chunks_exact(2).filter_map(short).collect() })
    };
    Some([read(0)?, read(if channels == 3 { 1 } else { 0 })?, read(if channels == 3 { 2 } else { 0 })?])
}

fn write_calibration(channels: &[Vec<u16>; 3]) -> Vec<u8> {
    let mut out = b"vcgt\0\0\0\0\0\0\0\0".to_vec();
    for field in [3u16, VCGT_POINTS as u16, 2] {
        out.extend(field.to_be_bytes());
    }
    for points in channels {
        for i in 0..VCGT_POINTS {
            let value = sample(points, i as f64 / (VCGT_POINTS - 1) as f64);
            out.extend(((value * 65_535.0).round() as u16).to_be_bytes());
        }
    }
    out
}

fn read_text(tag: &[u8]) -> Option<String> {
    let text = match tag.get(..4)? {
        b"desc" => {
            let length = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
            let end = 12usize.checked_add(length)?;
            let ascii = String::from_utf8_lossy(tag.get(12..end)?).into_owned();
            // Detrás puede ir el mismo nombre en UTF-16, con sus tildes.
            let wide = (|| {
                let count = u32::from_be_bytes(tag.get(end + 4..end + 8)?.try_into().ok()?) as usize;
                let units: Vec<u16> = tag.get(end + 8..(end + 8).checked_add(count.checked_mul(2)?)?)?.chunks_exact(2).filter_map(short).collect();
                String::from_utf16(&units).ok().filter(|t| !t.trim_end_matches('\0').trim().is_empty())
            })();
            wide.unwrap_or(ascii)
        }
        b"mluc" => {
            let field = |at: usize| Some(u32::from_be_bytes(tag.get(at..at + 4)?.try_into().ok()?) as usize);
            let (length, from) = (field(20)?, field(24)?);
            let units: Vec<u16> = tag.get(from..from.checked_add(length)?)?.chunks_exact(2).filter_map(short).collect();
            String::from_utf16_lossy(&units)
        }
        _ => return None,
    };
    Some(text.trim_end_matches('\0').chars().filter(|c| !c.is_control()).take(80).collect::<String>().trim().to_string())
}

fn write_text(text: &str) -> Vec<u8> {
    // La descripción de la versión 2: ASCII, UTF-16 y el hueco de Macintosh.
    let ascii: String = text.chars().map(|c| if c.is_ascii() { c } else { '?' }).collect();
    let mut out = b"desc\0\0\0\0".to_vec();
    out.extend((ascii.len() as u32 + 1).to_be_bytes());
    out.extend(ascii.bytes());
    out.push(0);
    out.extend([0u8; 4]);
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    out.extend((wide.len() as u32).to_be_bytes());
    out.extend(wide.iter().flat_map(|u| u.to_be_bytes()));
    out.extend([0u8; 70]);
    out
}

/// Donde el usuario guarda los suyos; también miran ahí otros programas.
pub fn user_dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    data.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")).join("icc")
}

/// Perfiles de pantalla instalados, los del usuario primero.
pub fn installed() -> Vec<Profile> {
    let mut out = Vec::new();
    for dir in [user_dir(), PathBuf::from("/usr/share/color/icc"), PathBuf::from("/var/lib/colord/icc")] {
        let mut found = Vec::new();
        collect(&dir, 3, &mut found);
        found.sort_by_key(|p: &Profile| p.name.to_lowercase());
        out.extend(found);
    }
    out
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<Profile>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten().take(500) {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, out);
            }
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_lowercase().as_str(), "icc" | "icm")) {
            out.extend(Profile::read(&path));
        }
    }
}

/// El usuario puede borrarlo desde Ajustes.
pub fn is_own(profile: &Profile) -> bool {
    Path::new(&profile.id).starts_with(user_dir())
}

/// Guarda un perfil nuevo en la carpeta del usuario, sin pisar otro. Devuelve su `id`.
pub fn save_new(profile: &Profile) -> std::io::Result<String> {
    use std::io::Write;
    let dir = user_dir();
    std::fs::create_dir_all(&dir)?;
    let safe: String = profile.name.chars().map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '-' }).take(60).collect();
    let safe = safe.trim();
    let base = if safe.is_empty() { "perfil" } else { safe };
    for n in 1..1000 {
        let name = if n == 1 { format!("{base}.icc") } else { format!("{base} {n}.icc") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(&profile.to_bytes())?;
                return Ok(path.to_string_lossy().into_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &Matrix, b: &Matrix, within: f64) -> bool {
        (0..3).all(|r| (0..3).all(|c| (a[r][c] - b[r][c]).abs() < within))
    }

    #[test]
    fn srgb_has_the_published_colorants() {
        let own = standard("srgb").unwrap().colorants.unwrap();
        let published = [[0.4361, 0.3851, 0.1431], [0.2225, 0.7169, 0.0606], [0.0139, 0.0971, 0.7141]];
        assert!(close(&own, &published, 0.0008), "{own:?}");
    }

    #[test]
    fn every_standard_has_a_white_that_is_white() {
        for profile in Profile::standards() {
            let white = apply(&profile.colorants.unwrap(), [1.0; 3]);
            assert!(white.iter().zip(D50).all(|(a, b)| (a - b).abs() < 0.001), "{} {white:?}", profile.name);
        }
        assert!(Profile::load("nada").is_none());
    }

    #[test]
    fn curves_go_both_ways() {
        for curve in [Curve::SRGB, Curve::BT709, Curve::Gamma(2.2), Curve::Table(vec![0, 9_000, 30_000, 65_535])] {
            for step in 0..=20 {
                let value = f64::from(step) / 20.0;
                assert!((curve.value(curve.light(value)) - value).abs() < 0.001, "{curve:?} {value}");
            }
        }
        assert!((Curve::SRGB.light(0.5) - 0.2140).abs() < 0.0005);
    }

    #[test]
    fn a_written_profile_reads_back_the_same() {
        let calibration: [Vec<u16>; 3] =
            std::array::from_fn(|c| (0..256).map(|i| (i * 257 * (4 - c as u32) / 4) as u16).collect());
        let profile = Profile {
            name: "Señal calibrada".into(),
            calibration: Some(calibration),
            curves: std::array::from_fn(|_| Curve::Gamma(2.2)),
            ..standard("display-p3").unwrap()
        };
        let back = Profile::parse(&profile.to_bytes()).unwrap();
        assert!(close(&back.colorants.unwrap(), &profile.colorants.unwrap(), 0.0001));
        assert!((back.curves[0].light(0.5) - 0.5f64.powf(2.2)).abs() < 0.001);
        assert_eq!(back.calibration, profile.calibration);
        assert_eq!(back.name, "Señal calibrada");
    }

    #[test]
    fn broken_files_are_refused_without_panicking() {
        let good = standard("srgb").unwrap().to_bytes();
        assert!(Profile::parse(&good).is_some());
        for cut in (0..good.len()).step_by(7) {
            let _ = Profile::parse(&good[..cut]);
        }
        for at in (0..good.len().min(600)).step_by(3) {
            let mut bad = good.clone();
            bad[at..at + 3].fill(0xff);
            if let Some(profile) = Profile::parse(&bad) {
                let _ = profile.curves[0].value(0.5);
            }
        }
        assert!(Profile::parse(b"no es un perfil").is_none());
    }

    #[test]
    fn the_calibration_formula_becomes_a_table() {
        let mut tag = b"vcgt\0\0\0\0\0\0\0\x01".to_vec();
        for _ in 0..3 {
            for v in [2.0f64, 0.0, 1.0] {
                tag.extend(((v * 65_536.0) as i32).to_be_bytes());
            }
        }
        let [red, ..] = read_calibration(&tag).unwrap();
        assert_eq!((red[0], red[255]), (0, 65_535));
        assert!((f64::from(red[128]) / 65_535.0 - (128.0f64 / 255.0).powi(2)).abs() < 0.001);
    }
}

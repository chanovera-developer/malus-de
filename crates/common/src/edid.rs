//! Lo que un monitor cuenta de sí mismo (EDID): nombre, tamaño, colores de sus fósforos y si admite
//! alto rango dinámico.

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Edid {
    /// Nombre comercial, si lo trae.
    pub name: Option<String>,
    /// Diagonal en pulgadas.
    pub diagonal: Option<f64>,
    /// Coordenadas `xy` de rojo, verde, azul y blanco.
    pub chromaticity: Option<[(f64, f64); 4]>,
    pub gamma: Option<f64>,
    pub hdr: bool,
    /// Trae la extensión de los aparatos de consumo (CTA-861).
    consumer: bool,
}

impl Edid {
    /// El del monitor conectado a `connector` («DP-1»).
    pub fn of_connector(connector: &str) -> Option<Self> {
        Self::in_dir(Path::new("/sys/class/drm"), connector)
    }

    fn in_dir(root: &Path, connector: &str) -> Option<Self> {
        let wanted = crate::config::DisplaysConfig::normalize_connector_name(connector);
        std::fs::read_dir(root).ok()?.flatten().find_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let same = crate::config::DisplaysConfig::normalize_connector_name(&name).eq_ignore_ascii_case(wanted);
            if !same || !name.starts_with("card") {
                return None;
            }
            Self::parse(&std::fs::read(entry.path().join("edid")).ok()?)
        })
    }

    pub fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 128 || data[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
            return None;
        }
        let mut out = Self::default();
        out.gamma = (data[23] != 0xff).then(|| (f64::from(data[23]) + 100.0) / 100.0);
        let (mut width, mut height) = (f64::from(data[21]) * 10.0, f64::from(data[22]) * 10.0);
        for block in data[54..126].chunks_exact(18) {
            if block[0] != 0 || block[1] != 0 {
                let mm = |low: u8, high: u8| f64::from(low) + f64::from(high) * 256.0;
                let own = (mm(block[12], block[14] >> 4), mm(block[13], block[14] & 0x0f));
                // Algunos ponen aquí la proporción (16 × 9) en vez de los milímetros.
                if own.0 > 100.0 && own.1 > 50.0 && width <= 0.0 {
                    (width, height) = own;
                }
            } else if block[3] == 0xfc {
                let text: String = block[5..18]
                    .iter()
                    .take_while(|b| **b != b'\n')
                    .filter(|b| (0x20..0x7f).contains(*b))
                    .map(|b| *b as char)
                    .collect();
                out.name = Some(text.trim().to_string()).filter(|t| !t.is_empty());
            }
        }
        if width > 0.0 && height > 0.0 {
            out.diagonal = Some((width.hypot(height) / 25.4 * 10.0).round() / 10.0);
        }
        let coordinate = |high: usize, low: usize, shift: u8| {
            (f64::from(data[high]) * 4.0 + f64::from((data[low] >> shift) & 3)) / 1024.0
        };
        let points = [
            (coordinate(27, 25, 6), coordinate(28, 25, 4)),
            (coordinate(29, 25, 2), coordinate(30, 25, 0)),
            (coordinate(31, 26, 6), coordinate(32, 26, 4)),
            (coordinate(33, 26, 2), coordinate(34, 26, 0)),
        ];
        out.chromaticity = points.iter().all(|&(x, y)| x > 0.0 && y > 0.0 && x + y <= 1.0).then_some(points);
        for extension in data[128..].chunks_exact(128).filter(|e| e[0] == 0x02) {
            out.consumer = true;
            let end = usize::from(extension[2]).min(127);
            let mut at = 4;
            while at < end {
                let (kind, length) = (extension[at] >> 5, usize::from(extension[at] & 0x1f));
                if at + 1 + length > end {
                    break;
                }
                // Bloque de metadatos HDR: el bit de PQ (SMPTE ST 2084).
                if kind == 7 && length >= 2 && extension[at + 1] == 6 && extension[at + 2] & 0x04 != 0 {
                    out.hdr = true;
                }
                at += length + 1;
            }
        }
        Some(out)
    }

    /// Parece una televisión y no un monitor. No hay un campo que lo diga: se mira el nombre y, por
    /// HDMI, que sea más grande que cualquier monitor de mesa.
    pub fn is_tv(&self, connector: &str) -> bool {
        let named = self.name.as_deref().is_some_and(|n| {
            n.to_uppercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "TV" || w == "HDTV")
        });
        let hdmi = crate::config::DisplaysConfig::normalize_connector_name(connector).to_uppercase().starts_with("HDMI");
        named || hdmi && self.consumer && self.diagonal.is_some_and(|d| d >= 37.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Un EDID de mentira: 27" sRGB con el nombre y las extensiones que se pidan.
    pub(crate) fn sample(name: &str, cm: (u8, u8), hdr: Option<u8>) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        (d[21], d[22], d[23]) = (cm.0, cm.1, 120);
        // sRGB: (0.640, 0.330) (0.300, 0.600) (0.150, 0.060) (0.3127, 0.3290)
        d[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]);
        d[54 + 3] = 0xfc;
        let mut text = name.as_bytes().to_vec();
        text.push(b'\n');
        text.resize(13, b' ');
        d[54 + 5..54 + 18].copy_from_slice(&text);
        if let Some(bits) = hdr {
            let mut e = vec![0u8; 128];
            (e[0], e[1], e[2]) = (2, 3, 8);
            e[4..8].copy_from_slice(&[0xe3, 6, bits, 1]);
            d.extend(e);
        }
        d
    }

    #[test]
    fn reads_name_size_and_colours() {
        let e = Edid::parse(&sample("Mi Monitor", (60, 34), None)).unwrap();
        assert_eq!(e.name.as_deref(), Some("Mi Monitor"));
        assert_eq!((e.diagonal, e.gamma, e.hdr), (Some(27.2), Some(2.2), false));
        let expected = [(0.640, 0.330), (0.300, 0.600), (0.150, 0.060), (0.3127, 0.3290)];
        for ((x, y), (ex, ey)) in e.chromaticity.unwrap().into_iter().zip(expected) {
            assert!((x - ex).abs() < 0.002 && (y - ey).abs() < 0.002, "{x} {y}");
        }
    }

    #[test]
    fn hdr_needs_the_pq_curve() {
        assert!(Edid::parse(&sample("A", (60, 34), Some(0x05))).unwrap().hdr);
        assert!(!Edid::parse(&sample("A", (60, 34), Some(0x01))).unwrap().hdr);
    }

    #[test]
    fn tells_a_television_from_a_monitor() {
        let tv = |name, cm, ext: Option<u8>, connector| Edid::parse(&sample(name, cm, ext)).unwrap().is_tv(connector);
        assert!(tv("ACME TV", (60, 34), None, "DP-1"));
        assert!(tv("ACME", (121, 68), Some(5), "HDMI-A-1"));
        assert!(!tv("ACME", (121, 68), Some(5), "DP-1"));
        assert!(!tv("ACME", (60, 34), Some(5), "HDMI-A-1"));
        assert!(!tv("TVision", (60, 34), Some(5), "HDMI-A-1"));
    }

    #[test]
    fn junk_is_not_an_edid() {
        assert_eq!(Edid::parse(&[]), None);
        assert_eq!(Edid::parse(&[0; 128]), None);
        // Una extensión con longitudes absurdas no se sale del bloque.
        let mut broken = sample("A", (60, 34), Some(5));
        broken[128 + 2] = 255;
        broken[128 + 4..].fill(0xff);
        assert!(Edid::parse(&broken).is_some());
    }
}

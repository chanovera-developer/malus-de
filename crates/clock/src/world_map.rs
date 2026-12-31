//! Mapa mundial vectorial de alta resolución derivado de Natural Earth 50m Land (Dominio Público).
//!
//! El archivo binario `data/world_land.bin` guarda 550 polígonos (7 983 vértices cuantizados a
//! 0,01° en little-endian): `u16` total de polígonos y, por cada anillo, `u16` vértices seguidos
//! de pares `(i16 lon*100, i16 lat*100)`.

use std::sync::OnceLock;

static RAW_LAND: &[u8] = include_bytes!("../data/world_land.bin");
static LAND_POLYGONS: OnceLock<Vec<Vec<(f64, f64)>>> = OnceLock::new();

/// Devuelve todos los polígonos terrestres `(longitud, latitud)` en grados.
pub fn land_polygons() -> &'static [Vec<(f64, f64)>] {
    LAND_POLYGONS.get_or_init(|| parse_land_bin(RAW_LAND))
}

fn parse_land_bin(bytes: &[u8]) -> Vec<Vec<(f64, f64)>> {
    if bytes.len() < 2 {
        return Vec::new();
    }
    let count = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
    let mut pos = 2usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if pos + 2 > bytes.len() {
            break;
        }
        let n = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        if pos + n * 4 > bytes.len() {
            break;
        }
        let mut ring = Vec::with_capacity(n);
        for _ in 0..n {
            let qlon = i16::from_le_bytes([bytes[pos], bytes[pos + 1]]);
            let qlat = i16::from_le_bytes([bytes[pos + 2], bytes[pos + 3]]);
            pos += 4;
            ring.push((f64::from(qlon) * 0.01, f64::from(qlat) * 0.01));
        }
        out.push(ring);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_earth_land_binary_decodes_cleanly() {
        let polys = land_polygons();
        assert!(polys.len() > 200, "se esperaban cientos de polígonos, hubo {}", polys.len());
        assert!(polys.iter().all(|r| r.len() >= 3));
        assert!(polys
            .iter()
            .flatten()
            .all(|&(lon, lat)| (-180.0..=180.0).contains(&lon) && (-85.0..=85.0).contains(&lat)));
    }
}

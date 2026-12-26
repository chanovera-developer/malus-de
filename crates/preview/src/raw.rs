//! Fotos RAW: se enseña la imagen revelada que la propia cámara guarda dentro (un JPEG a tamaño
//! completo o casi), con su orientación. Es lo que hacen los visores rápidos y no hace falta
//! conocer el sensor de cada cámara.

use crate::raster::{decode_bytes, Raster};
use crate::{Error, Result};

/// Tamaño declarado en el marcador SOF de un JPEG de 8 bits con pérdida (los RAW usan también
/// JPEG sin pérdida, SOF3, para los datos del sensor: ese no sirve).
fn jpeg_size(d: &[u8]) -> Option<(usize, usize)> {
    let mut o = 2;
    loop {
        let h = d.get(o..o + 9)?;
        if h[0] != 0xFF {
            return None;
        }
        match h[1] {
            0xC0..=0xC2 => {
                let ok = h[4] == 8;
                return ok.then(|| (usize::from(u16::from_be_bytes([h[7], h[8]])), usize::from(u16::from_be_bytes([h[5], h[6]]))));
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xDA | 0xD9 => return None,
            0xFF => o += 1,
            _ => o += 2 + usize::from(u16::from_be_bytes([h[2], h[3]])),
        }
    }
}

/// Orientación Exif (1–8) de un contenedor TIFF, si lo es.
fn orientation(d: &[u8]) -> u16 {
    let le = d.starts_with(b"II");
    if !le && !d.starts_with(b"MM") {
        return 1;
    }
    let u16_ = |o: usize| d.get(o..o + 2).map_or(0, |b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_ = |o: usize| u32::from(u16_(if le { o + 2 } else { o })) << 16 | u32::from(u16_(if le { o } else { o + 2 }));
    let ifd = u32_(4) as usize;
    (0..usize::from(u16_(ifd))).map(|i| ifd + 2 + i * 12).find(|&e| u16_(e) == 0x0112).map_or(1, |e| u16_(e + 8))
}

pub fn decode(d: &[u8]) -> Result<Raster> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    let mut o = 0;
    while let Some(p) = d[o..].windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) {
        o += p;
        if let Some((w, h)) = jpeg_size(&d[o..]) {
            found.push((w * h, o));
        }
        o += 3;
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    for (_, at) in found.into_iter().take(4) {
        let has_exif = d.get(at + 6..at + 10) == Some(b"Exif") || d.get(at + 2..at + 4) == Some(&[0xFF, 0xE1]);
        if let Ok(img) = decode_bytes(&d[at..]) {
            // Si el JPEG trae su propia orientación, ya se ha aplicado.
            let turns = match orientation(d) {
                _ if has_exif => 0,
                3 => 2,
                6 => 1,
                8 => 3,
                _ => 0,
            };
            return Ok(img.rotated(turns));
        }
    }
    Err(Error::new("El archivo RAW no lleva una imagen revelada"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_biggest_embedded_jpeg_and_turns_it() {
        let small = Raster::filled(8, 8, [0, 0, 255, 255]).encode_jpeg(90).unwrap();
        let big = Raster::filled(32, 16, [255, 0, 0, 255]).encode_jpeg(90).unwrap();
        // TIFF con una entrada: orientación 6 (girar a la derecha).
        let mut d = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        d.extend(small);
        d.extend(big);
        let img = decode(&d).unwrap();
        assert_eq!((img.width, img.height), (16, 32));
        assert!(img.pixel(5, 5)[0] > 200);
    }
}

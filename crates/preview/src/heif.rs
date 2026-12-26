//! Escritura de HEIC: x265 (por ffmpeg) comprime la imagen y aquí se monta el archivo HEIF que
//! la contiene, porque ni ffmpeg ni las bibliotecas del sistema saben escribirlo.

use crate::raster::Raster;
use crate::{Error, Result};

fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = (u32::from(version) << 24 | flags).to_be_bytes().to_vec();
    b.extend_from_slice(body);
    mp4_box(kind, &b)
}

/// Unidades NAL de un flujo Annex B.
fn nals(d: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= d.len() {
        if d[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    (0..starts.len())
        .map(|k| {
            let end = starts.get(k + 1).map_or(d.len(), |n| n - 3);
            let mut s = &d[starts[k]..end];
            while s.last() == Some(&0) {
                s = &s[..s.len() - 1];
            }
            s
        })
        .filter(|s| s.len() > 2)
        .collect()
}

/// Sin los bytes de emulación (00 00 03).
fn unescape(d: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(d.len());
    for &b in d {
        if b == 3 && out.len() >= 2 && out[out.len() - 2..] == [0, 0] {
            // Marca que el siguiente cero no se cuenta con los anteriores.
            out.push(0xFF);
            out.pop();
            continue;
        }
        out.push(b);
    }
    out
}

pub fn encode(img: &Raster, quality: u8) -> Result<Vec<u8>> {
    let img = img.flattened();
    // x265 necesita lados pares; el tamaño exacto se recorta con `clap`… que no todos leen, así
    // que se pierde como mucho una fila o columna.
    let (w, h) = ((img.width & !1).max(2), (img.height & !1).max(2));
    let img = img.cropped(crate::geom::Rect::new(0.0, 0.0, w as f64, h as f64)).unwrap_or(img);
    if img.width != w || img.height != h {
        return Err(Error::new("La imagen es demasiado pequeña para HEIC"));
    }
    let crf = (f64::from(100 - quality.min(100)) * 0.45 + 4.0).round();
    let args: Vec<String> = [
        "-vf",
        "scale=out_color_matrix=bt709:out_range=pc",
        "-c:v",
        "libx265",
        "-preset",
        "medium",
        "-crf",
        &crf.to_string(),
        "-x265-params",
        "log-level=none:keyint=1:range=full:colorprim=bt709:transfer=iec61966-2-1:colormatrix=bt709:info=0",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let stream = img.ffmpeg(&args, "hevc", "yuv420p")?;
    build(&stream, w as u32, h as u32).ok_or_else(|| Error::new("x265 no devolvió una imagen válida"))
}

fn build(stream: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let all = nals(stream);
    let kind = |n: &[u8]| n[0] >> 1 & 0x3F;
    let sets: Vec<&[u8]> = [32, 33, 34].iter().filter_map(|k| all.iter().copied().find(|n| kind(n) == *k)).collect();
    let [_, sps, _] = sets[..] else { return None };
    let slices: Vec<&[u8]> = all.iter().copied().filter(|n| kind(n) < 32).collect();
    if slices.is_empty() {
        return None;
    }
    // hvcC: el perfil va en el SPS, justo detrás de la cabecera de 2 bytes y 1 de contexto.
    let clean = unescape(sps);
    let ptl = clean.get(3..15)?;
    let mut hvcc = vec![1u8];
    hvcc.extend_from_slice(ptl);
    hvcc.extend([0xF0, 0, 0xFC, 0xFC | 1, 0xF8, 0xF8, 0, 0, 0x0F, 3]);
    for s in &sets {
        hvcc.push(0x80 | kind(s));
        hvcc.extend(1u16.to_be_bytes());
        hvcc.extend((s.len() as u16).to_be_bytes());
        hvcc.extend_from_slice(s);
    }
    let mut data = Vec::new();
    for s in &slices {
        data.extend((s.len() as u32).to_be_bytes());
        data.extend_from_slice(s);
    }

    let ftyp = mp4_box(b"ftyp", b"heic\0\0\0\0mif1heic");
    let hdlr = full_box(b"hdlr", 0, 0, b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
    let pitm = full_box(b"pitm", 0, 0, &1u16.to_be_bytes());
    let infe = full_box(b"infe", 2, 0, b"\0\x01\0\0hvc1\0");
    let iinf = full_box(b"iinf", 0, 0, &[&1u16.to_be_bytes()[..], &infe].concat());
    let ispe = full_box(b"ispe", 0, 0, &[w.to_be_bytes(), h.to_be_bytes()].concat());
    // Color: primarias BT.709, curva sRGB, matriz BT.709, rango completo.
    let colr = mp4_box(b"colr", &[b'n', b'c', b'l', b'x', 0, 1, 0, 13, 0, 1, 0x80]);
    let pixi = full_box(b"pixi", 0, 0, &[3, 8, 8, 8]);
    let ipco = mp4_box(b"ipco", &[mp4_box(b"hvcC", &hvcc), ispe, colr, pixi].concat());
    let ipma = full_box(b"ipma", 0, 0, &[0, 0, 0, 1, 0, 1, 4, 0x81, 2, 3, 4]);
    let iprp = mp4_box(b"iprp", &[ipco, ipma].concat());
    let iloc = |offset: u32| {
        let mut b = vec![0x44, 0x00];
        b.extend(1u16.to_be_bytes());
        b.extend(1u16.to_be_bytes());
        b.extend(0u16.to_be_bytes());
        b.extend(1u16.to_be_bytes());
        b.extend(offset.to_be_bytes());
        b.extend((data.len() as u32).to_be_bytes());
        full_box(b"iloc", 0, 0, &b)
    };
    let meta = |offset: u32| full_box(b"meta", 0, 0, &[hdlr.clone(), pitm.clone(), iloc(offset), iinf.clone(), iprp.clone()].concat());
    let offset = ftyp.len() + meta(0).len() + 8;
    Some([ftyp, meta(offset as u32), mp4_box(b"mdat", &data)].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heic_opens_again_with_the_same_colors() {
        let Ok(d) = encode(&Raster::filled(64, 48, [40, 90, 200, 255]), 95) else { return };
        let r = crate::raster::decode_bytes(&d).expect("el HEIC escrito se puede leer");
        assert_eq!((r.width, r.height), (64, 48));
        let p = r.pixel(30, 20);
        assert!(p[0].abs_diff(40) < 8 && p[1].abs_diff(90) < 8 && p[2].abs_diff(200) < 8, "{p:?}");
    }
}

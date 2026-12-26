//! Texto en imágenes con Tesseract, aislado (`malus_de_common::sandbox`).

use crate::geom::Rect;
use crate::raster::Raster;
use crate::text::PageText;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn langs() -> Option<&'static str> {
    static L: OnceLock<Option<String>> = OnceLock::new();
    L.get_or_init(|| {
        let out = Command::new("tesseract").arg("--list-langs").output().ok()?;
        let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let has = |l: &str| text.lines().any(|x| x.trim() == l);
        let picked: Vec<&str> = ["spa", "eng"].into_iter().filter(|l| has(l)).collect();
        (!picked.is_empty()).then(|| picked.join("+"))
    })
    .as_deref()
}

pub fn available() -> bool {
    langs().is_some()
}

/// Reconoce el texto de una imagen; coordenadas en píxeles de la imagen. Tarda: en otro hilo.
pub fn recognize(img: &Raster) -> Option<PageText> {
    use std::io::Write;
    let lang = langs()?;
    // Las letras pequeñas de las capturas se leen mucho mejor al doble.
    let up = img.width.max(img.height) < 1600;
    let png = if up { img.resized(img.width * 2, img.height * 2) } else { img.clone() }.flattened().encode_png().ok()?;
    let dir = malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "malus_preview_ocr").ok()?;
    let file = dir.join("pagina.png");
    let ok = std::fs::File::create(&file).and_then(|mut f| f.write_all(&png)).is_ok();
    let out = ok
        .then(|| {
            malus_de_common::sandbox::decoder_command("tesseract", &file, None, malus_de_common::sandbox::DecoderLimits::ONE_SHOT)
                .arg(&file)
                .args(["stdout", "-l", lang, "--psm", "3", "tsv"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
        })
        .flatten();
    let _ = std::fs::remove_dir_all(&dir);
    let out = out.filter(|o| o.status.success())?;
    let text = parse_tsv(&String::from_utf8_lossy(&out.stdout), if up { 0.5 } else { 1.0 });
    (!text.is_empty()).then_some(text)
}

fn parse_tsv(tsv: &str, scale: f64) -> PageText {
    let mut out = PageText::default();
    let mut last: Option<(String, Rect)> = None;
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" || c[10].parse::<f64>().unwrap_or(-1.0) < 30.0 || c[11].trim().is_empty() {
            continue;
        }
        let n = |i: usize| c[i].parse::<f64>().unwrap_or(0.0) * scale;
        let r = Rect::new(n(6), n(7), n(8), n(9));
        let line = c[2..5].join(".");
        if let Some((prev, pr)) = &last {
            if *prev == line {
                out.chars.push(' ');
                out.rects.push(Rect::new(pr.right(), pr.y, (r.x - pr.right()).max(0.1), pr.h));
            } else {
                out.chars.push('\n');
                out.rects.push(Rect::default());
            }
        }
        let word: Vec<char> = c[11].trim().chars().collect();
        let w = r.w / word.len() as f64;
        for (i, ch) in word.into_iter().enumerate() {
            out.chars.push(ch);
            out.rects.push(Rect::new(r.x + w * i as f64, r.y, w, r.h));
        }
        last = Some((line, r));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn words_become_characters_with_spaces_and_lines() {
        let tsv = "level\tpage\n5\t1\t1\t1\t1\t1\t10\t20\t40\t10\t95\tHola\n5\t1\t1\t1\t1\t2\t60\t20\t20\t10\t95\tya\n5\t1\t1\t1\t2\t1\t10\t40\t20\t10\t95\tfin\n5\t1\t1\t1\t2\t2\t90\t40\t20\t10\t5\truido";
        let t = super::parse_tsv(tsv, 1.0);
        assert_eq!(t.slice(0..99), "Hola ya\nfin");
        assert_eq!(t.rects[1], crate::geom::Rect::new(20.0, 20.0, 10.0, 10.0));
    }
}

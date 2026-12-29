//! Convertir imágenes: a otro formato o a un PDF. Lo usan Branches y la bandeja de paso.

use gtk4::gdk_pixbuf;
use std::fs;
use std::path::{Path, PathBuf};

/// Extensión de los archivos en `format` (`png`, `jpeg` o `bmp`; cualquier otro es PNG).
pub fn extension(format: &str) -> &'static str {
    match format {
        "jpeg" | "jpg" => "jpg",
        "bmp" => "bmp",
        _ => "png",
    }
}

/// Convierte `src` a `format` en `out`, sin que su lado mayor pase de `max_dim`.
pub fn convert(src: &Path, format: &str, max_dim: Option<i32>, out: &Path) -> Result<(), String> {
    let pb = gdk_pixbuf::Pixbuf::from_file(src)
        .map_err(|e| format!("No se pudo abrir la imagen: {e}"))?;
    let mut pb = pb.apply_embedded_orientation().unwrap_or(pb);

    if let Some(limit) = max_dim {
        let w = pb.width();
        let h = pb.height();
        let longest = w.max(h);
        if longest > limit && limit > 0 {
            let scale = limit as f64 / longest as f64;
            let nw = ((w as f64 * scale).round() as i32).max(1);
            let nh = ((h as f64 * scale).round() as i32).max(1);
            if let Some(scaled) = pb.scale_simple(nw, nh, gdk_pixbuf::InterpType::Bilinear) {
                pb = scaled;
            }
        }
    }

    let (kind, options): (&str, &[(&str, &str)]) = match extension(format) {
        "jpg" => ("jpeg", &[("quality", "92")]),
        other => (other, &[]),
    };
    pb.savev(out, kind, options).map_err(|e| format!("Error al convertir imagen: {e}"))
}

/// Escribe en `out` un PDF (1.4, con imágenes `/DCTDecode`) con una página por imagen. Las que no se
/// puedan leer se saltan.
pub fn images_to_pdf(image_paths: &[PathBuf], out: &Path) -> Result<(), String> {
    let mut pages: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    for img_path in image_paths {
        let Ok(pb) = gdk_pixbuf::Pixbuf::from_file(img_path) else {
            continue;
        };
        let pb = pb.apply_embedded_orientation().unwrap_or(pb);
        let w = pb.width().max(1) as u32;
        let h = pb.height().max(1) as u32;
        if let Ok(jpeg_bytes) = pb.save_to_bufferv("jpeg", &[("quality", "92")]) {
            pages.push((w, h, jpeg_bytes));
        }
    }
    if pages.is_empty() {
        return Err("No se pudieron leer las imágenes seleccionadas".to_string());
    }

    // Estructura PDF 1.4:
    // 1 = Catalog, 2 = Pages, por cada página i: (3 + 3*i) = Page, (4 + 3*i) = Content, (5 + 3*i) = Image XObject
    let mut pdf = Vec::<u8>::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = vec![0]; // objeto 0 libre

    let write_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, obj_id: usize, body: &[u8]| {
        offs.push(buf.len());
        buf.extend_from_slice(format!("{obj_id} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };

    // Obj 1: Catalog
    write_obj(
        &mut pdf,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );

    // Obj 2: Pages
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect();
    let pages_dict = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    );
    write_obj(&mut pdf, &mut offsets, 2, pages_dict.as_bytes());

    for (i, (w, h, jpeg)) in pages.iter().enumerate() {
        let page_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let img_id = 5 + i * 3;
        // Escalar a puntos PDF manteniendo relación de aspecto (máx 612×792 pt o tamaño real si menor)
        let wf = *w as f64;
        let hf = *h as f64;
        let max_pt = 792.0;
        let scale = if wf.max(hf) > max_pt {
            max_pt / wf.max(hf)
        } else {
            1.0
        };
        let pw = (wf * scale).max(1.0);
        let ph = (hf * scale).max(1.0);

        let page_body = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>"
        );
        write_obj(&mut pdf, &mut offsets, page_id, page_body.as_bytes());

        let content_stream = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
        let content_body = format!(
            "<< /Length {} >>\nstream\n{}endstream",
            content_stream.len(),
            content_stream
        );
        write_obj(&mut pdf, &mut offsets, content_id, content_body.as_bytes());

        let mut img_body = Vec::with_capacity(jpeg.len() + 180);
        img_body.extend_from_slice(
            format!(
                "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                jpeg.len()
            )
            .as_bytes(),
        );
        img_body.extend_from_slice(jpeg);
        img_body.extend_from_slice(b"\nendstream");
        write_obj(&mut pdf, &mut offsets, img_id, &img_body);
    }

    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );

    fs::write(out, pdf).map_err(|e| format!("Error al escribir PDF: {e}"))
}

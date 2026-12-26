//! Textos y documentos de oficina → PDF.
//!
//! Maquetación propia y ligera (`flow`, `slide`): enseña el contenido con su formato, no calca a
//! Word. Si LibreOffice está instalado se usa para los de oficina, que es más fiel; y es lo
//! único que abre los binarios de antes de 2007. PostScript necesita Ghostscript.

pub mod docx;
pub mod flow;
pub mod html;
pub mod odf;
pub mod sheet;
pub mod slide;
pub mod text;

use crate::formats::Format;
use crate::raster::Raster;
use crate::xml::{parse, NodeExt};
use crate::zipread::{resolve, Zip};
use crate::{Error, Result};
use flow::{Block, Section, SANS, SERIF};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Mayor tamaño de texto que se maqueta.
const MAX_TEXT: u64 = 24 << 20;

/// Familia con repuestos: las de Microsoft tienen gemelas métricas libres.
pub fn font_stack(f: &str) -> String {
    let twin = match f.to_ascii_lowercase().as_str() {
        "calibri" | "calibri light" => "Carlito, ",
        "cambria" => "Caladea, ",
        "arial" | "helvetica" => "Liberation Sans, ",
        "times new roman" | "times" => "Liberation Serif, ",
        "courier new" | "courier" => "Liberation Mono, ",
        _ => "",
    };
    let low = f.to_ascii_lowercase();
    let generic = if ["times", "cambria", "georgia", "garamond", "serif", "roman", "palatino", "book"].iter().any(|k| low.contains(k)) && !low.contains("sans") {
        SERIF
    } else if ["courier", "mono", "consol"].iter().any(|k| low.contains(k)) {
        flow::MONO
    } else {
        SANS
    };
    format!("{}, {twin}{generic}", f.replace(',', " "))
}

pub fn to_pdf(path: &Path, format: Format) -> Result<Vec<u8>> {
    let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let read = || std::fs::read(path).map_err(Error::new);
    match format {
        Format::PostScript => return ghostscript(path),
        Format::LegacyOffice => {
            return libreoffice(path).unwrap_or_else(|| Err(Error::new("Este formato antiguo de Office necesita LibreOffice instalado")));
        }
        Format::Docx | Format::Odt | Format::Xlsx | Format::Ods | Format::Pptx | Format::Odp => {
            if let Some(Ok(pdf)) = libreoffice(path) {
                return Ok(pdf);
            }
        }
        Format::IWork => return iwork(&read()?),
        _ => {
            if std::fs::metadata(path).map_err(Error::new)?.len() > MAX_TEXT {
                return Err(Error::new("El archivo de texto es demasiado grande"));
            }
        }
    }
    let data = read()?;
    let sections = match format {
        Format::Docx => docx::convert(&data)?,
        Format::Odt => odf::text(&data)?,
        Format::Xlsx => sheet::xlsx(&data)?,
        Format::Ods => odf::sheets(&data)?,
        Format::Pptx => return slide::typeset(&slide::pptx(&data)?, &title),
        Format::Odp => return slide::typeset(&odf::slides(&data)?, &title),
        Format::Csv => text::csv(&text::decode(&data)),
        Format::Rtf => text::rtf(&data),
        Format::Markdown | Format::Html => {
            let src = text::decode(&data);
            let (html, font, size) = if format == Format::Markdown { (html::markdown(&src), SANS, 11.0) } else { (src, SANS, 11.5) };
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let mut s = Section::letter(font, size);
            s.blocks = html::to_blocks(&html::parse(&html), size, &|src| local_image(&dir, src));
            vec![s]
        }
        Format::Epub => epub(&data)?,
        _ => text::plain(&text::decode(&data), &ext),
    };
    flow::typeset(&sections, &title)
}

/// Imagen junto al documento. Nunca de la red ni fuera de su carpeta.
fn local_image(dir: &Path, src: &str) -> Option<Raster> {
    let src = src.strip_prefix("file://").unwrap_or(src);
    if src.contains("://") {
        return None;
    }
    let src = glib::Uri::unescape_string(src, None).map(|s| s.to_string()).unwrap_or_else(|| src.into());
    let p = dir.join(src.split(['?', '#']).next()?).canonicalize().ok()?;
    if !p.starts_with(dir.canonicalize().ok()?) || std::fs::metadata(&p).ok()?.len() > 64 << 20 {
        return None;
    }
    crate::raster::decode_bytes(&std::fs::read(p).ok()?).ok()
}

fn epub(data: &[u8]) -> Result<Vec<Section>> {
    let zip = Zip::open(data)?;
    let bad = || Error::new("El libro está dañado");
    let container = zip.text("META-INF/container.xml").ok_or_else(bad)?;
    let opf_name = parse(&container).and_then(|d| d.root_element().all("rootfile").first().and_then(|r| r.attr("full-path")).map(str::to_owned)).ok_or_else(bad)?;
    let opf = zip.text(&opf_name).ok_or_else(bad)?;
    let d = parse(&opf).ok_or_else(bad)?;
    let root = d.root_element();
    let items: std::collections::HashMap<&str, &str> = root.all("item").iter().filter_map(|i| Some((i.attr("id")?, i.attr("href")?))).collect();
    let mut out = Vec::new();
    for r in root.all("itemref") {
        let Some(href) = r.attr("idref").and_then(|i| items.get(i)) else { continue };
        let href = glib::Uri::unescape_string(href, None).map_or_else(|| (*href).to_string(), |s| s.to_string());
        let name = resolve(&opf_name, &href);
        let Some(src) = zip.text(&name) else { continue };
        let mut s = Section::letter(SERIF, 11.5);
        (s.width, s.height) = (432.0, 648.0);
        s.margins = (50.0, 50.0, 50.0, 50.0);
        s.blocks = html::to_blocks(&html::parse(&src), s.size, &|i| docx::image(&zip, &resolve(&name, &glib::Uri::unescape_string(i, None)?)));
        if !s.blocks.iter().all(|b| matches!(b, Block::Space(_))) {
            out.push(s);
        }
    }
    if out.is_empty() { Err(bad()) } else { Ok(out) }
}

/// Pages, Numbers y Keynote guardan dentro un PDF o una imagen de lo que se vería.
fn iwork(data: &[u8]) -> Result<Vec<u8>> {
    let zip = Zip::open(data)?;
    for n in ["QuickLook/Preview.pdf", "preview.pdf"] {
        if let Some(p) = zip.read(n) {
            return Ok(p);
        }
    }
    let img = ["preview.jpg", "QuickLook/Preview.jpg", "QuickLook/Thumbnail.jpg", "preview-web.jpg"]
        .iter()
        .find_map(|n| crate::raster::decode_bytes(&zip.read(n)?).ok())
        .ok_or_else(|| Error::new("El documento de iWork no lleva vista previa dentro"))?;
    let (w, h) = (img.width as f64 * 0.75, img.height as f64 * 0.75);
    let s = Section { width: w, height: h, margins: (0.0, 0.0, 0.0, 0.0), blocks: vec![Block::Image { image: img, w, h, align: flow::Align::Left }], ..Section::letter(SANS, 10.0) };
    flow::typeset(&[s], "")
}

fn find_program(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(glib::find_program_in_path)
}

pub fn has_libreoffice() -> bool {
    find_program(&["soffice", "libreoffice"]).is_some()
}

pub fn has_ghostscript() -> bool {
    find_program(&["gs"]).is_some()
}

/// Carpeta temporal privada que se borra al acabar.
struct Staging(PathBuf);

impl Staging {
    fn new() -> Result<Self> {
        malus_de_common::sandbox::create_staging_dir(&std::env::temp_dir(), "preview").map(Self).map_err(Error::new)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `None` si no está instalado.
fn libreoffice(path: &Path) -> Option<Result<Vec<u8>>> {
    let bin = find_program(&["soffice", "libreoffice"])?;
    Some((|| {
        let dir = Staging::new()?;
        let status = Command::new("timeout")
            .args(["--kill-after=5", "90"])
            .arg(bin)
            // Perfil propio: no choca con un LibreOffice abierto ni ejecuta macros suyas.
            .arg(format!("-env:UserInstallation=file://{}/perfil", dir.0.display()))
            .args(["--headless", "--norestore", "--convert-to", "pdf", "--outdir"])
            .arg(&dir.0)
            .arg(std::path::absolute(path).map_err(Error::new)?)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map_err(Error::new)?;
        let pdf = std::fs::read_dir(&dir.0).map_err(Error::new)?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "pdf"));
        match pdf {
            Some(p) if status.success() => std::fs::read(p).map_err(Error::new),
            _ => Err(Error::new("LibreOffice no pudo convertir el documento")),
        }
    })())
}

fn ghostscript(path: &Path) -> Result<Vec<u8>> {
    let bin = find_program(&["gs"]).ok_or_else(|| Error::new("Los archivos PostScript necesitan Ghostscript instalado"))?;
    let dir = Staging::new()?;
    let out = dir.0.join("salida.pdf");
    let status = Command::new("timeout")
        .args(["--kill-after=5", "60"])
        .arg(bin)
        .args(["-dSAFER", "-dBATCH", "-dNOPAUSE", "-dEPSCrop", "-q", "-sDEVICE=pdfwrite"])
        .arg(format!("-sOutputFile={}", out.display()))
        .arg(std::path::absolute(path).map_err(Error::new)?)
        .status()
        .map_err(Error::new)?;
    if !status.success() {
        return Err(Error::new("Ghostscript no pudo leer el archivo"));
    }
    std::fs::read(out).map_err(Error::new)
}

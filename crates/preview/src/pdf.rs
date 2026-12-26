//! Lectura y escritura de la estructura de los PDF.
//!
//! Poppler dibuja; aquí se abre el archivo por dentro para sacar las anotaciones que sabemos
//! editar y para volver a escribirlo: páginas de varios orígenes en un solo árbol, giros,
//! recortes, anotaciones con su apariencia, ocultaciones de verdad y cifrado.

use crate::annot::{Align, Annot, Color, Dash, Font, Kind, Style, YELLOW};
use crate::document::{Page, PdfSource, Protection, Renderer, Source, Values};
use crate::geom::{rotate_point, unrotate_point, Point, Rect};
use crate::poppler::{self, Info, OutlineItem};
use crate::raster::Raster;
use crate::text::PageText;
use crate::{Error, Result};
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// Clave propia dentro de cada anotación, para seguir editándola tal como se hizo.
const OWN_KEY: &[u8] = b"MalusAnnot";
const RASTER_DPI: f64 = 200.0;

pub struct Opened {
    pub bytes: glib::Bytes,
    pub password: Option<String>,
    pub sizes: Vec<(f64, f64)>,
    pub labels: Vec<Option<String>>,
    pub annots: HashMap<usize, Vec<Annot>>,
    pub outline: Vec<OutlineItem>,
    pub info: Info,
    pub protection: Option<Protection>,
}

const ALL_PERMS: u32 = poppler::PERM_PRINT
    | poppler::PERM_MODIFY
    | poppler::PERM_COPY
    | poppler::PERM_ANNOTATE
    | poppler::PERM_FORMS
    | poppler::PERM_ASSEMBLE;

pub fn open(bytes: Vec<u8>, password: Option<&str>) -> Result<Opened> {
    let bytes = glib::Bytes::from_owned(bytes);
    let first = poppler::Doc::open(bytes.clone(), password)?;
    let info = first.info();
    let loaded = match password {
        Some(p) => Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password(p)),
        None => Document::load_mem(&bytes),
    };
    let encrypted = password.is_some() || loaded.as_ref().is_ok_and(|d| d.was_encrypted());
    let protection = encrypted.then(|| {
        let unlocked = info.permissions & ALL_PERMS == ALL_PERMS;
        let pass = password.map(str::to_owned);
        Protection { user: pass.clone(), owner: pass.filter(|_| unlocked), permissions: info.permissions, unlocked }
    });
    let mut out = Opened {
        bytes: bytes.clone(),
        password: password.map(str::to_owned),
        sizes: Vec::new(),
        labels: Vec::new(),
        annots: HashMap::new(),
        outline: first.outline(),
        info,
        protection,
    };
    let mut doc = first;
    match loaded {
        Ok(mut inner) if !inner.is_encrypted() => {
            let annots = extract_annots(&mut inner);
            if !annots.is_empty() || encrypted {
                let mut buf = Vec::new();
                if inner.save_to(&mut buf).is_ok() {
                    // Solo si Poppler lee lo reescrito igual de bien.
                    let clean = glib::Bytes::from_owned(buf);
                    if let Ok(d) = poppler::Doc::open(clean.clone(), None) {
                        if d.n_pages() == doc.n_pages() {
                            out.bytes = clean;
                            out.password = None;
                            out.annots = annots;
                            doc = d;
                        }
                    }
                }
            }
        }
        Ok(_) => tracing::debug!("PDF cifrado que no se pudo descifrar por dentro"),
        Err(e) => tracing::debug!("PDF que solo lee Poppler: {e}"),
    }
    let n = doc.n_pages();
    if n == 0 {
        return Err(Error::new("El PDF no tiene páginas"));
    }
    for i in 0..n {
        let p = doc.page(i);
        out.sizes.push(p.as_ref().map_or((612.0, 792.0), |p| p.size()));
        out.labels.push(p.and_then(|p| p.label()).filter(|l| !l.is_empty()));
    }
    Ok(out)
}

// ---- Geometría de una página ----

/// Paso entre el espacio del PDF (desde abajo) y el visible (desde arriba, girado y recortado).
#[derive(Debug, Clone, Copy)]
struct Geom {
    left: f64,
    top: f64,
    w: f64,
    h: f64,
    turns: u8,
}

impl Geom {
    fn to_view(self, p: Point) -> Point {
        rotate_point((p.0 - self.left, self.top - p.1), self.w, self.h, self.turns)
    }

    fn to_user(self, p: Point) -> Point {
        let q = unrotate_point(p, self.w, self.h, self.turns);
        (self.left + q.0, self.top - q.1)
    }

    fn rect_to_view(self, r: [f64; 4]) -> Rect {
        Rect::between(self.to_view((r[0], r[1])), self.to_view((r[2], r[3])))
    }

    fn rect_to_user(self, r: Rect) -> [f64; 4] {
        let q = Rect::between(self.to_user((r.x, r.y)), self.to_user((r.right(), r.bottom())));
        [q.x, q.y, q.right(), q.bottom()]
    }
}

fn numbers(doc: &Document, o: &Object) -> Vec<f64> {
    let Ok((_, Object::Array(a))) = doc.dereference(o) else { return Vec::new() };
    a.iter().filter_map(|v| doc.dereference(v).ok()?.1.as_float_f64().ok()).collect()
}

/// Atributo de página, propio o heredado del árbol.
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut id = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(v) = d.get(key) {
            return Some(v.clone());
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn box_of(doc: &Document, page: ObjectId, key: &[u8]) -> Option<[f64; 4]> {
    let n = numbers(doc, &inherited(doc, page, key)?);
    let [a, b, c, d] = n[..] else { return None };
    let r = [a.min(c), b.min(d), a.max(c), b.max(d)];
    (r[2] - r[0] > 0.5 && r[3] - r[1] > 0.5).then_some(r)
}

fn page_geom(doc: &Document, page: ObjectId) -> Geom {
    let media = box_of(doc, page, b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let crop = box_of(doc, page, b"CropBox").map_or(media, |c| {
        let r = [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])];
        if r[2] > r[0] && r[3] > r[1] { r } else { media }
    });
    let rot = inherited(doc, page, b"Rotate").and_then(|r| doc.dereference(&r).ok()?.1.as_float_f64().ok()).unwrap_or(0.0);
    Geom { left: crop[0], top: crop[3], w: crop[2] - crop[0], h: crop[3] - crop[1], turns: ((rot / 90.0).round() as i64).rem_euclid(4) as u8 }
}

// ---- Anotaciones que ya traía el archivo ----

fn extract_annots(doc: &mut Document) -> HashMap<usize, Vec<Annot>> {
    let mut out = HashMap::new();
    let pages: Vec<ObjectId> = doc.page_iter().collect();
    for (index, id) in pages.into_iter().enumerate() {
        let Some(list) = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Annots").ok()).cloned() else { continue };
        let Ok((_, Object::Array(items))) = doc.dereference(&list) else { continue };
        let items = items.clone();
        let geom = page_geom(doc, id);
        let mut found = Vec::new();
        let mut keep = Vec::new();
        for it in items {
            let parsed = doc.dereference(&it).ok().and_then(|(_, o)| o.as_dict().ok()).and_then(|d| parse_annot(doc, d, geom));
            match parsed {
                Some(a) => found.push(a),
                None => keep.push(it),
            }
        }
        if found.is_empty() {
            continue;
        }
        // Las ventanitas de las notas que ya son nuestras sobran.
        let is_popup = |o: &Object| {
            doc.dereference(o).ok().and_then(|(_, o)| o.as_dict().ok()?.get(b"Subtype").ok()?.as_name().ok()).is_some_and(|s| s == b"Popup")
        };
        keep.retain(|o| !is_popup(o));
        if let Ok(d) = doc.get_dictionary_mut(id) {
            d.set("Annots", Object::Array(keep));
        }
        out.insert(index, found);
    }
    out
}

fn text_of(doc: &Document, d: &Dictionary, key: &[u8]) -> String {
    d.get(key).ok().and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| lopdf::decode_text_string(o).ok()).unwrap_or_default()
}

fn color_of(n: &[f64], alpha: f64) -> Option<Color> {
    match *n {
        [g] => Some((g, g, g, alpha)),
        [r, g, b] => Some((r, g, b, alpha)),
        [c, m, y, k] => Some(((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k), alpha)),
        _ => None,
    }
}

fn parse_annot(doc: &Document, d: &Dictionary, g: Geom) -> Option<Annot> {
    let nums = |k: &[u8]| d.get(k).ok().map(|o| numbers(doc, o)).unwrap_or_default();
    let num = |d: &Dictionary, k: &[u8]| d.get(k).ok().and_then(|o| doc.dereference(o).ok()?.1.as_float_f64().ok());
    // Ocultas, invisibles o que solo existen como respuesta de otra.
    if num(d, b"F").is_some_and(|f| f as i64 & 0b10_0010 != 0) || d.has(b"IRT") {
        return None;
    }
    let [x0, y0, x1, y1] = nums(b"Rect")[..] else { return None };
    let rect = g.rect_to_view([x0, y0, x1, y1]);
    let author = text_of(doc, d, b"T");
    let contents = text_of(doc, d, b"Contents");
    let modified = d.get(b"M").ok().and_then(|o| o.as_str().ok()).and_then(parse_date).unwrap_or(0);

    if let Some(mut a) = d.get(OWN_KEY).ok().and_then(|o| doc.dereference(o).ok()?.1.as_str().ok()).and_then(|s| serde_json::from_slice::<Annot>(s).ok()) {
        a.id = crate::annot::next_id();
        let was = appearance_rect(&a, None);
        // Si otra app la movió, se mueve; si la cambió de tamaño, ya no es la nuestra.
        if (was.w - rect.w).abs() < 1.5 && (was.h - rect.h).abs() < 1.5 {
            a.translate(rect.x - was.x, rect.y - was.y);
            if !matches!(a.kind, Kind::Mask | Kind::Redact) {
                a.text = contents;
            }
            return Some(a);
        }
        if a.kind == Kind::Mask {
            return Some(a);
        }
    }

    let subtype = d.get(b"Subtype").ok()?.as_name().ok()?;
    let alpha = num(d, b"CA").unwrap_or(1.0);
    let color = color_of(&nums(b"C"), alpha);
    let border = d.get(b"BS").ok().and_then(|o| doc.dereference(o).ok()?.1.as_dict().ok());
    let width = border.and_then(|b| num(b, b"W")).or_else(|| nums(b"Border").get(2).copied()).unwrap_or(1.0);
    let dashed = border.and_then(|b| b.get(b"S").ok()?.as_name().ok()).is_some_and(|s| s == b"D");
    let style = Style {
        stroke: color.filter(|_| width > 0.0),
        fill: color_of(&nums(b"IC"), alpha),
        width,
        dash: if dashed { Dash::Dashed } else { Dash::Solid },
        ..Style::default()
    };
    let points = |k: &[u8]| nums(k).chunks_exact(2).map(|p| g.to_view((p[0], p[1]))).collect::<Vec<_>>();
    let inner = || {
        let rd = nums(b"RD");
        let r = if let [l, b, r, t] = rd[..] { [x0 + l, y0 + b, x1 - r, y1 - t] } else { [x0, y0, x1, y1] };
        // La nuestra dibuja el borde a caballo del marco.
        g.rect_to_view(r).inflate(-width / 2.0)
    };
    let mut a = match subtype {
        b"Highlight" | b"Underline" | b"StrikeOut" => {
            let quads: Vec<Rect> = points(b"QuadPoints").chunks_exact(4).filter_map(|q| Rect::bounding(q.iter().copied())).collect();
            let kind = match subtype {
                b"Highlight" => Kind::Highlight,
                b"Underline" => Kind::Underline,
                _ => Kind::Strike,
            };
            Annot::markup(kind, if quads.is_empty() { vec![rect] } else { quads }, color.unwrap_or(YELLOW))
        }
        b"Square" => Annot::new(Kind::Rectangle, inner(), &style),
        b"Circle" => Annot::new(Kind::Oval, inner(), &style),
        b"Line" => {
            let mut p = points(b"L");
            if p.len() != 2 {
                return None;
            }
            let ends: Vec<bool> = d
                .get(b"LE")
                .ok()
                .and_then(|o| doc.dereference(o).ok()?.1.as_array().ok())
                .map(|a| a.iter().map(|n| n.as_name().is_ok_and(|n| n.ends_with(b"Arrow"))).collect())
                .unwrap_or_default();
            let (start, end) = (ends.first() == Some(&true), ends.get(1) == Some(&true));
            if start && !end {
                p.reverse();
            }
            let mut a = Annot::new(if start || end { Kind::Arrow } else { Kind::Line }, rect, &style);
            a.points = p;
            a.sync_line_rect();
            a
        }
        b"Ink" => {
            let list = d.get(b"InkList").ok().and_then(|o| doc.dereference(o).ok()?.1.as_array().ok())?;
            let strokes: Vec<Vec<(f64, f64, f64)>> = list
                .iter()
                .map(|s| numbers(doc, s).chunks_exact(2).map(|p| g.to_view((p[0], p[1]))).map(|p| (p.0, p.1, 1.0)).collect::<Vec<_>>())
                .filter(|s: &Vec<_>| !s.is_empty())
                .collect();
            Annot::from_strokes(Kind::Sketch, &strokes, &style)?
        }
        b"FreeText" if !d.has(b"CL") => {
            let (size, ink) = parse_da(&text_of(doc, d, b"DA"));
            let align = match num(d, b"Q").unwrap_or(0.0) as i64 {
                1 => Align::Center,
                2 => Align::Right,
                _ => Align::Left,
            };
            let style = Style {
                stroke: None,
                fill: color,
                width: 0.0,
                font: Font { size: if size > 0.0 { size } else { 12.0 }, color: ink, align, ..Font::default() },
                ..Style::default()
            };
            let mut a = Annot::new(Kind::Text, rect, &style);
            a.text.clone_from(&contents);
            a
        }
        b"Text" => Annot::new(Kind::Note, rect, &Style { fill: Some(color.unwrap_or(YELLOW)), ..Style::default() }),
        _ => return None,
    };
    a.text = contents;
    a.author = author;
    a.modified = modified;
    Some(a)
}

/// Tamaño y color de una cadena `/DA` («0 0 1 rg /Helv 12 Tf»).
fn parse_da(da: &str) -> (f64, Color) {
    let (mut size, mut color, mut stack) = (12.0, (0.0, 0.0, 0.0, 1.0), Vec::<f64>::new());
    for t in da.split_whitespace() {
        match t {
            "Tf" => size = stack.last().copied().unwrap_or(size),
            "g" | "rg" | "k" => color = color_of(&stack, 1.0).unwrap_or(color),
            _ => {
                if let Ok(n) = t.parse() {
                    stack.push(n);
                }
                continue;
            }
        }
        stack.clear();
    }
    (size, color)
}

/// `D:20260131101500+02'00'` en segundos desde 1970 (sin husos: basta para ordenar y enseñar).
fn parse_date(s: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(s).ok()?.trim_start_matches("D:");
    let n = |r: std::ops::Range<usize>, d: i32| s.get(r).and_then(|v| v.parse().ok()).unwrap_or(d);
    let off = s.get(14..).filter(|z| z.starts_with(['+', '-'])).map_or(0, |z| {
        let v = z.get(1..3).and_then(|h| h.parse::<i64>().ok()).unwrap_or(0) * 3600
            + z.get(4..6).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0) * 60;
        if z.starts_with('-') { -v } else { v }
    });
    let t = glib::DateTime::from_utc(s.get(..4)?.parse().ok()?, n(4..6, 1), n(6..8, 1), n(8..10, 0), n(10..12, 0), f64::from(n(12..14, 0))).ok()?;
    Some(t.to_unix() - off)
}

fn format_date(t: i64) -> String {
    glib::DateTime::from_unix_utc(t).ok().and_then(|d| d.format("D:%Y%m%d%H%M%SZ").ok()).map(|s| s.to_string()).unwrap_or_default()
}

// ---- Escritura ----

/// Tonos que se pueden aplicar al exportar («Filtro Quartz»).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    None,
    BlackWhite,
    Blue,
    Gray,
    Darker,
    Lighter,
    Sepia,
}

impl Tone {
    pub const ALL: [Self; 7] = [Self::None, Self::BlackWhite, Self::Blue, Self::Gray, Self::Darker, Self::Lighter, Self::Sepia];

    pub fn apply(self, img: &Raster) -> Raster {
        if self == Self::None {
            return img.clone();
        }
        let mut out = img.flattened();
        let stride = out.width * 4;
        crate::raster::parallel_rows(Arc::<Vec<u8>>::make_mut(&mut out.px).as_mut_slice(), stride, |row, _| {
            for p in row.chunks_exact_mut(4) {
                let [b, g, r] = [f64::from(p[0]) / 255.0, f64::from(p[1]) / 255.0, f64::from(p[2]) / 255.0];
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let c = match self {
                    Self::BlackWhite => [f64::from(u8::from(y > 0.5)); 3],
                    Self::Blue => [0.35 + 0.65 * y, 0.12 + 0.88 * y, y],
                    Self::Gray => [y; 3],
                    Self::Darker => [b.powf(1.6), g.powf(1.6), r.powf(1.6)],
                    Self::Lighter => [b.powf(0.6), g.powf(0.6), r.powf(0.6)],
                    _ => [0.10 + 0.72 * y, 0.05 + 0.88 * y, y.powf(0.85)],
                };
                for i in 0..3 {
                    p[i] = (c[i].clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        });
        out
    }
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub protection: Option<Protection>,
    pub tone: Tone,
    /// Baja las imágenes a lo que se ve en pantalla.
    pub shrink_images: bool,
    /// Imágenes en JPEG aunque pierdan algo.
    pub jpeg_images: bool,
    /// Texto reconocido, invisible, sobre las páginas que son una imagen.
    pub embed_text: bool,
    /// Anotaciones fundidas con la página.
    pub flatten: bool,
}

/// Todo lo necesario para escribir un PDF desde otro hilo.
pub struct Job {
    pub pages: Vec<Arc<Page>>,
    pub values: Values,
    pub primary: Option<Arc<PdfSource>>,
    pub options: Options,
}

pub fn write(job: &Job) -> Result<Vec<u8>> {
    if job.pages.is_empty() {
        return Err(Error::new("El documento no tiene páginas"));
    }
    let mut w = Writer { out: Document::with_version("1.7"), sources: HashMap::new(), renderer: Renderer::new(), base: None };
    w.renderer.set_values(job.values.clone());
    let first = job.primary.clone().or_else(|| job.pages.iter().find_map(|p| if let Source::Pdf(s, _) = &p.source { Some(s.clone()) } else { None }));
    if let Some(s) = first {
        w.load(&s)?;
    }
    let mut used = HashSet::new();
    let mut kids = Vec::new();
    for p in &job.pages {
        let as_image = p.has_redactions() || job.options.tone != Tone::None || p.is_model();
        let (id, geom, scale) = match &p.source {
            Source::Pdf(s, i) if !as_image => w.pdf_page(s, *i, p, &mut used)?,
            Source::Image(_) if !as_image && !job.options.flatten => w.image_page(p, &job.options)?,
            Source::Blank(..) if !as_image => w.blank_page(p),
            _ => w.raster_page(p, &job.options)?,
        };
        let flat = as_image || job.options.flatten && p.image().is_some();
        if !flat {
            w.add_annots(id, geom, scale, p, job.options.flatten)?;
        }
        kids.push(id);
    }
    w.finish(kids, &used, &job.options)
}

struct Writer {
    out: Document,
    /// Páginas de cada origen ya metido en `out`.
    sources: HashMap<u64, Vec<ObjectId>>,
    renderer: Renderer,
    /// Catálogo del origen principal.
    base: Option<u64>,
}

fn real(v: f64) -> Object {
    Object::Real(v)
}

fn reals(v: &[f64]) -> Object {
    Object::Array(v.iter().map(|&n| real(n)).collect())
}

impl Writer {
    fn load(&mut self, src: &Arc<PdfSource>) -> Result<()> {
        if self.sources.contains_key(&src.id) {
            return Ok(());
        }
        let bytes = self.renderer.filled(src)?;
        let mut doc = match Document::load_mem(&bytes) {
            Ok(d) if !d.is_encrypted() && d.page_iter().count() == src.sizes.len() => d,
            // Estructura que solo entiende Poppler: se vuelve a dibujar en vectorial.
            _ => Document::load_mem(&self.redraw(src)?).map_err(Error::new)?,
        };
        if self.base.is_none() {
            let pages = doc.page_iter().collect();
            self.out = doc;
            self.out.version = "1.7".into();
            self.base = Some(src.id);
            self.sources.insert(src.id, pages);
            return Ok(());
        }
        doc.renumber_objects_with(self.out.max_id + 1);
        self.sources.insert(src.id, doc.page_iter().collect());
        self.out.max_id = doc.max_id;
        self.merge_forms(&doc);
        self.out.objects.append(&mut doc.objects);
        Ok(())
    }

    fn redraw(&mut self, src: &Arc<PdfSource>) -> Result<Vec<u8>> {
        let s = cairo::PdfSurface::for_stream(1.0, 1.0, Vec::<u8>::new()).map_err(Error::new)?;
        let cr = cairo::Context::new(&s).map_err(Error::new)?;
        for (i, &(w, h)) in src.sizes.iter().enumerate() {
            s.set_size(w, h).map_err(Error::new)?;
            self.renderer.paint(&cr, &Page::new(Source::Pdf(src.clone(), i)), true);
            cr.show_page().map_err(Error::new)?;
        }
        drop(cr);
        finish_stream(&s)
    }

    /// Suma los campos de otro PDF al formulario del principal.
    fn merge_forms(&mut self, other: &Document) {
        let form_of = |d: &Document| -> Option<Dictionary> {
            let f = d.catalog().ok()?.get(b"AcroForm").ok()?.clone();
            d.dereference(&f).ok()?.1.as_dict().ok().cloned()
        };
        let Some(theirs) = form_of(other) else { return };
        let fields = |d: &Document, f: &Dictionary| -> Vec<Object> {
            f.get(b"Fields").ok().and_then(|o| d.dereference(o).ok()?.1.as_array().ok()).cloned().unwrap_or_default()
        };
        let mine = form_of(&self.out);
        let mut all = mine.as_ref().map(|m| fields(&self.out, m)).unwrap_or_default();
        all.extend(fields(other, &theirs));
        let mut form = mine.unwrap_or(theirs);
        form.set("Fields", all);
        let id = self.out.add_object(form);
        if let Ok(c) = self.out.catalog_mut() {
            c.set("AcroForm", id);
        }
    }

    fn pdf_page(&mut self, src: &Arc<PdfSource>, index: usize, page: &Page, used: &mut HashSet<ObjectId>) -> Result<(ObjectId, Geom, f64)> {
        self.load(src)?;
        let id = *self.sources[&src.id].get(index).ok_or_else(|| Error::new("Página perdida"))?;
        let mut geom = page_geom(&self.out, id);
        let mut dict = self.out.get_dictionary(id).map_err(Error::new)?.clone();
        for key in [&b"Resources"[..], b"MediaBox"] {
            if let (false, Some(v)) = (dict.has(key), inherited(&self.out, id, key)) {
                dict.set(key, v);
            }
        }
        if !dict.has(b"MediaBox") {
            dict.set("MediaBox", reals(&[0.0, 0.0, 612.0, 792.0]));
        }
        if let Some(c) = page.crop {
            // `crop` va en el espacio del origen, que Poppler ya da girado.
            let [x0, y0, x1, y1] = geom.rect_to_user(c);
            geom = Geom { left: x0, top: y1, w: x1 - x0, h: y1 - y0, turns: geom.turns };
        }
        geom.turns = (geom.turns + page.rotation) % 4;
        dict.set("CropBox", reals(&[geom.left, geom.top - geom.h, geom.left + geom.w, geom.top]));
        dict.set("Rotate", i64::from(geom.turns) * 90);
        let id = if used.insert(id) {
            self.out.set_object(id, dict);
            id
        } else {
            // La misma página otra vez: copia sin los campos, que solo pueden estar en una.
            if let Some(a) = dict.get(b"Annots").ok().cloned() {
                if let Ok((_, Object::Array(items))) = self.out.dereference(&a) {
                    let keep: Vec<Object> = items.iter().filter(|o| self.subtype(o).as_deref() != Some(b"Widget")).cloned().collect();
                    dict.set("Annots", keep);
                }
            }
            let new = self.out.add_object(dict);
            used.insert(new);
            new
        };
        Ok((id, geom, 1.0))
    }

    fn subtype(&self, o: &Object) -> Option<Vec<u8>> {
        Some(self.out.dereference(o).ok()?.1.as_dict().ok()?.get(b"Subtype").ok()?.as_name().ok()?.to_vec())
    }

    fn new_page(&mut self, w: f64, h: f64, resources: Dictionary, content: Vec<u8>) -> (ObjectId, Geom) {
        let c = self.out.add_object(Stream::new(Dictionary::new(), content));
        let id = self.out.add_object(dictionary! {
            "Type" => "Page",
            "MediaBox" => reals(&[0.0, 0.0, w, h]),
            "Resources" => resources,
            "Contents" => c,
        });
        (id, Geom { left: 0.0, top: h, w, h, turns: 0 })
    }

    fn blank_page(&mut self, page: &Page) -> (ObjectId, Geom, f64) {
        let (w, h) = page.size();
        let (id, g) = self.new_page(w, h, Dictionary::new(), Vec::new());
        (id, g, 1.0)
    }

    fn image_page(&mut self, page: &Page, opt: &Options) -> Result<(ObjectId, Geom, f64)> {
        let Some(img) = page.image() else { return Err(Error::Unsupported) };
        let text = opt.embed_text.then(|| crate::ocr::recognize(img)).flatten();
        let s = page.points();
        let (id, g) = self.picture(img, page.size().0 * s, page.size().1 * s, opt, text.as_ref(), s)?;
        Ok((id, g, s))
    }

    /// Página convertida en imagen: con lo oculto borrado de verdad, pero con el resto del texto.
    fn raster_page(&mut self, page: &Page, opt: &Options) -> Result<(ObjectId, Geom, f64)> {
        let s = page.points();
        let (w, h) = page.size();
        let scale = match &page.source {
            Source::Image(r) => r.density,
            _ => (RASTER_DPI / 72.0).min(4600.0 / w.max(h)),
        };
        let img = opt.tone.apply(&self.renderer.render_page(page, scale, true)?.flattened());
        let mut text = self.renderer.text(page);
        if text.is_empty() && opt.embed_text {
            text = crate::ocr::recognize(&img).unwrap_or_default();
            text.rects.iter_mut().for_each(|r| *r = Rect::new(r.x / scale, r.y / scale, r.w / scale, r.h / scale));
        }
        let hidden: Vec<Rect> = page.annots.iter().filter(|a| a.kind == Kind::Redact).map(|a| a.rect).collect();
        hide(&mut text, &hidden);
        let (id, g) = self.picture(&img, w * s, h * s, opt, Some(&text), s)?;
        Ok((id, g, s))
    }

    fn picture(&mut self, img: &Raster, w: f64, h: f64, opt: &Options, text: Option<&PageText>, scale: f64) -> Result<(ObjectId, Geom)> {
        let small;
        let img = match opt.shrink_images {
            // 150 ppp al tamaño de la página.
            true if img.width as f64 > w * 150.0 / 72.0 * 1.1 => {
                let k = w * 150.0 / 72.0 / img.width as f64;
                small = img.resized(((img.width as f64 * k) as usize).max(1), ((img.height as f64 * k) as usize).max(1));
                &small
            }
            _ => img,
        };
        let x = self.image_object(img, opt.shrink_images || opt.jpeg_images)?;
        let mut content = format!("q {w:.4} 0 0 {h:.4} 0 0 cm /Im0 Do Q\n").into_bytes();
        let mut res = dictionary! { "XObject" => dictionary! { "Im0" => x } };
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            content.extend(invisible_text(t, scale, h));
            res.set("Font", dictionary! { "F0" => self.invisible_font() });
        }
        Ok(self.new_page(w, h, res, content))
    }

    fn image_object(&mut self, img: &Raster, lossy: bool) -> Result<ObjectId> {
        let (w, h) = (img.width as i64, img.height as i64);
        let mut dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h,
            "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8,
        };
        if img.has_alpha {
            let alpha: Vec<u8> = img.px.chunks_exact(4).map(|p| p[3]).collect();
            let mut s = Stream::new(
                dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h, "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8 },
                alpha,
            );
            let _ = s.compress();
            dict.set("SMask", self.out.add_object(s));
        }
        let rgb: Vec<u8> = img.px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let mut opaque = img.clone();
        if img.has_alpha {
            Arc::make_mut(&mut opaque.px).chunks_exact_mut(4).for_each(|p| p[3] = 255);
            opaque.has_alpha = false;
        }
        let jpeg = opaque.encode_jpeg(if lossy { 72 } else { 93 })?;
        let mut flat = Stream::new(dict.clone(), rgb);
        let _ = flat.compress();
        // Una captura o un dibujo ocupan poco sin pérdida; una foto, no.
        if (!lossy && flat.content.len() < jpeg.len() * 2) || flat.content.len() <= jpeg.len() {
            return Ok(self.out.add_object(flat));
        }
        dict.set("Filter", "DCTDecode");
        Ok(self.out.add_object(Stream::new(dict, jpeg).with_compression(false)))
    }

    /// Fuente sin dibujo: cada código de 16 bits es su propio carácter.
    fn invisible_font(&mut self) -> ObjectId {
        let cmap = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) \
            /Supplement 0 >> def /CMapName /Adobe-Identity-UCS def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange \
            1 beginbfrange <0000> <FFFF> <0000> endbfrange endcmap CMapName currentdict /CMap defineresource pop end end";
        let to_unicode = self.out.add_object(Stream::new(Dictionary::new(), cmap.as_bytes().to_vec()));
        let descriptor = self.out.add_object(dictionary! {
            "Type" => "FontDescriptor", "FontName" => "MalusInvisible", "Flags" => 4, "FontBBox" => vec![0.into(), 0.into(), 500.into(), 1000.into()],
            "ItalicAngle" => 0, "Ascent" => 800, "Descent" => -200, "CapHeight" => 700, "StemV" => 80,
        });
        let cid = self.out.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "MalusInvisible",
            "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
            "FontDescriptor" => descriptor, "DW" => 500, "CIDToGIDMap" => "Identity",
        });
        self.out.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "MalusInvisible", "Encoding" => "Identity-H",
            "DescendantFonts" => vec![cid.into()], "ToUnicode" => to_unicode,
        })
    }

    // ---- Anotaciones ----

    fn add_annots(&mut self, id: ObjectId, geom: Geom, scale: f64, page: &Page, flatten: bool) -> Result<()> {
        if page.annots.is_empty() {
            return Ok(());
        }
        let size = (page.size().0 * scale, page.size().1 * scale);
        let mut refs = Vec::new();
        let mut names = Vec::new();
        for a in &page.annots {
            let backdrop = if a.kind == Kind::Loupe {
                let r = page.size();
                let area = a.rect.intersect(&Rect::new(0.0, 0.0, r.0, r.1)).unwrap_or(a.rect);
                self.renderer.render(page, (3.0 / scale).max(1.0), area, false).ok().map(|i| (i, area))
            } else {
                None
            };
            let a = scaled(a, scale);
            let bounds = appearance_rect(&a, Some(size));
            let surface = cairo::PdfSurface::for_stream(bounds.w.max(1.0), bounds.h.max(1.0), Vec::<u8>::new()).map_err(Error::new)?;
            {
                let cr = cairo::Context::new(&surface).map_err(Error::new)?;
                cr.translate(-bounds.x, -bounds.y);
                let paint = |cr: &cairo::Context| {
                    if let Some(Ok(s)) = backdrop.as_ref().map(|b| b.0.to_surface()) {
                        let (img, area) = backdrop.as_ref().expect("comprobado");
                        cr.translate(area.x * scale, area.y * scale);
                        cr.scale(area.w * scale / img.width as f64, area.h * scale / img.height as f64);
                        let _ = cr.set_source_surface(&s, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                };
                a.draw(&cr, size, Some(&paint));
            }
            let pdf = finish_stream(&surface)?;
            // En una página girada, la apariencia gira al revés para verse derecha.
            let (sin, cos) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][usize::from(geom.turns % 4)];
            let form = self.import_form(&pdf, (bounds.w.max(1.0), bounds.h.max(1.0)), [cos, sin, -sin, cos])?;
            let rect = geom.rect_to_user(bounds);
            if flatten {
                names.push((form, bounds, geom, [cos, sin, -sin, cos]));
                continue;
            }
            refs.push(Object::Reference(self.annot_object(&a, id, geom, rect, form)?));
        }
        if !names.is_empty() {
            self.stamp(id, &names)?;
            return Ok(());
        }
        let old = self.out.get_dictionary(id).ok().and_then(|d| d.get(b"Annots").ok()).cloned();
        let mut all = old.and_then(|o| self.out.dereference(&o).ok()?.1.as_array().ok().cloned()).unwrap_or_default();
        all.extend(refs);
        self.out.get_dictionary_mut(id).map_err(Error::new)?.set("Annots", all);
        Ok(())
    }

    /// Pinta las apariencias dentro del contenido de la página.
    fn stamp(&mut self, id: ObjectId, forms: &[(ObjectId, Rect, Geom, [f64; 4])]) -> Result<()> {
        let mut ops = String::from("\nQ\n");
        let mut dict = self.out.get_dictionary(id).map_err(Error::new)?.clone();
        let own = |doc: &Document, d: &Dictionary, k: &[u8]| -> Dictionary {
            d.get(k).ok().and_then(|o| doc.dereference(o).ok()?.1.as_dict().ok()).cloned().unwrap_or_default()
        };
        let mut res = own(&self.out, &dict, b"Resources");
        let mut xo = own(&self.out, &res, b"XObject");
        for (i, (form, b, g, m)) in forms.iter().enumerate() {
            // La matriz del propio formulario ya gira; falta llevar su esquina a su sitio.
            let [x0, y0, ..] = g.rect_to_user(*b);
            let corners = [(0.0, 0.0), (b.w, 0.0), (0.0, b.h), (b.w, b.h)].map(|p| (m[0] * p.0 + m[2] * p.1, m[1] * p.0 + m[3] * p.1));
            let min = corners.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.0), a.1.min(p.1)));
            xo.set(format!("MalusA{i}"), *form);
            ops += &format!("q 1 0 0 1 {:.4} {:.4} cm /MalusA{i} Do Q\n", x0 - min.0, y0 - min.1);
        }
        res.set("XObject", xo);
        dict.set("Resources", res);
        let before = self.out.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()));
        let after = self.out.add_object(Stream::new(Dictionary::new(), ops.into_bytes()));
        let mut contents = vec![Object::Reference(before)];
        match dict.get(b"Contents").ok().cloned() {
            Some(Object::Array(a)) => contents.extend(a),
            Some(Object::Reference(r)) => match self.out.get_object(r) {
                Ok(Object::Array(a)) => contents.extend(a.clone()),
                _ => contents.push(Object::Reference(r)),
            },
            _ => {}
        }
        contents.push(Object::Reference(after));
        dict.set("Contents", contents);
        self.out.set_object(id, dict);
        Ok(())
    }

    /// Mete la primera página de un PDF de Cairo como formulario reutilizable.
    fn import_form(&mut self, pdf: &[u8], size: (f64, f64), m: [f64; 4]) -> Result<ObjectId> {
        let mut sub = Document::load_mem(pdf).map_err(Error::new)?;
        sub.renumber_objects_with(self.out.max_id + 1);
        let page = sub.page_iter().next().ok_or_else(|| Error::new("Apariencia vacía"))?;
        let content = sub.get_page_content(page);
        let resources = inherited(&sub, page, b"Resources").unwrap_or_else(|| Dictionary::new().into());
        self.out.max_id = sub.max_id;
        self.out.objects.append(&mut sub.objects);
        let mut s = Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
                "BBox" => reals(&[0.0, 0.0, size.0, size.1]),
                "Matrix" => reals(&[m[0], m[1], m[2], m[3], 0.0, 0.0]),
                "Resources" => resources,
            },
            content,
        );
        let _ = s.compress();
        Ok(self.out.add_object(s))
    }

    fn annot_object(&mut self, a: &Annot, page: ObjectId, g: Geom, rect: [f64; 4], form: ObjectId) -> Result<ObjectId> {
        let rgb = |c: Color| reals(&[c.0, c.1, c.2]);
        let user = |p: &Point| {
            let q = g.to_user(*p);
            [q.0, q.1]
        };
        let mut d = dictionary! {
            "Type" => "Annot", "Rect" => reals(&rect), "P" => page, "F" => 4,
            "AP" => dictionary! { "N" => form },
            "Contents" => lopdf::text_string(&a.text),
            "M" => Object::string_literal(format_date(a.modified)),
            "NM" => Object::string_literal(format!("malus-{}-{}", a.modified, a.id)),
            "MalusAnnot" => Object::string_literal(serde_json::to_string(a).map_err(Error::new)?),
        };
        if !a.author.is_empty() {
            d.set("T", lopdf::text_string(&a.author));
        }
        let s = &a.style;
        if let Some(c) = s.stroke {
            d.set("C", rgb(c));
            if c.3 < 1.0 {
                d.set("CA", real(c.3));
            }
        }
        let fill = |d: &mut Dictionary| {
            if let Some(c) = s.fill {
                d.set("IC", rgb(c));
            }
        };
        let subtype = match a.kind {
            Kind::Highlight | Kind::Underline | Kind::Strike => {
                // Orden de los vértices que usan todos: arriba izq., arriba der., abajo izq., abajo der.
                let q: Vec<f64> = a
                    .quads
                    .iter()
                    .flat_map(|q| [(q.x, q.y), (q.right(), q.y), (q.x, q.bottom()), (q.right(), q.bottom())])
                    .flat_map(|p| user(&p))
                    .collect();
                d.set("QuadPoints", reals(&q));
                match a.kind {
                    Kind::Highlight => "Highlight",
                    Kind::Underline => "Underline",
                    _ => "StrikeOut",
                }
            }
            Kind::Rectangle | Kind::RoundedRectangle => {
                fill(&mut d);
                "Square"
            }
            Kind::Oval => {
                fill(&mut d);
                "Circle"
            }
            Kind::Line | Kind::Arrow => {
                d.set("L", reals(&a.points.iter().take(2).flat_map(user).collect::<Vec<_>>()));
                if a.kind == Kind::Arrow {
                    d.set("LE", vec!["None".into(), "ClosedArrow".into()]);
                }
                "Line"
            }
            Kind::Sketch | Kind::Draw => {
                let list: Vec<Object> = a
                    .strokes
                    .iter()
                    .map(|s| reals(&s.iter().flat_map(|p| user(&(a.rect.x + p.0 * a.rect.w, a.rect.y + p.1 * a.rect.h))).collect::<Vec<_>>()))
                    .collect();
                d.set("InkList", list);
                "Ink"
            }
            Kind::Text | Kind::Bubble => {
                let c = s.font.color;
                d.set("DA", Object::string_literal(format!("{:.3} {:.3} {:.3} rg /Helv {:.2} Tf", c.0, c.1, c.2, s.font.size)));
                d.set("Q", match s.font.align { Align::Center => 1, Align::Right => 2, _ => 0 });
                // En un cuadro de texto, `C` es el fondo.
                d.remove(b"C");
                if let Some(c) = s.fill {
                    d.set("C", rgb(c));
                }
                "FreeText"
            }
            Kind::Note => {
                d.set("Name", "Comment");
                d.set("C", rgb(s.fill.unwrap_or(YELLOW)));
                "Text"
            }
            _ => "Stamp",
        };
        d.set("Subtype", subtype);
        if matches!(a.kind, Kind::Rectangle | Kind::RoundedRectangle | Kind::Oval | Kind::Line | Kind::Arrow | Kind::Sketch | Kind::Draw) {
            let mut b = dictionary! { "Type" => "Border", "W" => real(s.width), "S" => if s.dash == Dash::Dashed { "D" } else { "S" } };
            if s.dash == Dash::Dashed {
                b.set("D", reals(&[s.width * 3.0 + 1.0, s.width * 2.5 + 1.0]));
            }
            d.set("BS", b);
        }
        Ok(self.out.add_object(d))
    }

    // ---- Cierre ----

    fn finish(mut self, kids: Vec<ObjectId>, used: &HashSet<ObjectId>, opt: &Options) -> Result<Vec<u8>> {
        // Las páginas que ya no están se borran del todo: un enlace o el índice no las reviven.
        let gone: Vec<ObjectId> = self.sources.values().flatten().filter(|id| !used.contains(id)).copied().collect();
        let mut widgets = HashSet::new();
        for id in &gone {
            if let Some(a) = self.out.get_dictionary(*id).ok().and_then(|d| d.get(b"Annots").ok()) {
                if let Ok((_, Object::Array(items))) = self.out.dereference(a) {
                    widgets.extend(items.iter().filter_map(|o| o.as_reference().ok()));
                }
            }
        }
        self.drop_fields(&widgets);
        for id in gone.iter().chain(&widgets) {
            self.out.objects.remove(id);
        }

        let count = kids.len() as i64;
        let root = self.out.add_object(dictionary! {
            "Type" => "Pages", "Count" => count, "Kids" => kids.iter().map(|&k| k.into()).collect::<Vec<Object>>(),
        });
        for k in kids {
            self.out.get_dictionary_mut(k).map_err(Error::new)?.set("Parent", root);
        }
        if let Ok(c) = self.out.catalog_mut() {
            c.set("Pages", root);
            // Etiquetas de página que ya no cuadran.
            if !gone.is_empty() {
                c.remove(b"PageLabels");
            }
        } else {
            let c = self.out.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
            self.out.trailer.set("Root", c);
        }
        self.stamp_info();
        self.out.prune_objects();
        if opt.shrink_images || opt.jpeg_images {
            recompress_images(&mut self.out, opt.shrink_images);
        }
        if let Some(p) = opt.protection.as_ref().filter(|p| p.user.is_some() || p.owner.is_some()) {
            encrypt(&mut self.out, p)?;
        } else {
            self.out.trailer.remove(b"Encrypt");
        }
        self.out.compress();
        let mut buf = Vec::new();
        self.out.save_to(&mut buf).map_err(Error::new)?;
        Ok(buf)
    }

    fn drop_fields(&mut self, gone: &HashSet<ObjectId>) {
        fn keep(doc: &mut Document, list: Vec<Object>, gone: &HashSet<ObjectId>, depth: usize) -> Vec<Object> {
            list.into_iter()
                .filter(|o| {
                    let Ok(id) = o.as_reference() else { return true };
                    if gone.contains(&id) {
                        return false;
                    }
                    let kids = doc.get_dictionary(id).ok().and_then(|d| d.get(b"Kids").ok()).and_then(|k| doc.dereference(k).ok()?.1.as_array().ok()).cloned();
                    let Some(kids) = kids.filter(|_| depth < 32) else { return true };
                    let left = keep(doc, kids, gone, depth + 1);
                    let any = !left.is_empty();
                    if let Ok(d) = doc.get_dictionary_mut(id) {
                        d.set("Kids", left);
                    }
                    any
                })
                .collect()
        }
        if gone.is_empty() {
            return;
        }
        let Some(form) = self.out.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()).cloned() else { return };
        let Some(mut form) = self.out.dereference(&form).ok().and_then(|f| f.1.as_dict().ok()).cloned() else { return };
        let list = form.get(b"Fields").ok().and_then(|f| self.out.dereference(f).ok()?.1.as_array().ok()).cloned().unwrap_or_default();
        let left = keep(&mut self.out, list, gone, 0);
        form.set("Fields", left);
        let id = self.out.add_object(form);
        if let Ok(c) = self.out.catalog_mut() {
            c.set("AcroForm", id);
        }
    }

    fn stamp_info(&mut self) {
        let old = self.out.trailer.get(b"Info").ok().cloned();
        let mut info = old.and_then(|o| self.out.dereference(&o).ok()?.1.as_dict().ok().cloned()).unwrap_or_default();
        info.set("Producer", Object::string_literal("Malus DE Vista Previa"));
        let now = Object::string_literal(format_date(crate::annot::now()));
        if !info.has(b"CreationDate") {
            info.set("CreationDate", now.clone());
        }
        info.set("ModDate", now);
        let id = self.out.add_object(info);
        self.out.trailer.set("Info", id);
    }
}

fn finish_stream(s: &cairo::PdfSurface) -> Result<Vec<u8>> {
    let out = s.finish_output_stream().map_err(|e| Error::new(e.error))?;
    out.downcast::<Vec<u8>>().map(|b| *b).map_err(|_| Error::new("PDF vacío"))
}

/// Lo que cubre la apariencia. La máscara oscurece toda la página.
fn appearance_rect(a: &Annot, page: Option<(f64, f64)>) -> Rect {
    match (a.kind, page) {
        (Kind::Mask, Some((w, h))) => Rect::new(0.0, 0.0, w, h),
        _ => a.bounds(),
    }
}

fn scaled(a: &Annot, s: f64) -> Annot {
    let mut a = a.clone();
    if (s - 1.0).abs() > 1e-9 {
        a.map(|p| (p.0 * s, p.1 * s));
        a.style.width *= s;
        a.style.font.size *= s;
    }
    a
}

/// Quita del texto lo que toca una zona ocultada.
fn hide(text: &mut PageText, zones: &[Rect]) {
    if zones.is_empty() {
        return;
    }
    for (c, r) in text.chars.iter_mut().zip(&mut text.rects) {
        // Margen del 8 %: las cajas de los caracteres vecinos se pisan un poco.
        let core = r.inflate(-(r.w.min(r.h) * 0.08));
        if *c != '\n' && zones.iter().any(|z| z.intersect(&core).is_some_and(|i| i.w > 0.0 && i.h > 0.0)) {
            *c = '\n';
            *r = Rect::default();
        }
    }
}

/// Texto en modo 3 (ni relleno ni trazo), palabra a palabra, a lo ancho de su caja.
fn invisible_text(t: &PageText, scale: f64, page_h: f64) -> Vec<u8> {
    let mut out = String::from("BT 3 Tr\n");
    let mut i = 0;
    while i < t.chars.len() {
        if t.chars[i].is_whitespace() || t.rects[i].is_empty() {
            i += 1;
            continue;
        }
        let from = i;
        let mut r = t.rects[i];
        while i < t.chars.len() && !t.chars[i].is_whitespace() && !t.rects[i].is_empty() {
            let q = t.rects[i];
            // Un salto de renglón sin espacio (guion partido) también corta.
            if (q.center().1 - r.center().1).abs() > r.h * 0.6 {
                break;
            }
            r = r.union(&q);
            i += 1;
        }
        let mut codes: Vec<u16> = t.chars[from..i].iter().filter_map(|&c| u16::try_from(c as u32).ok()).collect();
        if codes.is_empty() {
            continue;
        }
        let word = codes.len();
        if t.chars.get(i) == Some(&' ') {
            codes.push(32);
        }
        let size = (r.h * scale).max(0.5);
        let stretch = 100.0 * r.w * scale / (0.5 * size * word as f64);
        out += &format!("/F0 {size:.3} Tf {stretch:.3} Tz 1 0 0 1 {:.3} {:.3} Tm <", r.x * scale, page_h - r.bottom() * scale + size * 0.2);
        codes.iter().for_each(|c| out += &format!("{c:04X}"));
        out += "> Tj\n";
    }
    out += "ET\n";
    out.into_bytes()
}

fn recompress_images(doc: &mut Document, shrink: bool) {
    const MAX_SIDE: usize = 1600;
    let ids: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").is_ok_and(|t| t.as_name().is_ok_and(|n| n == b"Image"))))
        .map(|(id, _)| *id)
        .collect();
    for id in ids {
        let Some((img, old)) = doc.get_object(id).ok().and_then(|o| o.as_stream().ok()).and_then(|s| Some((decode_image(doc, s)?, s.content.len()))) else {
            continue;
        };
        let side = img.width.max(img.height);
        let k = if shrink { (MAX_SIDE as f64 / side as f64).min(1.0) } else { 1.0 };
        let img = if k < 1.0 { img.resized((img.width as f64 * k) as usize, (img.height as f64 * k) as usize) } else { img };
        let Ok(jpeg) = img.encode_jpeg(if shrink { 62 } else { 80 }) else { continue };
        if jpeg.len() >= old {
            continue;
        }
        if let Some(s) = doc.get_object_mut(id).ok().and_then(|o| o.as_stream_mut().ok()) {
            s.dict.set("Width", img.width as i64);
            s.dict.set("Height", img.height as i64);
            s.dict.set("ColorSpace", "DeviceRGB");
            s.dict.set("BitsPerComponent", 8);
            s.dict.set("Filter", "DCTDecode");
            s.dict.remove(b"DecodeParms");
            s.dict.remove(b"Decode");
            s.set_content(jpeg);
            s.allows_compression = false;
        }
    }
}

/// Imágenes de 8 bits en gris o RGB y JPEG; el resto (CMYK, 1 bit, JBIG2…) se deja como está.
fn decode_image(doc: &Document, s: &Stream) -> Option<Raster> {
    let int = |k: &[u8]| s.dict.get(k).ok().and_then(|o| doc.dereference(o).ok()?.1.as_i64().ok());
    let (w, h) = (usize::try_from(int(b"Width")?).ok()?, usize::try_from(int(b"Height")?).ok()?);
    // Con máscara de color o rangos raros, mejor no tocar. Las pequeñas no compensan.
    if s.dict.has(b"Decode") || s.dict.get(b"Mask").is_ok_and(|m| m.as_array().is_ok()) || w * h < 10_000 || w * h > 120_000_000 {
        return None;
    }
    let filters = s.filters().unwrap_or_default();
    let comps = match doc.dereference(s.dict.get(b"ColorSpace").ok()?).ok()?.1 {
        Object::Name(n) if n == b"DeviceRGB" => 3,
        Object::Name(n) if n == b"DeviceGray" => 1,
        Object::Array(a) if a.first().is_some_and(|n| n.as_name().is_ok_and(|n| n == b"ICCBased")) => {
            let p = doc.dereference(a.get(1)?).ok()?.1.as_stream().ok()?;
            p.dict.get(b"N").ok()?.as_i64().ok()?
        }
        _ => return None,
    };
    if filters.last() == Some(&&b"DCTDecode"[..]) {
        return (comps != 4 && filters.len() == 1).then(|| crate::raster::decode_bytes(&s.content).ok()).flatten();
    }
    if int(b"BitsPerComponent") != Some(8) || !matches!(comps, 1 | 3) || filters.iter().any(|f| *f != b"FlateDecode" && *f != b"LZWDecode") {
        return None;
    }
    let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    let n = comps as usize;
    let px: Vec<u8> = data
        .get(..w * h * n)?
        .chunks_exact(n)
        .flat_map(|p| if n == 1 { [p[0], p[0], p[0], 255] } else { [p[2], p[1], p[0], 255] })
        .collect();
    Some(Raster::new(w, h, px))
}

fn encrypt(doc: &mut Document, p: &Protection) -> Result<()> {
    use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    let mut perms = Permissions::COPYABLE_FOR_ACCESSIBILITY;
    for (ours, theirs) in [
        (poppler::PERM_PRINT, Permissions::PRINTABLE | Permissions::PRINTABLE_IN_HIGH_QUALITY),
        (poppler::PERM_MODIFY, Permissions::MODIFIABLE),
        (poppler::PERM_COPY, Permissions::COPYABLE),
        (poppler::PERM_ANNOTATE, Permissions::ANNOTABLE),
        (poppler::PERM_FORMS, Permissions::FILLABLE),
        (poppler::PERM_ASSEMBLE, Permissions::ASSEMBLABLE),
    ] {
        if p.permissions & ours != 0 {
            perms |= theirs;
        }
    }
    let mut key = [0u8; 32];
    // SAFETY: búfer propio del tamaño indicado.
    if unsafe { libc::getrandom(key.as_mut_ptr().cast(), key.len(), 0) } != key.len() as isize {
        return Err(Error::new("No hay números aleatorios"));
    }
    let user = p.user.clone().unwrap_or_default();
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let version = EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: p.owner.as_deref().unwrap_or(&user),
        user_password: &user,
        permissions: perms,
    };
    // El cifrado necesita el identificador del archivo.
    if !doc.trailer.has(b"ID") {
        let id = Object::String(key[..16].iter().map(|b| b ^ 0x5A).collect(), lopdf::StringFormat::Hexadecimal);
        doc.trailer.set("ID", vec![id.clone(), id]);
    }
    doc.compress();
    let state = EncryptionState::try_from(version).map_err(Error::new)?;
    doc.trailer.remove(b"Encrypt");
    doc.encrypt(&state).map_err(Error::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{DocKind, Document as Doc};
    use crate::formats::Format;

    /// PDF de prueba con texto, `n` páginas.
    fn sample(n: usize) -> Vec<u8> {
        let s = cairo::PdfSurface::for_stream(200.0, 300.0, Vec::<u8>::new()).unwrap();
        let cr = cairo::Context::new(&s).unwrap();
        for i in 0..n {
            cr.set_font_size(20.0);
            cr.move_to(20.0, 50.0);
            cr.show_text(&format!("Hola secreto {}", i + 1)).unwrap();
            cr.show_page().unwrap();
        }
        drop(cr);
        finish_stream(&s).unwrap()
    }

    fn open_doc(b: Vec<u8>, pass: Option<&str>) -> Doc {
        Doc::from_pdf(b, pass, DocKind::Pdf, Format::Pdf).unwrap()
    }

    fn save(d: &Doc, options: Options) -> Vec<u8> {
        write(&Job { pages: d.pages.clone(), values: d.values.clone(), primary: d.primary.clone(), options }).unwrap()
    }

    fn text(d: &Doc, i: usize) -> String {
        Renderer::new().text(&d.pages[i]).chars.into_iter().collect()
    }

    #[test]
    fn annotations_come_back_editable_on_a_turned_page() {
        let mut d = open_doc(sample(2), None);
        let id = d.pages[0].id;
        let p = d.page_mut(id).unwrap();
        p.rotate(1);
        let style = Style { stroke: Some((1.0, 0.0, 0.0, 1.0)), fill: Some((0.0, 0.0, 1.0, 1.0)), ..Style::default() };
        p.annots.push(Annot::new(Kind::Rectangle, Rect::new(200.0, 100.0, 60.0, 40.0), &style));
        p.annots.push(Annot::markup(Kind::Highlight, vec![Rect::new(10.0, 150.0, 50.0, 20.0)], YELLOW));
        let mut note = Annot::new(Kind::Note, Rect::new(20.0, 20.0, 1.0, 1.0), &Style::default());
        note.text = "¿Qué tal?".into();
        p.annots.push(note);
        let before = d.pages[0].annots.clone();
        let bytes = save(&d, Options::default());

        // Otra app lo ve bien: Poppler dibuja las apariencias en su sitio.
        let raw = poppler::Doc::open(glib::Bytes::from(&bytes), None).unwrap();
        let s = cairo::ImageSurface::create(cairo::Format::ARgb32, 300, 200).unwrap();
        let cr = cairo::Context::new(&s).unwrap();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.paint().unwrap();
        raw.page(0).unwrap().render(&cr);
        drop(cr);
        let r = Raster::from_surface(s).unwrap();
        assert_eq!(r.pixel(230, 120), [255, 0, 0, 255], "relleno azul");
        assert_eq!(r.pixel(200, 120), [0, 0, 255, 255], "borde rojo");
        let hl = r.pixel(30, 160);
        assert!(hl[0] < 120 && hl[2] > 240, "resaltado {hl:?}");

        let again = open_doc(bytes, None);
        assert_eq!(again.pages[0].size(), (300.0, 200.0));
        assert_eq!(again.pages[0].annots.len(), 3);
        for (a, b) in before.iter().zip(&again.pages[0].annots) {
            assert_eq!(a.kind, b.kind);
            assert!((a.rect.x - b.rect.x).abs() < 0.01 && (a.rect.y - b.rect.y).abs() < 0.01, "{a:?} {b:?}");
            assert_eq!(a.text, b.text);
        }
        // Y ya no están en lo que dibuja Poppler: no salen dos veces.
        let r = Renderer::new().render_page(&again.pages[0], 1.0, false).unwrap();
        assert_eq!(r.pixel(230, 120), [255, 255, 255, 255]);
    }

    #[test]
    fn redaction_removes_the_text_for_good() {
        let mut d = open_doc(sample(1), None);
        let t = Renderer::new().text(&d.pages[0]);
        let word = t.find("secreto", false)[0].clone();
        let zone = t.range_rects(word)[0];
        let id = d.pages[0].id;
        d.page_mut(id).unwrap().annots.push(Annot::new(Kind::Redact, zone, &Style::default()));
        let bytes = save(&d, Options::default());
        let again = open_doc(bytes.clone(), None);
        let s = text(&again, 0);
        assert!(s.contains("Hola") && !s.contains("secreto") && !s.contains("ecret"), "{s:?}");
        // Ni rastro del contenido original en ningún objeto.
        let raw = Document::load_mem(&bytes).unwrap();
        assert!(raw.objects.values().all(|o| o.as_dict().map_or(true, |d| !d.has(b"FontFile2") && !d.has(b"FontFile3"))));
    }

    #[test]
    fn pages_from_several_sources_and_kinds() {
        let mut d = open_doc(sample(3), None);
        let other = open_doc(sample(2), None);
        let ids = [d.pages[0].id];
        d.remove_pages(&ids);
        d.insert_pages(1, vec![other.pages[1].clone()], &other.values);
        d.insert_pages(9, vec![Arc::new(Page::new(Source::Image(Raster::filled(144, 72, [0, 200, 0, 255]))))], &Values::new());
        d.insert_blank(0);
        let same = d.pages[1].clone();
        d.insert_pages(9, vec![same], &Values::new());
        let again = open_doc(save(&d, Options::default()), None);
        let got: Vec<String> = (0..again.pages.len()).map(|i| text(&again, i).trim().to_string()).collect();
        assert_eq!(got, ["", "Hola secreto 2", "Hola secreto 2", "Hola secreto 3", "", "Hola secreto 2"]);
        assert_eq!(again.pages[4].size(), (144.0, 72.0));
    }

    #[test]
    fn encrypted_with_permissions() {
        let d = open_doc(sample(1), None);
        let p = Protection { user: Some("abre".into()), owner: Some("manda".into()), permissions: poppler::PERM_PRINT, unlocked: true };
        let bytes = save(&d, Options { protection: Some(p), ..Options::default() });
        assert!(matches!(open(bytes.clone(), None), Err(Error::Password)));
        assert!(matches!(open(bytes.clone(), Some("mal")), Err(Error::Password)));
        let d = open_doc(bytes.clone(), Some("abre"));
        assert!(d.allows(poppler::PERM_PRINT) && !d.allows(poppler::PERM_COPY));
        assert!(text(&d, 0).contains("Hola"));
        let d = open_doc(bytes, Some("manda"));
        assert!(d.allows(poppler::PERM_COPY));
    }

    #[test]
    fn crop_survives_saving() {
        let mut d = open_doc(sample(1), None);
        let id = d.pages[0].id;
        assert!(d.page_mut(id).unwrap().crop_to(Rect::new(10.0, 20.0, 100.0, 60.0)));
        let again = open_doc(save(&d, Options::default()), None);
        assert_eq!(again.pages[0].size(), (100.0, 60.0));
        let r = Renderer::new().text(&again.pages[0]).rects[0];
        assert!((r.x - 10.0).abs() < 3.0, "{r:?}");
    }

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(parse_date(format_date(1_700_000_000).as_bytes()), Some(1_700_000_000));
        assert_eq!(parse_date(b"D:20200101020000+02'00'"), Some(1_577_836_800));
    }
}

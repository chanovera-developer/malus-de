//! El documento: una lista de páginas de cualquier origen, con sus anotaciones y su historial.
//!
//! Cada página se maneja en su espacio **visible**: puntos (o píxeles lógicos en una imagen)
//! desde arriba a la izquierda, ya recortada y girada. Las anotaciones, el texto, los enlaces y
//! los campos se dan siempre en ese espacio; solo [`Page::base_to_visible`] sabe pasar del
//! espacio del origen al visible.

use crate::annot::{next_id, Annot, Kind};
use crate::formats::{detect, Format};
use crate::geom::{rotate_point, unrotate_point, Point, Rect};
use crate::model::{Scene, View};
use crate::poppler::{self, Field, FieldValue, Info, Link, LinkTarget, OutlineItem};
use crate::raster::{Adjust, Raster};
use crate::text::PageText;
use crate::{convert, pdf, raster, Error, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Pasos que se pueden deshacer.
const MAX_UNDO: usize = 100;

/// Un PDF abierto, del que salen páginas.
pub struct PdfSource {
    pub id: u64,
    /// Bytes que lee Poppler: sin cifrar y sin las anotaciones que ya son nuestras.
    pub bytes: glib::Bytes,
    /// Solo si no se pudo descifrar al abrir.
    pub password: Option<String>,
    pub sizes: Vec<(f64, f64)>,
}

impl std::fmt::Debug for PdfSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PdfSource({}, {} páginas)", self.id, self.sizes.len())
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    Pdf(Arc<PdfSource>, usize),
    Image(Raster),
    Blank(f64, f64),
    Model(Arc<Scene>, View),
}

#[derive(Clone, Debug)]
pub struct Page {
    pub id: u64,
    pub source: Source,
    /// Cuartos de vuelta hacia la derecha añadidos aquí (las imágenes se giran de verdad).
    pub rotation: u8,
    /// Recorte, en el espacio del origen.
    pub crop: Option<Rect>,
    pub annots: Vec<Annot>,
    pub label: Option<String>,
}

impl Page {
    pub fn new(source: Source) -> Self {
        Self { id: next_id(), source, rotation: 0, crop: None, annots: Vec::new(), label: None }
    }

    pub fn image(&self) -> Option<&Raster> {
        if let Source::Image(r) = &self.source { Some(r) } else { None }
    }

    pub fn is_model(&self) -> bool {
        matches!(self.source, Source::Model(..))
    }

    /// Tamaño del origen, sin recorte ni giro.
    pub fn base_size(&self) -> (f64, f64) {
        match &self.source {
            Source::Pdf(p, i) => p.sizes.get(*i).copied().unwrap_or((612.0, 792.0)),
            Source::Image(r) => r.logical(),
            Source::Blank(w, h) => (*w, *h),
            Source::Model(..) => (960.0, 720.0),
        }
    }

    fn crop_rect(&self) -> Rect {
        let (w, h) = self.base_size();
        self.crop.unwrap_or(Rect::new(0.0, 0.0, w, h))
    }

    /// Tamaño visible.
    pub fn size(&self) -> (f64, f64) {
        let c = self.crop_rect();
        if self.rotation % 2 == 1 { (c.h, c.w) } else { (c.w, c.h) }
    }

    /// Puntos tipográficos por unidad de página: 1, salvo en imágenes con su resolución.
    pub fn points(&self) -> f64 {
        self.image().map_or(1.0, |r| 72.0 * r.density / r.dpi.max(1.0) / r.density)
    }

    /// Escala con la que nacen las anotaciones: en una foto de 6000 px, un trazo de 3 no se ve.
    pub fn unit(&self) -> f64 {
        let (w, h) = self.size();
        if self.image().is_some() { (w.max(h) / 1000.0).max(1.0) } else { 1.0 }
    }

    pub fn base_to_visible(&self, p: Point) -> Point {
        let c = self.crop_rect();
        rotate_point((p.0 - c.x, p.1 - c.y), c.w, c.h, self.rotation)
    }

    pub fn visible_to_base(&self, p: Point) -> Point {
        let c = self.crop_rect();
        let q = unrotate_point(p, c.w, c.h, self.rotation);
        (q.0 + c.x, q.1 + c.y)
    }

    fn rect_to_visible(&self, r: Rect) -> Rect {
        Rect::between(self.base_to_visible((r.x, r.y)), self.base_to_visible((r.right(), r.bottom())))
    }

    /// Transforma el contexto para dibujar en el espacio del origen.
    pub fn apply_transform(&self, cr: &cairo::Context) {
        let c = self.crop_rect();
        match self.rotation % 4 {
            1 => {
                cr.translate(c.h, 0.0);
                cr.rotate(std::f64::consts::FRAC_PI_2);
            }
            2 => {
                cr.translate(c.w, c.h);
                cr.rotate(std::f64::consts::PI);
            }
            3 => {
                cr.translate(0.0, c.w);
                cr.rotate(-std::f64::consts::FRAC_PI_2);
            }
            _ => {}
        }
        cr.translate(-c.x, -c.y);
    }

    pub fn rotate(&mut self, turns: u8) {
        let (w, h) = self.size();
        for a in &mut self.annots {
            a.map(|p| rotate_point(p, w, h, turns));
        }
        match &mut self.source {
            Source::Image(r) => *r = r.rotated(turns),
            Source::Model(..) => {}
            _ => self.rotation = (self.rotation + turns) % 4,
        }
    }

    /// Solo las imágenes se voltean.
    pub fn flip(&mut self, horizontal: bool) {
        let (w, h) = self.size();
        if let Source::Image(r) = &mut self.source {
            *r = r.flipped(horizontal);
            for a in &mut self.annots {
                a.map(|p| if horizontal { (w - p.0, p.1) } else { (p.0, h - p.1) });
            }
        }
    }

    /// Recorta a `r` (espacio visible). `false` si no queda nada.
    pub fn crop_to(&mut self, r: Rect) -> bool {
        let (w, h) = self.size();
        let Some(r) = r.intersect(&Rect::new(0.0, 0.0, w, h)).filter(|r| r.w >= 1.0 && r.h >= 1.0) else { return false };
        let mut offset = (r.x, r.y);
        let base = Rect::between(self.visible_to_base((r.x, r.y)), self.visible_to_base((r.right(), r.bottom())));
        match &mut self.source {
            Source::Image(img) => {
                let d = img.density;
                // A píxeles enteros, para que las anotaciones no se corran.
                let px = Rect::between(((r.x * d).round(), (r.y * d).round()), ((r.right() * d).round(), (r.bottom() * d).round()));
                let Some(c) = img.cropped(px) else { return false };
                offset = (px.x / d, px.y / d);
                *img = c;
            }
            Source::Model(..) => return false,
            _ => self.crop = Some(base),
        }
        for a in &mut self.annots {
            a.translate(-offset.0, -offset.1);
        }
        true
    }

    /// Cambia el tamaño en píxeles de una imagen.
    pub fn resize(&mut self, w: usize, h: usize, dpi: f64) {
        let old = self.size();
        if let Source::Image(r) = &mut self.source {
            *r = r.resized(w, h);
            r.density = 1.0;
            r.dpi = dpi;
            let (sx, sy) = (w as f64 / old.0, h as f64 / old.1);
            for a in &mut self.annots {
                a.map(|p| (p.0 * sx, p.1 * sy));
            }
        }
    }

    pub fn adjust(&mut self, a: &Adjust) {
        if let Source::Image(r) = &mut self.source {
            *r = r.adjusted(a);
        }
    }

    pub fn annot(&self, id: u64) -> Option<&Annot> {
        self.annots.iter().find(|a| a.id == id)
    }

    pub fn has_redactions(&self) -> bool {
        self.annots.iter().any(|a| a.kind == Kind::Redact)
    }
}

/// Qué se guarda al guardar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Pdf,
    /// Se guarda en su formato mientras tenga una sola página.
    Image,
    /// Texto u oficina maquetados como PDF: el original no se toca.
    Converted,
    Model,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Protection {
    /// Contraseña para abrir.
    pub user: Option<String>,
    pub owner: Option<String>,
    /// Lo que se deja hacer sin la del propietario (`poppler::PERM_*`).
    pub permissions: u32,
    /// Se abrió con la del propietario (o no tiene): se puede todo.
    pub unlocked: bool,
}

pub type Values = BTreeMap<(u64, i32), FieldValue>;

#[derive(Clone)]
struct Snapshot {
    name: String,
    pages: Vec<Arc<Page>>,
    values: Values,
    revision: u64,
}

pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub kind: DocKind,
    pub format: Format,
    pub pages: Vec<Arc<Page>>,
    pub values: Values,
    pub outline: Vec<OutlineItem>,
    pub info: Info,
    pub protection: Option<Protection>,
    pub file_size: u64,
    pub created: Option<i64>,
    pub changed: Option<i64>,
    /// Origen del que salen catálogo, metadatos e índice al guardar.
    pub primary: Option<Arc<PdfSource>>,
    /// Cambia con cada edición.
    pub revision: u64,
    saved_revision: u64,
    next_revision: u64,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl Document {
    fn with_pages(kind: DocKind, format: Format, pages: Vec<Page>) -> Self {
        Self {
            id: next_id(),
            path: None,
            title: String::new(),
            kind,
            format,
            pages: pages.into_iter().map(Arc::new).collect(),
            values: Values::new(),
            outline: Vec::new(),
            info: Info::default(),
            protection: None,
            file_size: 0,
            created: None,
            changed: None,
            primary: None,
            revision: 0,
            saved_revision: 0,
            next_revision: 1,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Imagen que no viene de un archivo (portapapeles, captura): nace sin guardar.
    pub fn from_image(img: Raster, title: &str) -> Self {
        let mut d = Self::with_pages(DocKind::Image, Format::Image, vec![Page::new(Source::Image(img))]);
        d.title = title.into();
        d.saved_revision = u64::MAX;
        d
    }

    /// Lee un archivo. Puede tardar: llamar fuera del hilo de la interfaz.
    pub fn open(path: &Path, password: Option<&str>) -> Result<Self> {
        use std::io::Read;
        let md = std::fs::metadata(path).map_err(Error::new)?;
        if md.is_dir() {
            // Los documentos de iWork antiguos son carpetas; el resto no se abre.
            return Err(Error::Unsupported);
        }
        let mut head = vec![0u8; 4096];
        let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut head)).map_err(Error::new)?;
        head.truncate(n);
        let format = detect(path, &head).ok_or(Error::Unsupported)?;
        let mut doc = match format {
            Format::Pdf => Self::from_pdf(std::fs::read(path).map_err(Error::new)?, password, DocKind::Pdf, format)?,
            Format::Image | Format::Svg | Format::Raw | Format::Icns => {
                let pages = raster::load(path, format)?
                    .into_iter()
                    .map(|f| Page { label: f.label, ..Page::new(Source::Image(f.image)) })
                    .collect();
                Self::with_pages(DocKind::Image, format, pages)
            }
            Format::Model => {
                let scene = crate::model::load(path)?;
                let view = View::fit(&scene);
                Self::with_pages(DocKind::Model, format, vec![Page::new(Source::Model(Arc::new(scene), view))])
            }
            _ => Self::from_pdf(convert::to_pdf(path, format)?, None, DocKind::Converted, format)?,
        };
        doc.path = Some(std::path::absolute(path).unwrap_or_else(|_| path.into()));
        doc.title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        doc.file_size = md.len();
        let secs = |t: std::io::Result<std::time::SystemTime>| {
            t.ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
        };
        doc.created = secs(md.created());
        doc.changed = secs(md.modified());
        Ok(doc)
    }

    pub fn from_pdf(bytes: Vec<u8>, password: Option<&str>, kind: DocKind, format: Format) -> Result<Self> {
        let opened = pdf::open(bytes, password)?;
        let src = Arc::new(PdfSource { id: next_id(), bytes: opened.bytes, password: opened.password, sizes: opened.sizes });
        let mut annots = opened.annots;
        let pages = opened
            .labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| Page {
                label,
                annots: annots.remove(&i).unwrap_or_default(),
                ..Page::new(Source::Pdf(src.clone(), i))
            })
            .collect();
        let mut d = Self::with_pages(kind, format, pages);
        d.outline = opened.outline;
        d.info = opened.info;
        d.protection = opened.protection;
        d.primary = Some(src);
        Ok(d)
    }

    // ---- Historial ----

    pub fn is_modified(&self) -> bool {
        self.revision != self.saved_revision
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
    }

    fn snapshot(&self, name: &str) -> Snapshot {
        Snapshot { name: name.into(), pages: self.pages.clone(), values: self.values.clone(), revision: self.revision }
    }

    /// Edita con vuelta atrás. `name` es lo que enseña «Deshacer …».
    pub fn edit<R>(&mut self, name: &str, f: impl FnOnce(&mut Self) -> R) -> R {
        self.checkpoint(name);
        f(self)
    }

    /// Guarda el estado de ahora; lo que venga después se deshace de una vez.
    pub fn checkpoint(&mut self, name: &str) {
        let s = self.snapshot(name);
        self.undo.push(s);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.touch();
    }

    /// Nueva revisión sin paso de historial (durante un arrastre que ya lo abrió).
    pub fn touch(&mut self) {
        self.revision = self.next_revision;
        self.next_revision += 1;
    }

    /// Descarta el último paso si no cambió nada de verdad.
    pub fn cancel_checkpoint(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.restore(s);
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.pages = s.pages;
        self.values = s.values;
        self.revision = s.revision;
    }

    pub fn undo_name(&self) -> Option<&str> {
        self.undo.last().map(|s| s.name.as_str())
    }

    pub fn redo_name(&self) -> Option<&str> {
        self.redo.last().map(|s| s.name.as_str())
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        let now = self.snapshot(&s.name);
        self.redo.push(now);
        self.restore(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        let now = self.snapshot(&s.name);
        self.undo.push(now);
        self.restore(s);
        true
    }

    // ---- Páginas ----

    pub fn index_of(&self, page: u64) -> Option<usize> {
        self.pages.iter().position(|p| p.id == page)
    }

    pub fn page(&self, id: u64) -> Option<&Arc<Page>> {
        self.pages.iter().find(|p| p.id == id)
    }

    pub fn page_mut(&mut self, id: u64) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == id).map(Arc::make_mut)
    }

    /// Mete páginas de otro documento. Si este era una imagen, pasa a ser un PDF.
    pub fn insert_pages(&mut self, at: usize, pages: Vec<Arc<Page>>, values: &Values) {
        let at = at.min(self.pages.len());
        // Con identidad propia: la misma página puede entrar dos veces.
        self.pages.splice(at..at, pages.into_iter().map(|p| Arc::new(Page { id: next_id(), ..(*p).clone() })));
        self.values.extend(values.iter().map(|(k, v)| (*k, v.clone())));
        if self.kind == DocKind::Image && self.pages.len() > 1 {
            self.to_pdf();
        }
    }

    pub fn remove_pages(&mut self, ids: &[u64]) {
        self.pages.retain(|p| !ids.contains(&p.id));
    }

    /// Lleva las páginas `ids` delante de la que ahora está en `at`.
    pub fn move_pages(&mut self, ids: &[u64], at: usize) {
        let before = self.pages[..at.min(self.pages.len())].iter().filter(|p| !ids.contains(&p.id)).count();
        let (moved, mut rest): (Vec<_>, Vec<_>) = self.pages.drain(..).partition(|p| ids.contains(&p.id));
        rest.splice(before..before, moved);
        self.pages = rest;
    }

    /// Página en blanco del tamaño de la vecina.
    pub fn insert_blank(&mut self, at: usize) -> u64 {
        let (w, h) = at
            .checked_sub(1)
            .and_then(|i| self.pages.get(i))
            .or(self.pages.first())
            .map_or((612.0, 792.0), |p| (p.size().0 * p.points(), p.size().1 * p.points()));
        let p = Page::new(Source::Blank(w, h));
        let id = p.id;
        self.pages.insert(at.min(self.pages.len()), Arc::new(p));
        if self.kind == DocKind::Image {
            self.to_pdf();
        }
        id
    }

    /// De aquí en adelante se guarda como PDF.
    pub fn to_pdf(&mut self) {
        self.kind = DocKind::Pdf;
        self.format = Format::Pdf;
        if let Some(p) = self.path.take() {
            self.title = format!("{}.pdf", p.file_stem().unwrap_or_default().to_string_lossy());
        }
        self.saved_revision = u64::MAX;
    }

    /// ¿Deja el documento hacer esto (`poppler::PERM_*`)?
    pub fn allows(&self, perm: u32) -> bool {
        self.protection.as_ref().is_none_or(|p| p.unlocked || p.permissions & perm != 0)
    }

    pub fn subtitle_pages(&self) -> usize {
        self.pages.len()
    }
}

/// Dibuja páginas. Tiene sus propios documentos de Poppler: un `Renderer` por hilo.
#[derive(Default)]
pub struct Renderer {
    docs: HashMap<u64, (Arc<PdfSource>, poppler::Doc)>,
    applied: HashMap<(u64, i32), FieldValue>,
    values: Values,
}

impl Renderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Valores de formulario con los que se dibuja desde ahora.
    pub fn set_values(&mut self, values: Values) {
        // Lo que se quitó (al deshacer) vuelve a su valor de origen reabriendo el PDF.
        let gone: Vec<u64> = self.applied.keys().filter(|k| !values.contains_key(k)).map(|k| k.0).collect();
        for id in gone {
            self.docs.remove(&id);
            self.applied.retain(|k, _| k.0 != id);
        }
        self.values = values;
        let ids: Vec<u64> = self.docs.keys().copied().collect();
        ids.into_iter().for_each(|id| self.apply_values(id));
    }

    fn apply_values(&mut self, id: u64) {
        let Some((_, doc)) = self.docs.get(&id) else { return };
        for (k, v) in self.values.range((id, i32::MIN)..=(id, i32::MAX)) {
            if self.applied.get(k) != Some(v) {
                doc.set_field(k.1, v);
                self.applied.insert(*k, v.clone());
            }
        }
    }

    fn doc(&mut self, src: &Arc<PdfSource>) -> Option<&poppler::Doc> {
        if !self.docs.contains_key(&src.id) {
            // Los que ya no usa nadie más sobran.
            self.docs.retain(|_, (s, _)| Arc::strong_count(s) > 1);
            let d = poppler::Doc::open(src.bytes.clone(), src.password.as_deref()).ok()?;
            self.docs.insert(src.id, (src.clone(), d));
            self.apply_values(src.id);
        }
        self.docs.get(&src.id).map(|d| &d.1)
    }

    /// Bytes del PDF con los formularios rellenados.
    pub fn filled(&mut self, src: &Arc<PdfSource>) -> Result<Vec<u8>> {
        if self.values.range((src.id, i32::MIN)..=(src.id, i32::MAX)).next().is_none() {
            return Ok(src.bytes.to_vec());
        }
        self.doc(src).ok_or_else(|| Error::new("PDF dañado"))?.save()
    }

    /// Contenido de la página (sin anotaciones) en el espacio visible.
    pub fn paint(&mut self, cr: &cairo::Context, page: &Page, printing: bool) {
        let (w, h) = page.size();
        let _ = cr.save();
        cr.rectangle(0.0, 0.0, w, h);
        cr.clip();
        match &page.source {
            Source::Image(img) => {
                if let Ok(s) = img.to_surface() {
                    cr.scale(1.0 / img.density, 1.0 / img.density);
                    let _ = cr.set_source_surface(&s, 0.0, 0.0);
                    cr.source().set_filter(cairo::Filter::Good);
                    let _ = cr.paint();
                }
            }
            Source::Model(scene, view) => {
                let k = cr.matrix().xx().abs().max(cr.matrix().xy().abs()).clamp(0.05, 3.0);
                let img = crate::model::render(scene, view, (w * k).round() as usize, (h * k).round() as usize);
                if let Ok(s) = img.to_surface() {
                    cr.scale(w / img.width as f64, h / img.height as f64);
                    let _ = cr.set_source_surface(&s, 0.0, 0.0);
                    let _ = cr.paint();
                }
            }
            Source::Blank(..) => {
                cr.set_source_rgb(1.0, 1.0, 1.0);
                let _ = cr.paint();
            }
            Source::Pdf(src, i) => {
                if !printing {
                    cr.set_source_rgb(1.0, 1.0, 1.0);
                    let _ = cr.paint();
                }
                page.apply_transform(cr);
                if let Some(p) = self.doc(src).and_then(|d| d.page(*i)) {
                    if printing { p.render_for_printing(cr) } else { p.render(cr) }
                }
            }
        }
        let _ = cr.restore();
    }

    /// Contenido y anotaciones.
    pub fn paint_all(&mut self, cr: &cairo::Context, page: &Page, printing: bool) {
        self.paint(cr, page, printing);
        let this = std::cell::RefCell::new(self);
        for a in &page.annots {
            a.draw(cr, page.size(), Some(&|cr| this.borrow_mut().paint(cr, page, printing)));
        }
    }

    /// Trozo `area` (espacio visible) a `scale` píxeles por unidad.
    pub fn render(&mut self, page: &Page, scale: f64, area: Rect, annots: bool) -> Result<Raster> {
        let (w, h) = ((area.w * scale).round().max(1.0), (area.h * scale).round().max(1.0));
        let s = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).map_err(Error::new)?;
        {
            let cr = cairo::Context::new(&s).map_err(Error::new)?;
            cr.scale(w / area.w, h / area.h);
            cr.translate(-area.x, -area.y);
            if annots { self.paint_all(&cr, page, false) } else { self.paint(&cr, page, false) }
        }
        Raster::from_surface(s)
    }

    /// Página entera a `scale`.
    pub fn render_page(&mut self, page: &Page, scale: f64, annots: bool) -> Result<Raster> {
        let (w, h) = page.size();
        if let (Source::Image(r), true) = (&page.source, page.annots.is_empty() || !annots) {
            if (scale - r.density).abs() < 1e-9 {
                return Ok(r.clone());
            }
        }
        self.render(page, scale, Rect::new(0.0, 0.0, w, h), annots)
    }

    /// Imagen con sus anotaciones ya pegadas, a su resolución.
    pub fn flatten(&mut self, page: &Page) -> Result<Raster> {
        let (scale, meta) = match &page.source {
            Source::Image(r) => (r.density, Some(r)),
            _ => (150.0 / 72.0, None),
        };
        let mut out = self.render_page(page, scale, true)?;
        match meta {
            Some(r) => {
                out.dpi = r.dpi;
                out.density = r.density;
                out.icc.clone_from(&r.icc);
            }
            None => out.dpi = 150.0,
        }
        Ok(out)
    }

    /// Texto de una página de PDF; las demás no llevan (las imágenes, con OCR aparte).
    pub fn text(&mut self, page: &Page) -> PageText {
        let Source::Pdf(src, i) = &page.source else { return PageText::default() };
        let mut t = self.doc(src).and_then(|d| d.page(*i)).map(|p| p.text()).unwrap_or_default();
        let (w, h) = page.size();
        let all = Rect::new(0.0, 0.0, w, h);
        for r in &mut t.rects {
            if r.w > 0.0 || r.h > 0.0 {
                *r = page.rect_to_visible(*r);
            }
        }
        if page.crop.is_some() {
            let keep: Vec<bool> = t.chars.iter().zip(&t.rects).map(|(c, r)| *c == '\n' || all.contains(r.center())).collect();
            let mut k = keep.iter();
            t.chars.retain(|_| *k.next().unwrap_or(&false));
            let mut k = keep.iter();
            t.rects.retain(|_| *k.next().unwrap_or(&false));
        }
        t
    }

    pub fn links(&mut self, page: &Page) -> Vec<Link> {
        let Source::Pdf(src, i) = &page.source else { return Vec::new() };
        let mut l = self.doc(src).and_then(|d| d.page(*i)).map(|p| p.links()).unwrap_or_default();
        l.iter_mut().for_each(|l| l.area = page.rect_to_visible(l.area));
        l
    }

    pub fn fields(&mut self, page: &Page) -> Vec<Field> {
        let Source::Pdf(src, i) = &page.source else { return Vec::new() };
        let mut l = self.doc(src).and_then(|d| d.page(*i)).map(|p| p.fields()).unwrap_or_default();
        l.iter_mut().for_each(|l| l.area = page.rect_to_visible(l.area));
        l
    }
}

/// Página del documento a la que apunta un enlace del PDF `src`.
pub fn resolve_target(doc: &Document, src: u64, t: &LinkTarget) -> Option<(usize, f64)> {
    let LinkTarget::Page(i, top) = t else { return None };
    let at = doc.pages.iter().position(|p| matches!(&p.source, Source::Pdf(s, j) if s.id == src && j == i))?;
    let y = top.map_or(0.0, |y| doc.pages[at].base_to_visible((0.0, y)).1.max(0.0));
    Some((at, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annot::Style;

    fn image_page() -> Page {
        Page::new(Source::Image(Raster::filled(40, 20, [0, 0, 255, 255])))
    }

    fn doc(n: usize) -> Document {
        Document::with_pages(DocKind::Pdf, Format::Pdf, (0..n).map(|_| Page::new(Source::Blank(100.0, 200.0))).collect())
    }

    #[test]
    fn undo_and_redo_bring_back_pages_and_the_saved_mark() {
        let mut d = doc(3);
        let id = d.pages[1].id;
        d.edit("Eliminar", |d| d.remove_pages(&[id]));
        assert!(d.is_modified() && d.pages.len() == 2);
        assert_eq!(d.undo_name(), Some("Eliminar"));
        assert!(d.undo() && d.pages.len() == 3 && !d.is_modified());
        assert!(d.redo() && d.pages.len() == 2 && d.is_modified());
    }

    #[test]
    fn moving_pages_keeps_their_order() {
        let mut d = doc(5);
        let ids: Vec<u64> = d.pages.iter().map(|p| p.id).collect();
        d.move_pages(&[ids[0], ids[1]], 4);
        let now: Vec<u64> = d.pages.iter().map(|p| p.id).collect();
        assert_eq!(now, [ids[2], ids[3], ids[0], ids[1], ids[4]]);
    }

    #[test]
    fn crop_and_rotation_map_points_both_ways() {
        let mut p = Page::new(Source::Blank(100.0, 200.0));
        p.annots.push(Annot::new(Kind::Rectangle, Rect::new(20.0, 30.0, 10.0, 10.0), &Style::default()));
        let mark = p.visible_to_base((20.0, 30.0));
        p.rotate(1);
        assert_eq!(p.size(), (200.0, 100.0));
        p.crop_to(Rect::new(100.0, 10.0, 80.0, 60.0));
        assert_eq!(p.size(), (80.0, 60.0));
        let v = p.base_to_visible(mark);
        // La esquina superior izquierda de antes es ahora la superior derecha de la figura.
        assert!((p.annots[0].rect.right() - v.0).abs() < 1e-9 && (p.annots[0].rect.y - v.1).abs() < 1e-9);
    }

    #[test]
    fn an_image_with_a_second_page_becomes_a_pdf() {
        let mut d = Document::with_pages(DocKind::Image, Format::Image, vec![image_page()]);
        d.path = Some("/x/foto.png".into());
        d.insert_blank(1);
        assert_eq!((d.kind, d.title.as_str(), d.path.is_none()), (DocKind::Pdf, "foto.pdf", true));
        assert!(d.is_modified());
    }

    #[test]
    fn flatten_paints_annotations_at_image_resolution() {
        let mut p = image_page();
        let style = Style { stroke: None, fill: Some((0.0, 1.0, 0.0, 1.0)), ..Style::default() };
        p.annots.push(Annot::new(Kind::Rectangle, Rect::new(10.0, 5.0, 10.0, 10.0), &style));
        let r = Renderer::new().flatten(&p).unwrap();
        assert_eq!((r.width, r.pixel(15, 10), r.pixel(2, 2)), (40, [0, 255, 0, 255], [0, 0, 255, 255]));
    }
}

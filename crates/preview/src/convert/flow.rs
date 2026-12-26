//! Maquetador: párrafos, tablas e imágenes en páginas de un PDF.
//!
//! Los lectores de cada formato producen [`Section`]s; aquí se convierten en líneas («átomos»)
//! con Pango y se reparten en páginas. Una fila de tabla más alta que la página se parte.

use crate::raster::Raster;
use crate::{Error, Result};
use gtk4::pango;
use gtk4::pango::prelude::IsAttribute;
use std::rc::Rc;

pub type Rgb = (f64, f64, f64);

pub const SANS: &str = "Inter, Noto Sans, sans-serif";
pub const SERIF: &str = "Liberation Serif, Noto Serif, serif";
pub const MONO: &str = "Adwaita Mono, Liberation Mono, monospace";

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub font: Option<String>,
    /// Puntos; `None`, el de la sección.
    pub size: Option<f64>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<Rgb>,
    pub back: Option<Rgb>,
    /// 1 superíndice, -1 subíndice.
    pub script: i8,
    pub link: Option<String>,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: None,
            size: None,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color: None,
            back: None,
            script: 0,
            link: None,
        }
    }
}

impl Run {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Default)]
pub struct Para {
    pub runs: Vec<Run>,
    pub align: Align,
    pub before: f64,
    pub after: f64,
    pub left: f64,
    pub right: f64,
    /// Sangría de la primera línea (negativa, francesa).
    pub first: f64,
    /// Viñeta o número, a la izquierda del texto.
    pub marker: Option<String>,
    /// Múltiplo del interlineado natural; 0, el natural.
    pub spacing: f64,
    pub back: Option<Rgb>,
    /// Filete vertical a la izquierda (citas).
    pub bar: Option<Rgb>,
    /// Título para el índice, con su nivel desde 1.
    pub heading: u8,
}

impl Para {
    pub fn text(s: impl Into<String>) -> Self {
        Self { runs: vec![Run::new(s)], ..Self::default() }
    }

    pub fn plain(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Cell {
    pub blocks: Vec<Block>,
    pub span: usize,
    pub back: Option<Rgb>,
    /// Continúa la de arriba (combinada en vertical).
    pub merged: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Table {
    /// Anchos en puntos; vacío, a partes iguales.
    pub cols: Vec<f64>,
    pub rows: Vec<Vec<Cell>>,
    /// Altos mínimos.
    pub heights: Vec<f64>,
    pub border: Option<Rgb>,
    pub padding: (f64, f64),
}

#[derive(Debug, Clone)]
pub enum Block {
    Para(Para),
    Table(Table),
    Image { image: Raster, w: f64, h: f64, align: Align },
    Rule,
    Break,
    Space(f64),
}

#[derive(Debug, Clone)]
pub struct Section {
    pub width: f64,
    pub height: f64,
    /// Izquierda, arriba, derecha, abajo.
    pub margins: (f64, f64, f64, f64),
    pub font: String,
    pub size: f64,
    pub blocks: Vec<Block>,
    pub header: Vec<Block>,
    pub footer: Vec<Block>,
}

impl Section {
    /// Carta, con el tipo y cuerpo dados.
    pub fn letter(font: &str, size: f64) -> Self {
        Self {
            width: 612.0,
            height: 792.0,
            margins: (64.0, 60.0, 64.0, 60.0),
            font: font.into(),
            size,
            blocks: Vec::new(),
            header: Vec::new(),
            footer: Vec::new(),
        }
    }
}

enum Atom {
    Line { layout: Rc<pango::Layout>, index: i32, x: f64, h: f64, back: Option<(Rgb, f64, f64)>, bar: Option<(Rgb, f64)>, marker: Option<(Rc<pango::Layout>, f64)>, heading: Option<(u8, String)>, links: Rc<Vec<(usize, usize, String)>> },
    Space(f64),
    Image { image: Raster, x: f64, w: f64, h: f64 },
    Rule { w: f64 },
    Row { cells: Vec<RowCell>, h: f64, border: Option<Rgb>, pad: (f64, f64) },
    Break,
}

struct RowCell {
    x: f64,
    w: f64,
    atoms: Vec<Atom>,
    back: Option<Rgb>,
    merged: bool,
}

impl Atom {
    fn height(&self) -> f64 {
        match self {
            Self::Line { h, .. } | Self::Space(h) | Self::Image { h, .. } | Self::Row { h, .. } => *h,
            Self::Rule { .. } => 13.0,
            Self::Break => 0.0,
        }
    }
}

struct Flow<'a> {
    ctx: pango::Context,
    font: &'a str,
    size: f64,
}

const PT: f64 = pango::SCALE as f64;

impl Flow<'_> {
    fn layout(&self, p: &Para, width: f64) -> (Rc<pango::Layout>, Rc<Vec<(usize, usize, String)>>) {
        let l = pango::Layout::new(&self.ctx);
        let mut d = pango::FontDescription::from_string(self.font);
        d.set_absolute_size(self.size * PT);
        l.set_font_description(Some(&d));
        l.set_width((width.max(8.0) * PT) as i32);
        l.set_wrap(pango::WrapMode::WordChar);
        l.set_indent((p.first * PT) as i32);
        l.set_justify(p.align == Align::Justify);
        l.set_alignment(match p.align {
            Align::Center => pango::Alignment::Center,
            Align::Right => pango::Alignment::Right,
            _ => pango::Alignment::Left,
        });
        let text = p.plain();
        let attrs = pango::AttrList::new();
        let mut links = Vec::new();
        let mut at = 0u32;
        for r in &p.runs {
            let end = at + r.text.len() as u32;
            let put = |mut a: pango::Attribute| {
                a.set_start_index(at);
                a.set_end_index(end);
                attrs.insert(a);
            };
            let c16 = |v: f64| (v.clamp(0.0, 1.0) * 65535.0) as u16;
            if let Some(f) = &r.font {
                put(pango::AttrString::new_family(f).upcast());
            }
            let size = r.size.unwrap_or(self.size);
            if r.size.is_some() || r.script != 0 {
                put(pango::AttrSize::new_size_absolute((if r.script == 0 { size } else { size * 0.66 } * PT) as i32).upcast());
            }
            if r.script != 0 {
                put(pango::AttrInt::new_rise((size * if r.script > 0 { 0.34 } else { -0.16 } * PT) as i32).upcast());
            }
            if r.bold {
                put(pango::AttrInt::new_weight(pango::Weight::Bold).upcast());
            }
            if r.italic {
                put(pango::AttrInt::new_style(pango::Style::Italic).upcast());
            }
            if r.underline {
                put(pango::AttrInt::new_underline(pango::Underline::Single).upcast());
            }
            if r.strike {
                put(pango::AttrInt::new_strikethrough(true).upcast());
            }
            if let Some(c) = r.color {
                put(pango::AttrColor::new_foreground(c16(c.0), c16(c.1), c16(c.2)).upcast());
            }
            if let Some(c) = r.back {
                put(pango::AttrColor::new_background(c16(c.0), c16(c.1), c16(c.2)).upcast());
            }
            if let Some(u) = &r.link {
                links.push((at as usize, end as usize, u.clone()));
            }
            at = end;
        }
        l.set_attributes(Some(&attrs));
        l.set_text(&text);
        (Rc::new(l), Rc::new(links))
    }

    fn atoms(&self, blocks: &[Block], width: f64) -> Vec<Atom> {
        let mut out: Vec<Atom> = Vec::new();
        for b in blocks {
            match b {
                Block::Para(p) => {
                    if p.before > 0.0 && !out.is_empty() {
                        out.push(Atom::Space(p.before));
                    }
                    let left = p.left.max(0.0).min(width * 0.8);
                    let (l, links) = self.layout(p, width - left - p.right.max(0.0));
                    let n = l.line_count();
                    let marker = p.marker.as_ref().map(|m| {
                        let first = p.runs.first();
                        let run = Run { text: m.clone(), size: first.and_then(|r| r.size), color: first.and_then(|r| r.color), font: first.and_then(|r| r.font.clone()), ..Run::default() };
                        let (ml, _) = self.layout(&Para { runs: vec![run], ..Para::default() }, 400.0);
                        // Pegada al texto, por la derecha.
                        let w = f64::from(ml.size().0) / PT;
                        (ml, left - w - self.size * 0.45)
                    });
                    for i in 0..n {
                        let Some(line) = l.line_readonly(i) else { continue };
                        let h = f64::from(line.extents().1.height()) / PT;
                        out.push(Atom::Line {
                            layout: l.clone(),
                            index: i,
                            x: left,
                            h: if p.spacing > 0.0 { h * p.spacing } else { h * 1.12 },
                            back: p.back.map(|c| (c, left - 8.0, width - left - p.right + 16.0)),
                            bar: p.bar.map(|c| (c, left - 10.0)),
                            marker: if i == 0 { marker.clone() } else { None },
                            heading: (i == 0 && p.heading > 0).then(|| (p.heading, p.plain())),
                            links: links.clone(),
                        });
                    }
                    if p.after > 0.0 {
                        out.push(Atom::Space(p.after));
                    }
                }
                Block::Table(t) => self.table(t, width, &mut out),
                Block::Image { image, w, h, align } => {
                    let k = (width / w).min(1.0);
                    let w = w * k;
                    let x = match align {
                        Align::Center => (width - w) / 2.0,
                        Align::Right => width - w,
                        _ => 0.0,
                    };
                    out.push(Atom::Image { image: image.clone(), x, w, h: h * k });
                }
                Block::Rule => out.push(Atom::Rule { w: width }),
                Block::Break => out.push(Atom::Break),
                Block::Space(h) => out.push(Atom::Space(*h)),
            }
        }
        out
    }

    fn table(&self, t: &Table, width: f64, out: &mut Vec<Atom>) {
        let n = t.cols.len().max(t.rows.iter().map(|r| r.iter().map(|c| c.span.max(1)).sum::<usize>()).max().unwrap_or(0));
        if n == 0 {
            return;
        }
        let mut cols = t.cols.clone();
        if cols.is_empty() {
            cols = self.natural_widths(t, n, width);
        }
        cols.resize(n, 60.0);
        let total: f64 = cols.iter().sum();
        if total > width && total > 0.0 {
            cols.iter_mut().for_each(|c| *c *= width / total);
        }
        for (i, row) in t.rows.iter().enumerate() {
            let (mut x, mut col) = (0.0, 0);
            let mut cells = Vec::new();
            let mut h: f64 = t.heights.get(i).copied().unwrap_or(0.0);
            for c in row {
                let span = c.span.max(1);
                let w: f64 = cols.iter().skip(col).take(span).sum();
                let atoms = if c.merged { Vec::new() } else { self.atoms(&c.blocks, w - t.padding.0 * 2.0) };
                h = h.max(atoms.iter().map(Atom::height).sum::<f64>() + t.padding.1 * 2.0);
                cells.push(RowCell { x, w, atoms, back: c.back, merged: c.merged });
                x += w;
                col += span;
            }
            out.push(Atom::Row { cells, h: h.max(6.0), border: t.border, pad: t.padding });
        }
        out.push(Atom::Space(6.0));
    }

    /// Columnas a la medida de su texto, sin pasar del ancho.
    fn natural_widths(&self, t: &Table, n: usize, width: f64) -> Vec<f64> {
        let mut w = vec![24.0f64; n];
        for row in t.rows.iter().take(200) {
            let mut col = 0;
            for c in row {
                if c.span <= 1 && col < n {
                    for b in &c.blocks {
                        if let Block::Para(p) = b {
                            let (l, _) = self.layout(p, 4000.0);
                            l.set_width(-1);
                            w[col] = w[col].max(f64::from(l.size().0) / PT + t.padding.0 * 2.0 + 2.0);
                        }
                    }
                }
                col += c.span.max(1);
            }
        }
        // Las largas ceden primero.
        let fair = width / n as f64;
        let total: f64 = w.iter().sum();
        if total > width {
            let small: f64 = w.iter().filter(|v| **v <= fair).sum();
            let big: f64 = w.iter().filter(|v| **v > fair).sum();
            let k = (width - small).max(1.0) / big.max(1.0);
            w.iter_mut().filter(|v| **v > fair).for_each(|v| *v *= k);
        }
        w
    }
}

struct Painter<'a> {
    cr: &'a cairo::Context,
    /// Sin él no hay índice.
    surface: Option<&'a cairo::PdfSurface>,
    outline: Vec<(u8, i32)>,
}

/// Escapa un valor para los atributos de enlace de Cairo.
fn quoted(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).flat_map(|c| if matches!(c, '\'' | '\\') { vec!['\\', c] } else { vec![c] }).collect()
}

impl Painter<'_> {
    fn atom(&mut self, a: &Atom, x0: f64, y: f64) {
        let cr = self.cr;
        match a {
            Atom::Line { layout, index, x, h, back, bar, marker, heading, links } => {
                if let Some((c, bx, bw)) = back {
                    cr.set_source_rgb(c.0, c.1, c.2);
                    cr.rectangle(x0 + bx, y - 0.3, *bw, h + 0.6);
                    let _ = cr.fill();
                }
                if let Some((c, bx)) = bar {
                    cr.set_source_rgb(c.0, c.1, c.2);
                    cr.rectangle(x0 + bx, y - 0.3, 2.5, h + 0.6);
                    let _ = cr.fill();
                }
                let Some(line) = layout.line_readonly(*index) else { return };
                let ext = line.extents().1;
                let base = y + (h - f64::from(ext.height()) / PT) / 2.0 - f64::from(ext.y()) / PT;
                // Desplazamiento de la alineación y la sangría de esta línea.
                let mut it = layout.iter();
                for _ in 0..*index {
                    it.next_line();
                }
                let lx = f64::from(it.line_extents().1.x()) / PT;
                cr.set_source_rgb(0.0, 0.0, 0.0);
                if let (Some((level, title)), Some(surface)) = (heading, self.surface) {
                    while self.outline.last().is_some_and(|(l, _)| l >= level) {
                        self.outline.pop();
                    }
                    let parent = self.outline.last().map_or(0, |o| o.1);
                    if let Ok(id) = surface.add_outline(parent, title.trim(), &format!("dest='h{}'", self.next_dest()), cairo::PdfOutline::OPEN) {
                        self.outline.push((*level, id));
                    }
                    cr.tag_begin("cairo.dest", &format!("name='h{}'", DEST.get()));
                    cr.tag_end("cairo.dest");
                }
                if let Some((m, mx)) = marker {
                    if let Some(ml) = m.line_readonly(0) {
                        cr.move_to(x0 + mx, base);
                        pangocairo::functions::show_layout_line(cr, &ml);
                    }
                }
                cr.move_to(x0 + x + lx, base);
                pangocairo::functions::show_layout_line(cr, &line);
                let (from, to) = (line.start_index() as usize, (line.start_index() + line.length()) as usize);
                for (a, b, url) in links.iter().filter(|l| l.0 < to && l.1 > from) {
                    for r in line.x_ranges((*a).max(from) as i32, (*b).min(to) as i32).chunks_exact(2) {
                        // Los rangos ya cuentan la alineación.
                        let (l, r) = (f64::from(r[0]) / PT, f64::from(r[1]) / PT);
                        cr.tag_begin("Link", &format!("uri='{}' rect=[{:.2} {:.2} {:.2} {:.2}]", quoted(url), x0 + x + l, y, r - l, h));
                        cr.tag_end("Link");
                    }
                }
            }
            Atom::Image { image, x, w, h } => draw_image(cr, image, x0 + x, y, *w, *h),
            Atom::Rule { w } => {
                cr.set_source_rgb(0.80, 0.80, 0.82);
                cr.rectangle(x0, y + 6.0, *w, 0.8);
                let _ = cr.fill();
            }
            Atom::Row { cells, h, border, pad } => {
                for c in cells {
                    if let Some(b) = c.back {
                        cr.set_source_rgb(b.0, b.1, b.2);
                        cr.rectangle(x0 + c.x, y, c.w, *h);
                        let _ = cr.fill();
                    }
                    let mut cy = y + pad.1;
                    for a in &c.atoms {
                        self.atom(a, x0 + c.x + pad.0, cy);
                        cy += a.height();
                    }
                    if let Some(b) = border {
                        cr.set_source_rgb(b.0, b.1, b.2);
                        cr.set_line_width(0.6);
                        let (l, r) = (x0 + c.x, x0 + c.x + c.w);
                        if !c.merged {
                            cr.move_to(l, y);
                            cr.line_to(r, y);
                        }
                        cr.move_to(l, y);
                        cr.line_to(l, y + h);
                        cr.move_to(r, y);
                        cr.line_to(r, y + h);
                        cr.move_to(l, y + h);
                        cr.line_to(r, y + h);
                        let _ = cr.stroke();
                    }
                }
            }
            Atom::Space(_) | Atom::Break => {}
        }
    }

    fn next_dest(&self) -> u32 {
        DEST.set(DEST.get() + 1);
        DEST.get()
    }
}

thread_local! {
    static DEST: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub fn draw_image(cr: &cairo::Context, image: &Raster, x: f64, y: f64, w: f64, h: f64) {
    let Ok(s) = image.to_surface() else { return };
    // Una foto entra en el PDF como JPEG, no como píxeles sueltos.
    if !image.has_alpha && image.width * image.height > 40_000 {
        if let Ok(j) = image.encode_jpeg(90) {
            let _ = s.set_mime_data(cairo::MIME_TYPE_JPEG, j);
        }
    }
    let _ = cr.save();
    cr.translate(x, y);
    cr.scale(w / image.width as f64, h / image.height as f64);
    let _ = cr.set_source_surface(&s, 0.0, 0.0);
    cr.source().set_filter(cairo::Filter::Good);
    let _ = cr.paint();
    let _ = cr.restore();
}

/// Parte una fila para que su primera mitad quepa en `room`. `None` si no entra ni una línea.
fn split_row(cells: Vec<RowCell>, h: f64, border: Option<Rgb>, pad: (f64, f64), room: f64) -> (Option<Atom>, Atom) {
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    let mut placed = false;
    for c in cells {
        let mut y = pad.1;
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for atom in c.atoms {
            if b.is_empty() && y + atom.height() + pad.1 <= room {
                y += atom.height();
                placed = true;
                a.push(atom);
            } else {
                b.push(atom);
            }
        }
        head.push(RowCell { x: c.x, w: c.w, atoms: a, back: c.back, merged: c.merged });
        tail.push(RowCell { x: c.x, w: c.w, atoms: b, back: c.back, merged: true });
    }
    let rest: f64 = tail.iter().map(|c| c.atoms.iter().map(Atom::height).sum::<f64>()).fold(0.0, f64::max) + pad.1 * 2.0;
    if !placed {
        tail.iter_mut().for_each(|c| c.merged = false);
        return (None, Atom::Row { cells: tail, h: h.max(rest), border, pad });
    }
    (Some(Atom::Row { cells: head, h: room, border, pad }), Atom::Row { cells: tail, h: rest, border, pad })
}

/// Maqueta y escribe el PDF.
pub fn typeset(sections: &[Section], title: &str) -> Result<Vec<u8>> {
    let surface = cairo::PdfSurface::for_stream(612.0, 792.0, Vec::<u8>::new()).map_err(Error::new)?;
    let _ = surface.set_metadata(cairo::PdfMetadata::Title, title);
    let cr = cairo::Context::new(&surface).map_err(Error::new)?;
    DEST.set(0);
    let mut painter = Painter { cr: &cr, surface: Some(&surface), outline: Vec::new() };
    let mut number = 0;
    for s in sections {
        surface.set_size(s.width, s.height).map_err(Error::new)?;
        let ctx = pangocairo::functions::create_context(&cr);
        ctx.set_round_glyph_positions(false);
        let mut fo = cairo::FontOptions::new().map_err(Error::new)?;
        fo.set_hint_metrics(cairo::HintMetrics::Off);
        pangocairo::functions::context_set_font_options(&ctx, Some(&fo));
        let flow = Flow { ctx, font: &s.font, size: s.size };
        let (l, t, r, b) = s.margins;
        let width = (s.width - l - r).max(20.0);
        let (top, bottom) = (t, s.height - b);
        let fixed = |painter: &mut Painter<'_>, blocks: &[Block], y: f64, up: bool, number: usize| {
            let blocks: Vec<Block> = blocks.iter().cloned().map(|b| number_fields(b, number)).collect();
            let atoms = flow.atoms(&blocks, width);
            let mut y = if up { y - atoms.iter().map(Atom::height).sum::<f64>() } else { y };
            for a in &atoms {
                painter.atom(a, l, y);
                y += a.height();
            }
        };
        let begin = |painter: &mut Painter<'_>, number: usize| {
            fixed(painter, &s.header, (t * 0.5).min(36.0), false, number);
            fixed(painter, &s.footer, s.height - (b * 0.5).min(36.0), true, number);
        };
        number += 1;
        begin(&mut painter, number);
        let mut y = top;
        let mut queue: std::collections::VecDeque<Atom> = flow.atoms(&s.blocks, width).into();
        let mut started = false;
        while let Some(a) = queue.pop_front() {
            let new_page = |painter: &mut Painter<'_>, number: &mut usize| -> Result<()> {
                cr.show_page().map_err(Error::new)?;
                *number += 1;
                begin(painter, *number);
                Ok(())
            };
            if matches!(a, Atom::Break) {
                if started {
                    new_page(&mut painter, &mut number)?;
                    (y, started) = (top, false);
                }
                continue;
            }
            // Un título no se queda solo al pie.
            let next = if matches!(a, Atom::Line { heading: Some(_), .. }) { 28.0 } else { 0.0 };
            if y + a.height() + next <= bottom + 0.01 {
                painter.atom(&a, l, y);
                y += a.height();
                started = started || !matches!(a, Atom::Space(_));
                continue;
            }
            match a {
                Atom::Space(_) => {}
                Atom::Row { cells, h, border, pad } if h > bottom - top || h > (bottom - y).max(0.0) && !started => {
                    let (head, tail) = split_row(cells, h, border, pad, bottom - y);
                    match head {
                        Some(head) => {
                            painter.atom(&head, l, y);
                            queue.push_front(tail);
                        }
                        // Ni en una página vacía: se dibuja aunque se corte.
                        None if !started => {
                            painter.atom(&tail, l, y);
                        }
                        None => queue.push_front(tail),
                    }
                    if !queue.is_empty() {
                        new_page(&mut painter, &mut number)?;
                        (y, started) = (top, false);
                    }
                }
                Atom::Image { image, x, w, h } if h > bottom - top => {
                    let k = (bottom - top) / h;
                    queue.push_front(Atom::Image { image, x: x + w * (1.0 - k) / 2.0, w: w * k, h: (h * k).min(bottom - top) });
                    if started {
                        new_page(&mut painter, &mut number)?;
                        (y, started) = (top, false);
                    }
                }
                a if !started => {
                    // Más alta que la página y sin forma de partirla.
                    painter.atom(&a, l, y);
                    y = bottom;
                    started = true;
                }
                a => {
                    new_page(&mut painter, &mut number)?;
                    (y, started) = (top, false);
                    queue.push_front(a);
                }
            }
        }
        cr.show_page().map_err(Error::new)?;
    }
    drop(cr);
    let out = surface.finish_output_stream().map_err(|e| Error::new(e.error))?;
    out.downcast::<Vec<u8>>().map(|b| *b).map_err(|_| Error::new("PDF vacío"))
}

/// Texto en una caja fija, sin paginar (diapositivas). Lo que no cabe, sobresale.
pub fn draw_box(cr: &cairo::Context, blocks: &[Block], x: f64, y: f64, w: f64, h: f64, anchor: super::slide::Anchor) {
    let ctx = pangocairo::functions::create_context(cr);
    ctx.set_round_glyph_positions(false);
    let flow = Flow { ctx, font: SANS, size: 18.0 };
    let atoms = flow.atoms(blocks, w);
    let total: f64 = atoms.iter().map(Atom::height).sum();
    let mut y = y + match anchor {
        super::slide::Anchor::Top => 0.0,
        super::slide::Anchor::Middle => ((h - total) / 2.0).max(0.0),
        super::slide::Anchor::Bottom => (h - total).max(0.0),
    };
    let mut p = Painter { cr, surface: None, outline: Vec::new() };
    for a in &atoms {
        p.atom(a, x, y);
        y += a.height();
    }
}

/// Carácter privado que se cambia por el número de página en cabeceras y pies.
pub const PAGE_FIELD: char = '\u{F8F0}';

fn number_fields(b: Block, n: usize) -> Block {
    match b {
        Block::Para(mut p) => {
            p.runs.iter_mut().for_each(|r| r.text = r.text.replace(PAGE_FIELD, &n.to_string()));
            Block::Para(p)
        }
        Block::Table(mut t) => {
            for c in t.rows.iter_mut().flatten() {
                c.blocks = std::mem::take(&mut c.blocks).into_iter().map(|b| number_fields(b, n)).collect();
            }
            Block::Table(t)
        }
        b => b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poppler::Doc;

    fn open(s: &[Section]) -> Doc {
        Doc::open(glib::Bytes::from_owned(typeset(s, "x").unwrap()), None).unwrap()
    }

    #[test]
    fn long_text_paginates_with_outline_and_links() {
        let mut s = Section::letter(SANS, 11.0);
        s.footer = vec![Block::Para(Para::text(format!("Pág. {PAGE_FIELD}")))];
        for i in 0..40 {
            s.blocks.push(Block::Para(Para { heading: 1, ..Para::text(format!("Título {i}")) }));
            s.blocks.push(Block::Para(Para { runs: vec![Run { link: Some("https://a.b/c'd".into()), ..Run::new("palabra ".repeat(60)) }], ..Para::default() }));
        }
        let d = open(&[s]);
        assert!(d.n_pages() >= 4, "{}", d.n_pages());
        assert_eq!(d.outline().len(), 40);
        assert!(matches!(&d.page(0).unwrap().links()[0].target, crate::poppler::LinkTarget::Uri(u) if u == "https://a.b/c'd"));
        let t: String = d.page(1).unwrap().text().chars.iter().collect();
        assert!(t.contains("Pág. 2"));
    }

    #[test]
    fn a_row_taller_than_the_page_is_split() {
        let mut s = Section::letter(SANS, 11.0);
        let cell = Cell { blocks: (0..120).map(|i| Block::Para(Para::text(format!("línea {i}")))).collect(), ..Cell::default() };
        s.blocks.push(Block::Table(Table { rows: vec![vec![cell, Cell::default()]], border: Some((0.0, 0.0, 0.0)), padding: (4.0, 3.0), ..Table::default() }));
        let d = open(&[s]);
        assert!((2..=4).contains(&d.n_pages()));
        let all: String = (0..d.n_pages()).flat_map(|i| d.page(i).unwrap().text().chars).collect();
        assert!((0..120).all(|i| all.contains(&format!("línea {i}"))));
    }
}

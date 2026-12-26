//! Diapositivas: figuras con posición fija, una por página. Lector de PowerPoint (`.pptx`).

use super::docx::{hex, image, number, relations};
use super::flow::{self, Align, Block, Cell, Para, Rgb, Run, Table, SANS};
use crate::raster::Raster;
use crate::xml::{parse, NodeExt};
use crate::zipread::Zip;
use crate::{Error, Result};
use roxmltree::Node;
use std::collections::HashMap;

type N<'a, 'i> = Node<'a, 'i>;

const EMU: f64 = 1.0 / 12700.0;

#[derive(Debug, Clone)]
pub enum Fill {
    Color(Rgb),
    /// Con opacidad.
    Alpha(Rgb, f64),
    /// Colores y ángulo en grados.
    Gradient(Vec<(f64, Rgb)>, f64),
    Image(Raster),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShapeKind {
    #[default]
    Rect,
    Round,
    Ellipse,
    Line,
    Triangle,
    Diamond,
    Arrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone)]
pub struct Shape {
    pub kind: ShapeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Grados hacia la derecha.
    pub rotation: f64,
    pub flip: bool,
    pub fill: Option<Fill>,
    pub stroke: Option<(Rgb, f64)>,
    pub blocks: Vec<Block>,
    pub anchor: Anchor,
    pub inset: (f64, f64),
    /// Parte de la imagen que se ve: izquierda, arriba, derecha, abajo (0–1 recortado).
    pub crop: (f64, f64, f64, f64),
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            kind: ShapeKind::Rect,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            rotation: 0.0,
            flip: false,
            fill: None,
            stroke: None,
            blocks: Vec::new(),
            anchor: Anchor::Top,
            inset: (7.2, 3.6),
            crop: (0.0, 0.0, 0.0, 0.0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Slide {
    pub width: f64,
    pub height: f64,
    pub back: Option<Fill>,
    pub shapes: Vec<Shape>,
}

fn shape_path(cr: &cairo::Context, s: &Shape) {
    let (x, y, w, h) = (s.x, s.y, s.w, s.h);
    cr.new_path();
    let poly = |p: &[(f64, f64)]| {
        for (i, q) in p.iter().enumerate() {
            if i == 0 { cr.move_to(x + q.0 * w, y + q.1 * h) } else { cr.line_to(x + q.0 * w, y + q.1 * h) }
        }
        cr.close_path();
    };
    match s.kind {
        ShapeKind::Rect => cr.rectangle(x, y, w, h),
        ShapeKind::Round => malus_de_ui::shape::squircle(cr, x, y, w, h, w.min(h) * 0.16),
        ShapeKind::Ellipse => {
            let _ = cr.save();
            cr.translate(x + w / 2.0, y + h / 2.0);
            cr.scale((w / 2.0).max(0.1), (h / 2.0).max(0.1));
            cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
            let _ = cr.restore();
        }
        ShapeKind::Line => {
            if s.flip {
                cr.move_to(x, y + h);
                cr.line_to(x + w, y);
            } else {
                cr.move_to(x, y);
                cr.line_to(x + w, y + h);
            }
        }
        ShapeKind::Triangle => poly(&[(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)]),
        ShapeKind::Diamond => poly(&[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)]),
        ShapeKind::Arrow => poly(&[(0.0, 0.25), (0.65, 0.25), (0.65, 0.0), (1.0, 0.5), (0.65, 1.0), (0.65, 0.75), (0.0, 0.75)]),
    }
}

fn paint_fill(cr: &cairo::Context, f: &Fill, x: f64, y: f64, w: f64, h: f64, crop: (f64, f64, f64, f64)) {
    match f {
        Fill::Color(c) => {
            cr.set_source_rgb(c.0, c.1, c.2);
            let _ = cr.fill();
        }
        Fill::Alpha(c, a) => {
            cr.set_source_rgba(c.0, c.1, c.2, *a);
            let _ = cr.fill();
        }
        Fill::Gradient(stops, angle) => {
            let t = angle.to_radians();
            let (dx, dy) = (t.cos() * w / 2.0, t.sin() * h / 2.0);
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let g = cairo::LinearGradient::new(cx - dx, cy - dy, cx + dx, cy + dy);
            stops.iter().for_each(|(p, c)| g.add_color_stop_rgb(*p, c.0, c.1, c.2));
            let _ = cr.set_source(&g);
            let _ = cr.fill();
        }
        Fill::Image(i) => {
            let _ = cr.save();
            cr.clip();
            let (cw, ch) = ((1.0 - crop.0 - crop.2).max(0.01), (1.0 - crop.1 - crop.3).max(0.01));
            flow::draw_image(cr, i, x - crop.0 * w / cw, y - crop.1 * h / ch, w / cw, h / ch);
            let _ = cr.restore();
        }
    }
}

/// Dibuja cada diapositiva como una página.
pub fn typeset(slides: &[Slide], title: &str) -> Result<Vec<u8>> {
    let (w, h) = slides.first().map_or((720.0, 540.0), |s| (s.width, s.height));
    let surface = cairo::PdfSurface::for_stream(w, h, Vec::<u8>::new()).map_err(Error::new)?;
    let _ = surface.set_metadata(cairo::PdfMetadata::Title, title);
    let cr = cairo::Context::new(&surface).map_err(Error::new)?;
    for s in slides {
        surface.set_size(s.width, s.height).map_err(Error::new)?;
        if let Some(b) = &s.back {
            cr.rectangle(0.0, 0.0, s.width, s.height);
            paint_fill(&cr, b, 0.0, 0.0, s.width, s.height, (0.0, 0.0, 0.0, 0.0));
        }
        for sh in &s.shapes {
            let _ = cr.save();
            if sh.rotation != 0.0 {
                let c = (sh.x + sh.w / 2.0, sh.y + sh.h / 2.0);
                cr.translate(c.0, c.1);
                cr.rotate(sh.rotation.to_radians());
                cr.translate(-c.0, -c.1);
            }
            if let (Some(f), true) = (&sh.fill, sh.kind != ShapeKind::Line) {
                shape_path(&cr, sh);
                paint_fill(&cr, f, sh.x, sh.y, sh.w, sh.h, sh.crop);
            }
            if let Some((c, lw)) = sh.stroke {
                shape_path(&cr, sh);
                cr.set_source_rgb(c.0, c.1, c.2);
                cr.set_line_width(lw.max(0.25));
                let _ = cr.stroke();
            }
            if !sh.blocks.is_empty() {
                let (ix, iy) = sh.inset;
                flow::draw_box(&cr, &sh.blocks, sh.x + ix, sh.y + iy, (sh.w - ix * 2.0).max(10.0), (sh.h - iy * 2.0).max(1.0), sh.anchor);
            }
            let _ = cr.restore();
        }
        cr.show_page().map_err(Error::new)?;
    }
    drop(cr);
    let out = surface.finish_output_stream().map_err(|e| Error::new(e.error))?;
    out.downcast::<Vec<u8>>().map(|b| *b).map_err(|_| Error::new("PDF vacío"))
}

// ---- PowerPoint ----

struct Theme {
    colors: HashMap<String, Rgb>,
    major: String,
    minor: String,
}

impl Theme {
    fn load(t: Option<&str>) -> Self {
        let mut th = Self { colors: HashMap::new(), major: SANS.into(), minor: SANS.into() };
        let Some(d) = t.and_then(parse) else { return th };
        let root = d.root_element();
        if let Some(s) = root.all("clrScheme").first() {
            for c in s.children().filter(Node::is_element) {
                let v = c.children().find(Node::is_element).and_then(|v| hex(v.attr("lastClr").or(v.attr("val"))?));
                if let Some(v) = v {
                    th.colors.insert(c.tag_name().name().into(), v);
                }
            }
        }
        let face = |k: &'static str| root.all(k).first().and_then(|f| f.child("latin")?.attr("typeface")).filter(|f| !f.is_empty()).map(super::font_stack);
        th.major = face("majorFont").unwrap_or(th.major);
        th.minor = face("minorFont").unwrap_or(th.minor);
        th
    }

    /// Color y opacidad de un nodo que contiene `srgbClr`, `schemeClr`…
    fn color(&self, n: N<'_, '_>) -> Option<(Rgb, f64)> {
        let c = n.children().find(|c| c.is_element() && c.tag_name().name().ends_with("Clr"))?;
        let v = c.attr("val").unwrap_or("");
        let base = match c.tag_name().name() {
            "srgbClr" => hex(v)?,
            "sysClr" => hex(c.attr("lastClr").unwrap_or("000000"))?,
            "prstClr" => super::html::css_color(v)?,
            "schemeClr" => {
                let k = match v {
                    "tx1" => "dk1",
                    "bg1" => "lt1",
                    "tx2" => "dk2",
                    "bg2" => "lt2",
                    "phClr" => "accent1",
                    k => k,
                };
                *self.colors.get(k)?
            }
            _ => return None,
        };
        let (mut rgb, mut alpha) = (base, 1.0);
        for m in c.children().filter(Node::is_element) {
            let v = m.num("val").unwrap_or(100_000.0) / 100_000.0;
            let each = |c: Rgb, f: &dyn Fn(f64) -> f64| (f(c.0).clamp(0.0, 1.0), f(c.1).clamp(0.0, 1.0), f(c.2).clamp(0.0, 1.0));
            match m.tag_name().name() {
                "alpha" => alpha = v,
                "lumMod" | "shade" => rgb = each(rgb, &|x| x * v),
                "lumOff" => rgb = each(rgb, &|x| x + v),
                "tint" => rgb = each(rgb, &|x| x * v + (1.0 - v)),
                _ => {}
            }
        }
        Some((rgb, alpha))
    }
}

struct Part {
    name: String,
    text: String,
    rels: HashMap<String, (String, bool)>,
}

impl Part {
    fn load(zip: &Zip<'_>, name: &str) -> Option<Self> {
        Some(Self { name: name.into(), text: zip.text(name)?, rels: relations(zip, name) })
    }

    fn related(&self, folder: &str) -> Option<String> {
        self.rels.values().find(|r| r.0.contains(folder)).map(|r| r.0.clone())
    }
}

struct Ppt<'z, 'd> {
    zip: &'z Zip<'d>,
    theme: Theme,
}

#[derive(Clone, Default)]
struct LevelStyle {
    run: Run,
    para: Para,
    bullet: Option<String>,
}

impl Ppt<'_, '_> {
    fn fill(&self, p: N<'_, '_>, rels: &HashMap<String, (String, bool)>) -> Option<Option<Fill>> {
        if p.child("noFill").is_some() {
            return Some(None);
        }
        if let Some(s) = p.child("solidFill") {
            return self.theme.color(s).map(|(c, a)| Some(if a < 1.0 { Fill::Alpha(c, a) } else { Fill::Color(c) }));
        }
        if let Some(g) = p.child("gradFill") {
            let stops: Vec<(f64, Rgb)> = g.child("gsLst")?.kids("gs").iter().filter_map(|s| Some((s.num("pos")? / 100_000.0, self.theme.color(*s)?.0))).collect();
            let angle = g.child("lin").and_then(|l| l.num("ang")).unwrap_or(5_400_000.0) / 60_000.0;
            return (!stops.is_empty()).then_some(Some(Fill::Gradient(stops, angle)));
        }
        if let Some(b) = p.child("blipFill") {
            let i = b.child("blip").and_then(|b| rels.get(b.attr("embed")?)).and_then(|r| image(self.zip, &r.0))?;
            return Some(Some(Fill::Image(i)));
        }
        None
    }

    fn level(&self, p: N<'_, '_>, s: &mut LevelStyle) {
        match p.attr("algn") {
            Some("ctr") => s.para.align = Align::Center,
            Some("r") => s.para.align = Align::Right,
            Some("just") => s.para.align = Align::Justify,
            Some(_) => s.para.align = Align::Left,
            None => {}
        }
        if let Some(v) = p.num("marL") {
            s.para.left = v * EMU;
        }
        if let Some(v) = p.num("indent") {
            s.para.first = v * EMU;
        }
        if let Some(b) = p.child("buChar") {
            let c = b.attr("char").unwrap_or("•");
            s.bullet = Some(if c.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)) || c == "§" { "•".into() } else { c.into() });
        } else if let Some(b) = p.child("buAutoNum") {
            s.bullet = Some(format!("\u{1}{}", b.attr("type").unwrap_or("arabicPeriod")));
        } else if p.child("buNone").is_some() {
            s.bullet = None;
        }
        let space = |k: &str| p.path(k).and_then(|v| v.num("val")).map(|v| v / 100.0);
        if let Some(v) = space("spcBef/spcPts") {
            s.para.before = v;
        }
        if let Some(v) = space("spcAft/spcPts") {
            s.para.after = v;
        }
        if let Some(v) = space("lnSpc/spcPct") {
            s.para.spacing = (v / 1000.0).clamp(0.5, 3.0);
        }
        if let Some(r) = p.child("defRPr") {
            self.run(r, &mut s.run);
        }
    }

    fn run(&self, p: N<'_, '_>, r: &mut Run) {
        let on = |k: &str, old: bool| p.attr(k).map_or(old, |v| !matches!(v, "0" | "false" | "none" | "noStrike"));
        r.bold = on("b", r.bold);
        r.italic = on("i", r.italic);
        r.underline = on("u", r.underline);
        r.strike = on("strike", r.strike);
        if let Some(s) = p.num("sz") {
            r.size = Some(s / 100.0);
        }
        if let Some(b) = p.num("baseline") {
            r.script = if b > 0.0 { 1 } else if b < 0.0 { -1 } else { 0 };
        }
        if let Some((c, _)) = p.child("solidFill").and_then(|f| self.theme.color(f)) {
            r.color = Some(c);
        }
        if let Some(f) = p.child("latin").and_then(|l| l.attr("typeface")) {
            r.font = Some(match f {
                "+mj-lt" => self.theme.major.clone(),
                "+mn-lt" => self.theme.minor.clone(),
                f => super::font_stack(f),
            });
        }
    }

    fn list_style(&self, l: Option<N<'_, '_>>, levels: &mut [LevelStyle]) {
        let Some(l) = l else { return };
        if let Some(d) = l.child("defPPr") {
            levels.iter_mut().for_each(|s| self.level(d, s));
        }
        for (i, s) in levels.iter_mut().enumerate() {
            if let Some(p) = l.child(&format!("lvl{}pPr", i + 1)) {
                self.level(p, s);
            }
        }
    }

    fn text(&self, body: N<'_, '_>, base: &[LevelStyle], rels: &HashMap<String, (String, bool)>) -> Vec<Block> {
        let mut levels = base.to_vec();
        self.list_style(body.child("lstStyle"), &mut levels);
        let fit = body.path("bodyPr/normAutofit").map_or(1.0, |f| f.num("fontScale").unwrap_or(100_000.0) / 100_000.0);
        let mut out = Vec::new();
        let mut counter = [0i64; 9];
        for p in body.kids("p") {
            let pp = p.child("pPr");
            let lvl = (pp.and_then(|p| p.num("lvl")).unwrap_or(0.0) as usize).min(8);
            let mut s = levels[lvl].clone();
            if let Some(pp) = pp {
                self.level(pp, &mut s);
            }
            let mut runs = Vec::new();
            for r in p.children().filter(Node::is_element) {
                let mut run = s.run.clone();
                if let Some(rp) = r.child("rPr") {
                    self.run(rp, &mut run);
                    run.link = rp.child("hlinkClick").and_then(|h| rels.get(h.attr("id")?)).filter(|r| r.1).map(|r| r.0.clone());
                    if run.link.is_some() {
                        run.underline = true;
                        run.color = self.theme.colors.get("hlink").copied().or(run.color);
                    }
                }
                run.size = Some(run.size.unwrap_or(18.0) * fit);
                run.text = match r.tag_name().name() {
                    "r" | "fld" => r.child("t").map(|t| t.all_text()).unwrap_or_default(),
                    "br" => "\n".into(),
                    _ => continue,
                };
                runs.push(run);
            }
            let empty = runs.iter().all(|r| r.text.trim().is_empty());
            if empty {
                counter[lvl..].fill(0);
                let size = p.child("endParaRPr").and_then(|e| e.num("sz")).map_or(s.run.size.unwrap_or(18.0), |v| v / 100.0) * fit;
                out.push(Block::Para(Para { runs: vec![Run { text: " ".into(), size: Some(size), ..s.run }], ..s.para }));
                continue;
            }
            counter[lvl + 1..].fill(0);
            s.para.marker = match s.bullet {
                Some(b) if b.starts_with('\u{1}') => {
                    counter[lvl] += 1;
                    let f = if b.contains("alphaLc") { "a" } else if b.contains("alphaUc") { "A" } else if b.contains("romanLc") { "i" } else if b.contains("romanUc") { "I" } else { "1" };
                    Some(format!("{}{}", number(counter[lvl], f), if b.ends_with("ParenR") { ")" } else { "." }))
                }
                b => b,
            };
            if s.para.marker.is_some() {
                s.para.first = 0.0;
                s.para.left = s.para.left.max(14.0);
            }
            out.push(Block::Para(Para { runs, ..s.para }));
        }
        out
    }

    /// Todas las figuras de un árbol. `chain` son los árboles de los que hereda (diseño y patrón).
    #[allow(clippy::too_many_arguments)]
    fn shapes(&self, tree: N<'_, '_>, rels: &HashMap<String, (String, bool)>, chain: &[N<'_, '_>], tx: Option<N<'_, '_>>, inherited_layer: bool, t: Transform, out: &mut Vec<Shape>, depth: usize) {
        if depth > 16 {
            return;
        }
        for n in tree.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "grpSp" => {
                    let inner = n.path("grpSpPr/xfrm").map_or(t, |x| t.group(x));
                    self.shapes(n, rels, chain, tx, inherited_layer, inner, out, depth + 1);
                }
                "AlternateContent" => {
                    if let Some(c) = n.child("Choice").or(n.child("Fallback")) {
                        self.shapes(c, rels, chain, tx, inherited_layer, t, out, depth + 1);
                    }
                }
                "sp" | "pic" | "cxnSp" | "graphicFrame" => {
                    let ph = n.all("ph").first().copied().filter(|p| p.ancestors().any(|a| a.tag_name().name().starts_with("nv")));
                    // Los huecos del patrón y del diseño solo sirven de molde.
                    if inherited_layer && ph.is_some() {
                        continue;
                    }
                    let molds: Vec<N<'_, '_>> = ph.map(|p| chain.iter().filter_map(|c| find_placeholder(*c, p)).collect()).unwrap_or_default();
                    let xf = n.path("spPr/xfrm").or(n.child("xfrm")).or_else(|| molds.iter().find_map(|m| m.path("spPr/xfrm")));
                    let Some(xf) = xf else { continue };
                    let mut s = Shape::default();
                    (s.x, s.y, s.w, s.h) = t.rect(xf);
                    s.rotation = xf.num("rot").unwrap_or(0.0) / 60_000.0;
                    s.flip = (xf.attr("flipV") == Some("1")) != (xf.attr("flipH") == Some("1"));
                    let sp = n.child("spPr");
                    s.kind = match sp.and_then(|p| p.child("prstGeom")).and_then(|g| g.attr("prst")).unwrap_or("rect") {
                        _ if n.is("cxnSp") => ShapeKind::Line,
                        "line" | "straightConnector1" => ShapeKind::Line,
                        "ellipse" => ShapeKind::Ellipse,
                        "triangle" => ShapeKind::Triangle,
                        "diamond" => ShapeKind::Diamond,
                        "rightArrow" => ShapeKind::Arrow,
                        g if g.contains("ound") => ShapeKind::Round,
                        _ => ShapeKind::Rect,
                    };
                    let own = sp.and_then(|p| self.fill(p, rels));
                    s.fill = own.unwrap_or_else(|| {
                        molds.iter().find_map(|m| self.fill(m.child("spPr")?, rels)).unwrap_or_else(|| {
                            let r = n.path("style/fillRef").filter(|r| r.num("idx").unwrap_or(0.0) > 0.0)?;
                            self.theme.color(r).map(|c| Fill::Color(c.0))
                        })
                    });
                    let ln = sp.and_then(|p| p.child("ln")).or_else(|| molds.iter().find_map(|m| m.path("spPr/ln")));
                    let width = ln.and_then(|l| l.num("w")).unwrap_or(9525.0) * EMU;
                    s.stroke = match ln {
                        Some(l) if l.child("noFill").is_some() => None,
                        Some(l) if l.child("solidFill").is_some() => l.child("solidFill").and_then(|f| self.theme.color(f)).map(|c| (c.0, width)),
                        _ => n.path("style/lnRef").filter(|r| r.num("idx").unwrap_or(0.0) > 0.0).and_then(|r| self.theme.color(r)).map(|c| (c.0, width)),
                    };
                    if n.is("pic") {
                        s.fill = self.fill(n, rels).flatten();
                        if let Some(c) = n.path("blipFill/srcRect") {
                            let g = |k: &str| c.num(k).unwrap_or(0.0) / 100_000.0;
                            s.crop = (g("l"), g("t"), g("r"), g("b"));
                        }
                    }
                    if n.is("graphicFrame") {
                        if let Some(tb) = n.all("tbl").first() {
                            s.blocks.push(self.table(*tb, rels));
                            s.inset = (0.0, 0.0);
                        }
                    }
                    if let Some(b) = n.child("txBody") {
                        let kind = ph.map(|p| p.attr("type").unwrap_or("body"));
                        let mut levels = vec![LevelStyle { run: Run { size: Some(18.0), font: Some(self.theme.minor.clone()), color: self.theme.colors.get("dk1").copied(), ..Run::default() }, ..LevelStyle::default() }; 9];
                        if let Some(tx) = tx {
                            let k = match kind {
                                Some("title" | "ctrTitle") => "titleStyle",
                                Some(_) => "bodyStyle",
                                None => "otherStyle",
                            };
                            self.list_style(tx.child(k), &mut levels);
                        }
                        for m in molds.iter().rev() {
                            self.list_style(m.path("txBody/lstStyle"), &mut levels);
                        }
                        if let Some((c, _)) = n.path("style/fontRef").and_then(|f| self.theme.color(f)) {
                            levels.iter_mut().for_each(|l| l.run.color = Some(c));
                        }
                        let bodies: Vec<N<'_, '_>> = std::iter::once(b).chain(molds.iter().filter_map(|m| m.child("txBody"))).filter_map(|b| b.child("bodyPr")).collect();
                        s.anchor = match bodies.iter().find_map(|b| b.attr("anchor")) {
                            Some("ctr") => Anchor::Middle,
                            Some("b") => Anchor::Bottom,
                            _ => Anchor::Top,
                        };
                        let ins = |k: &str, d: f64| bodies.iter().find_map(|b| b.num(k)).map_or(d, |v| v * EMU);
                        s.inset = (ins("lIns", 7.2), ins("tIns", 3.6));
                        s.blocks = self.text(b, &levels, rels);
                        if s.blocks.iter().all(|b| matches!(b, Block::Para(p) if p.plain().trim().is_empty())) {
                            s.blocks.clear();
                        }
                    }
                    out.push(s);
                }
                _ => {}
            }
        }
    }

    fn table(&self, t: N<'_, '_>, rels: &HashMap<String, (String, bool)>) -> Block {
        let cols = t.child("tblGrid").map(|g| g.kids("gridCol").iter().map(|c| c.num("w").unwrap_or(0.0) * EMU).collect()).unwrap_or_default();
        let base = vec![LevelStyle { run: Run { size: Some(18.0), font: Some(self.theme.minor.clone()), ..Run::default() }, ..LevelStyle::default() }; 9];
        let accent = self.theme.colors.get("accent1").copied();
        let header = t.child("tblPr").and_then(|p| p.attr("firstRow")) == Some("1");
        let mut out = Table { cols, border: Some((0.75, 0.75, 0.78)), padding: (6.0, 4.0), ..Table::default() };
        for (i, r) in t.kids("tr").iter().enumerate() {
            let mut row = Vec::new();
            for c in r.kids("tc") {
                if c.attr("hMerge") == Some("1") {
                    continue;
                }
                let own = c.child("tcPr").and_then(|p| p.child("solidFill")).and_then(|f| self.theme.color(f)).map(|c| c.0);
                let head = header && i == 0 && own.is_none();
                let mut st = base.clone();
                if head {
                    st.iter_mut().for_each(|l| {
                        l.run.bold = true;
                        l.run.color = Some((1.0, 1.0, 1.0));
                    });
                }
                row.push(Cell {
                    blocks: c.child("txBody").map(|b| self.text(b, &st, rels)).unwrap_or_default(),
                    span: c.num("gridSpan").unwrap_or(1.0) as usize,
                    back: own.or(if head { accent } else { None }),
                    merged: c.attr("vMerge") == Some("1"),
                });
            }
            out.heights.push(r.num("h").unwrap_or(0.0) * EMU);
            out.rows.push(row);
        }
        Block::Table(out)
    }
}

/// Escala y origen de los grupos anidados.
#[derive(Clone, Copy)]
struct Transform {
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
}

impl Transform {
    const ID: Self = Self { sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0 };

    fn raw(x: N<'_, '_>, a: &str, b: &str) -> (f64, f64, f64, f64) {
        let g = |n: &str, k: &str| x.child(n).and_then(|o| o.num(k)).unwrap_or(0.0) * EMU;
        (g(a, "x"), g(a, "y"), g(b, "cx"), g(b, "cy"))
    }

    fn rect(self, x: N<'_, '_>) -> (f64, f64, f64, f64) {
        let r = Self::raw(x, "off", "ext");
        (r.0 * self.sx + self.dx, r.1 * self.sy + self.dy, r.2 * self.sx, r.3 * self.sy)
    }

    fn group(self, x: N<'_, '_>) -> Self {
        let out = self.rect(x);
        let inner = Self::raw(x, "chOff", "chExt");
        let (sx, sy) = (if inner.2 > 0.0 { out.2 / inner.2 } else { self.sx }, if inner.3 > 0.0 { out.3 / inner.3 } else { self.sy });
        Self { sx, sy, dx: out.0 - inner.0 * sx, dy: out.1 - inner.1 * sy }
    }
}

fn find_placeholder<'a, 'i>(tree: N<'a, 'i>, ph: N<'_, '_>) -> Option<N<'a, 'i>> {
    let (kind, idx) = (ph.attr("type").unwrap_or("body"), ph.attr("idx"));
    let same = |t: &str| t == kind || matches!((t, kind), ("title", "ctrTitle") | ("ctrTitle", "title") | ("body", "subTitle") | ("body", "obj"));
    let all: Vec<_> = tree.all("ph");
    let hit = all.iter().find(|p| idx.is_some() && p.attr("idx") == idx).or_else(|| all.iter().find(|p| same(p.attr("type").unwrap_or("body"))))?;
    hit.ancestors().find(|a| a.is("sp") || a.is("pic"))
}

pub fn pptx(data: &[u8]) -> Result<Vec<Slide>> {
    let zip = Zip::open(data)?;
    let bad = || Error::new("La presentación está dañada");
    let main = Part::load(&zip, "ppt/presentation.xml").ok_or_else(bad)?;
    let pres = parse(&main.text).ok_or_else(bad)?;
    let size = pres.root_element().child("sldSz");
    let (w, h) = (size.and_then(|s| s.num("cx")).unwrap_or(9_144_000.0) * EMU, size.and_then(|s| s.num("cy")).unwrap_or(6_858_000.0) * EMU);
    let mut out = Vec::new();
    for id in pres.root_element().child("sldIdLst").map(|l| l.kids("sldId")).unwrap_or_default() {
        let rid = id.attributes().filter(|a| a.name() == "id" && a.value().starts_with('r')).last().map(|a| a.value()).unwrap_or("");
        let Some(slide) = main.rels.get(rid).and_then(|r| Part::load(&zip, &r.0)) else { continue };
        let layout = slide.related("slideLayouts/").and_then(|n| Part::load(&zip, &n));
        let master = layout.as_ref().and_then(|l| l.related("slideMasters/")).and_then(|n| Part::load(&zip, &n));
        let theme = master.as_ref().and_then(|m| m.related("theme/")).and_then(|n| zip.text(&n));
        let p = Ppt { zip: &zip, theme: Theme::load(theme.as_deref()) };
        let Some(sd) = parse(&slide.text) else { continue };
        if sd.root_element().attr("show") == Some("0") {
            continue;
        }
        let ld = layout.as_ref().and_then(|l| parse(&l.text));
        let md = master.as_ref().and_then(|m| parse(&m.text));
        let tree = |d: &Option<roxmltree::Document<'_>>| d.as_ref().is_some_and(|d| d.root_element().path("cSld/spTree").is_some());
        let back = |d: Option<&roxmltree::Document<'_>>, part: Option<&Part>| -> Option<Fill> {
            let bg = d?.root_element().path("cSld/bg")?;
            let rels = &part?.rels;
            match bg.child("bgPr") {
                Some(b) => p.fill(b, rels).flatten(),
                None => p.theme.color(bg.child("bgRef")?).map(|c| Fill::Color(c.0)),
            }
        };
        let mut s = Slide {
            width: w,
            height: h,
            back: back(Some(&sd), Some(&slide)).or_else(|| back(ld.as_ref(), layout.as_ref())).or_else(|| back(md.as_ref(), master.as_ref())).or(Some(Fill::Color((1.0, 1.0, 1.0)))),
            shapes: Vec::new(),
        };
        let mt = md.as_ref().and_then(|d| d.root_element().path("cSld/spTree"));
        let lt = ld.as_ref().and_then(|d| d.root_element().path("cSld/spTree"));
        let tx = md.as_ref().and_then(|d| d.root_element().child("txStyles"));
        let hides = |d: Option<&roxmltree::Document<'_>>| d.is_some_and(|d| d.root_element().attr("showMasterSp") == Some("0"));
        if let (Some(t), Some(m), false, false) = (mt, &master, hides(ld.as_ref()), hides(Some(&sd))) {
            p.shapes(t, &m.rels, &[], tx, true, Transform::ID, &mut s.shapes, 0);
        }
        if let (Some(t), Some(l), true, false) = (lt, &layout, tree(&ld), hides(Some(&sd))) {
            p.shapes(t, &l.rels, &[], tx, true, Transform::ID, &mut s.shapes, 0);
        }
        if let Some(t) = sd.root_element().path("cSld/spTree") {
            let chain: Vec<N<'_, '_>> = [lt, mt].into_iter().flatten().collect();
            p.shapes(t, &slide.rels, &chain, tx, false, Transform::ID, &mut s.shapes, 0);
        } else {
            tracing::debug!("{}: sin figuras", slide.name);
        }
        out.push(s);
    }
    if out.is_empty() { Err(Error::new("La presentación está vacía")) } else { Ok(out) }
}


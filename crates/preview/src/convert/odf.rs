//! OpenDocument: texto (`.odt`), hojas (`.ods`) y presentaciones (`.odp`, `.odg`).

use super::docx::{image, number};
use super::flow::{Align, Block, Cell, Para, Run, Section, Table, PAGE_FIELD, SANS, SERIF};
use super::html::css_color;
use super::sheet::{self, SheetCell};
use super::slide::{Fill, Shape, ShapeKind, Slide};
use crate::xml::{parse, NodeExt};
use crate::zipread::Zip;
use crate::{Error, Result};
use roxmltree::Node;
use std::collections::HashMap;

type N<'a, 'i> = Node<'a, 'i>;

/// «2.54cm», «1in», «12pt»… en puntos.
fn length(s: &str) -> Option<f64> {
    let cut = s.find(|c: char| c.is_ascii_alphabetic() || c == '%')?;
    let v: f64 = s[..cut].trim().parse().ok()?;
    Some(match &s[cut..] {
        "cm" => v * 28.3465,
        "mm" => v * 2.83465,
        "in" => v * 72.0,
        "px" => v * 0.75,
        "pc" => v * 12.0,
        "pt" => v,
        _ => return None,
    })
}

#[derive(Clone, Default)]
struct Style {
    run: Run,
    para: Para,
    back: Option<super::flow::Rgb>,
    width: Option<f64>,
    border: bool,
    page_break: bool,
    fill: Option<super::flow::Rgb>,
    stroke: Option<super::flow::Rgb>,
    master: String,
}

struct Odf<'z, 'd> {
    zip: &'z Zip<'d>,
    styles: HashMap<(String, String), Style>,
    fonts: HashMap<String, String>,
    lists: HashMap<(String, usize), (bool, String, String, String)>,
}

fn load<'d>(data: &'d [u8]) -> Result<(Zip<'d>, String, String)> {
    let zip = Zip::open(data)?;
    let content = zip.text("content.xml").ok_or_else(|| Error::new("El documento está dañado"))?;
    let styles = zip.text("styles.xml").unwrap_or_default();
    Ok((zip, content, styles))
}

impl<'z, 'd> Odf<'z, 'd> {
    fn new(zip: &'z Zip<'d>, trees: &[&roxmltree::Document<'_>]) -> Self {
        let mut o = Self { zip, styles: HashMap::new(), fonts: HashMap::new(), lists: HashMap::new() };
        let mut nodes: HashMap<(String, String), N<'_, '_>> = HashMap::new();
        for t in trees {
            for f in t.root_element().all("font-face") {
                if let (Some(n), Some(v)) = (f.attr("name"), f.attr("font-family")) {
                    o.fonts.insert(n.into(), super::font_stack(v.trim_matches('\'')));
                }
            }
            for s in t.root_element().all("style") {
                if let Some(n) = s.attr("name") {
                    nodes.insert((s.attr("family").unwrap_or("").into(), n.into()), s);
                }
            }
            for l in t.root_element().all("list-style") {
                for v in l.children().filter(Node::is_element) {
                    let level = v.num("level").unwrap_or(1.0) as usize;
                    let bullet = v.is("list-level-style-bullet");
                    let mark = if bullet { v.attr("bullet-char").unwrap_or("•") } else { v.attr("num-format").unwrap_or("1") };
                    o.lists.insert(
                        (l.attr("name").unwrap_or("").into(), level),
                        (bullet, mark.into(), v.attr("num-prefix").unwrap_or("").into(), v.attr("num-suffix").unwrap_or("").into()),
                    );
                }
            }
        }
        let mut defaults: HashMap<String, Style> = HashMap::new();
        for t in trees {
            for s in t.root_element().all("default-style") {
                let mut st = Style::default();
                o.apply(s, &mut st);
                defaults.insert(s.attr("family").unwrap_or("").into(), st);
            }
        }
        for (key, n) in &nodes {
            let mut chain = vec![*n];
            while let Some(p) = chain.last().and_then(|n| n.attr("parent-style-name")).and_then(|p| nodes.get(&(key.0.clone(), p.to_string()))) {
                if chain.len() > 20 {
                    break;
                }
                chain.push(*p);
            }
            let mut st = defaults.get(&key.0).cloned().unwrap_or_default();
            chain.iter().rev().for_each(|n| o.apply(*n, &mut st));
            o.styles.insert(key.clone(), st);
        }
        o.styles.extend(defaults.into_iter().map(|(f, s)| ((f, String::new()), s)));
        o
    }

    fn apply(&self, n: N<'_, '_>, s: &mut Style) {
        if let Some(m) = n.attr("master-page-name") {
            s.master = m.into();
        }
        if let Some(l) = n.num("default-outline-level") {
            s.para.heading = (l as u8).min(6);
        }
        for p in n.children().filter(Node::is_element) {
            for a in p.attributes() {
                let v = a.value();
                match (p.tag_name().name(), a.name()) {
                    ("text-properties", "font-size") => s.run.size = length(v).or(s.run.size),
                    ("text-properties", "font-weight") => s.run.bold = v == "bold" || v.parse::<u32>().is_ok_and(|w| w >= 600),
                    ("text-properties", "font-style") => s.run.italic = v == "italic",
                    ("text-properties", "text-underline-style") => s.run.underline = v != "none",
                    ("text-properties", "text-line-through-style") => s.run.strike = v != "none",
                    ("text-properties", "color") => s.run.color = css_color(v),
                    ("text-properties", "background-color") => s.run.back = css_color(v),
                    ("text-properties", "font-name") => s.run.font = self.fonts.get(v).cloned().or(s.run.font.take()),
                    ("text-properties", "font-family") => s.run.font = Some(super::font_stack(v.trim_matches('\''))),
                    ("text-properties", "text-position") => s.run.script = if v.starts_with("super") { 1 } else if v.starts_with("sub") || v.starts_with('-') { -1 } else { 0 },
                    ("paragraph-properties", "text-align") => {
                        s.para.align = match v {
                            "center" => Align::Center,
                            "end" | "right" => Align::Right,
                            "justify" => Align::Justify,
                            _ => Align::Left,
                        }
                    }
                    ("paragraph-properties", "margin-left") => s.para.left = length(v).unwrap_or(0.0),
                    ("paragraph-properties", "margin-right") => s.para.right = length(v).unwrap_or(0.0),
                    ("paragraph-properties", "margin-top") => s.para.before = length(v).unwrap_or(0.0),
                    ("paragraph-properties", "margin-bottom") => s.para.after = length(v).unwrap_or(0.0),
                    ("paragraph-properties", "text-indent") => s.para.first = length(v).unwrap_or(0.0),
                    ("paragraph-properties", "line-height") => s.para.spacing = v.strip_suffix('%').and_then(|p| p.parse::<f64>().ok()).map_or(0.0, |p| p / 100.0 * 1.05),
                    ("paragraph-properties", "background-color") => s.para.back = css_color(v),
                    ("paragraph-properties", "break-before") => s.page_break = v == "page",
                    ("table-cell-properties", "background-color") => s.back = css_color(v),
                    ("table-cell-properties", "border" | "border-top" | "border-bottom" | "border-left") => s.border |= v != "none",
                    ("table-column-properties", "column-width") => s.width = length(v),
                    ("graphic-properties" | "drawing-page-properties", "fill") if v == "none" => s.fill = None,
                    ("graphic-properties" | "drawing-page-properties", "fill-color") => s.fill = css_color(v),
                    ("graphic-properties", "stroke") if v == "none" => s.stroke = None,
                    ("graphic-properties", "stroke-color") => s.stroke = css_color(v),
                    _ => {}
                }
            }
            // `fill="none"` manda aunque el color venga después.
            if p.attr("fill") == Some("none") {
                s.fill = None;
            }
            if p.attr("stroke") == Some("none") {
                s.stroke = None;
            }
        }
    }

    fn style(&self, family: &str, name: Option<&str>) -> Style {
        let get = |n: &str| self.styles.get(&(family.to_string(), n.to_string()));
        get(name.unwrap_or("")).or_else(|| get("")).cloned().unwrap_or_default()
    }

    fn blocks(&self, parent: N<'_, '_>, list: Option<(&str, usize)>, depth: usize) -> Vec<Block> {
        let mut out = Vec::new();
        if depth > 30 {
            return out;
        }
        for n in parent.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "p" | "h" => {
                    let mut s = self.style("paragraph", n.attr("style-name"));
                    if n.is("h") {
                        s.para.heading = n.num("outline-level").unwrap_or(1.0).clamp(1.0, 6.0) as u8;
                    }
                    if s.page_break {
                        out.push(Block::Break);
                    }
                    let (mut runs, mut extra) = (Vec::new(), Vec::new());
                    self.runs(n, &s.run, &mut runs, &mut extra, depth);
                    if runs.is_empty() && extra.is_empty() {
                        runs.push(Run { text: " ".into(), ..s.run.clone() });
                    }
                    if !runs.is_empty() {
                        out.push(Block::Para(Para { runs, ..s.para.clone() }));
                    }
                    extra.iter_mut().for_each(|b| {
                        if let Block::Image { align, .. } = b {
                            *align = s.para.align;
                        }
                    });
                    out.append(&mut extra);
                }
                "list" => {
                    let level = list.map_or(1, |l| l.1 + 1);
                    let name = n.attr("style-name").or(list.map(|l| l.0)).unwrap_or("");
                    let mut num = 0;
                    for item in n.children().filter(|c| c.is("list-item") || c.is("list-header")) {
                        num = item.num("start-value").map_or(num + 1, |v| v as i64);
                        let mut b = self.blocks(item, Some((name, level)), depth + 1);
                        let mark = match self.lists.get(&(name.to_string(), level)) {
                            Some((true, c, ..)) => if ('\u{e000}'..='\u{f8ff}').contains(&c.chars().next().unwrap_or('•')) { "•".into() } else { c.clone() },
                            Some((false, f, pre, suf)) if !f.is_empty() => format!("{pre}{}{suf}", number(num, f)),
                            Some(_) => String::new(),
                            None => "•".into(),
                        };
                        let mut first = item.is("list-item") && !mark.is_empty();
                        for b in &mut b {
                            if let Block::Para(p) = b {
                                if p.marker.is_none() && p.left < 18.0 * level as f64 {
                                    p.left = 18.0 * level as f64;
                                    p.first = 0.0;
                                }
                                if first && p.marker.is_none() {
                                    p.marker = Some(mark.clone());
                                    first = false;
                                }
                            }
                        }
                        out.append(&mut b);
                    }
                }
                "table" => out.push(self.table(n, depth)),
                "section" | "index-body" | "table-of-content" | "alphabetical-index" | "bibliography" | "illustration-index" | "text-box" | "index-title" => {
                    out.extend(self.blocks(n, list, depth + 1));
                }
                "frame" => self.frame(n, &mut out, depth),
                _ => {}
            }
        }
        out
    }

    fn runs(&self, n: N<'_, '_>, base: &Run, out: &mut Vec<Run>, extra: &mut Vec<Block>, depth: usize) {
        if depth > 40 {
            return;
        }
        for c in n.children() {
            if c.is_text() {
                let mut t = String::new();
                for ch in c.text().unwrap_or("").chars() {
                    if ch.is_ascii_whitespace() {
                        if !t.ends_with(' ') && (!t.is_empty() || !out.last().is_none_or(|r| r.text.ends_with(' '))) {
                            t.push(' ');
                        }
                    } else {
                        t.push(ch);
                    }
                }
                if !t.is_empty() {
                    out.push(Run { text: t, ..base.clone() });
                }
                continue;
            }
            match c.tag_name().name() {
                "span" => {
                    let mut r = base.clone();
                    if let Some(s) = c.attr("style-name").and_then(|s| self.styles.get(&("text".into(), s.into()))) {
                        let d = self.style("text", None).run;
                        let s = &s.run;
                        r.bold = s.bold || r.bold;
                        r.italic = s.italic || r.italic;
                        r.underline = s.underline || r.underline;
                        r.strike = s.strike || r.strike;
                        r.script = s.script;
                        r.size = s.size.filter(|_| s.size != d.size).or(r.size);
                        r.color = s.color.or(r.color);
                        r.back = s.back.or(r.back);
                        r.font = s.font.clone().filter(|_| s.font != d.font).or(r.font);
                    }
                    self.runs(c, &r, out, extra, depth + 1);
                }
                "a" => self.runs(c, &Run { link: c.attr("href").map(str::to_owned).filter(|h| h.contains(':')), ..base.clone() }, out, extra, depth + 1),
                "s" => out.push(Run { text: " ".repeat(c.num("c").unwrap_or(1.0).clamp(1.0, 400.0) as usize), ..base.clone() }),
                "tab" => out.push(Run { text: "\u{2003}\u{2003}".into(), ..base.clone() }),
                "line-break" => out.push(Run { text: "\n".into(), ..base.clone() }),
                "page-number" => out.push(Run { text: PAGE_FIELD.to_string(), ..base.clone() }),
                "frame" => self.frame(c, extra, depth + 1),
                "note" | "annotation" | "tracked-changes" => {
                    if let Some(x) = c.child("note-citation") {
                        out.push(Run { text: x.all_text(), script: 1, ..base.clone() });
                    }
                }
                _ => self.runs(c, base, out, extra, depth + 1),
            }
        }
    }

    fn picture(&self, n: N<'_, '_>) -> Option<crate::raster::Raster> {
        n.kids("image").iter().find_map(|i| image(self.zip, i.attr("href")?.trim_start_matches("./")))
    }

    fn frame(&self, n: N<'_, '_>, out: &mut Vec<Block>, depth: usize) {
        if let Some(image) = self.picture(n) {
            let g = |k: &str| n.attr(k).and_then(length);
            let (iw, ih) = (image.width as f64 * 0.75, image.height as f64 * 0.75);
            let (w, h) = match (g("width"), g("height")) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * ih / iw),
                _ => (iw, ih),
            };
            out.push(Block::Image { image, w, h, align: Align::Left });
        }
        if let Some(b) = n.child("text-box") {
            out.extend(self.blocks(b, None, depth + 1));
        }
    }

    fn table(&self, t: N<'_, '_>, depth: usize) -> Block {
        let mut cols = Vec::new();
        for c in t.all("table-column") {
            let w = self.style("table-column", c.attr("style-name")).width.unwrap_or(0.0);
            cols.extend(std::iter::repeat_n(w, c.num("number-columns-repeated").unwrap_or(1.0).clamp(1.0, 200.0) as usize));
        }
        let mut table = Table { padding: (4.0, 2.5), ..Table::default() };
        let mut border = false;
        for r in t.all("table-row") {
            // Las filas de una tabla anidada salen con la suya.
            if r.ancestors().find(|a| a.is("table")) != Some(t) {
                continue;
            }
            let mut row = Vec::new();
            for c in r.children().filter(|c| c.is("table-cell")) {
                let s = self.style("table-cell", c.attr("style-name"));
                border |= s.border;
                row.push(Cell { blocks: self.blocks(c, None, depth + 1), span: c.num("number-columns-spanned").unwrap_or(1.0) as usize, back: s.back, merged: false });
            }
            table.rows.push(row);
        }
        table.border = border.then_some((0.4, 0.4, 0.42));
        if cols.iter().all(|c| *c > 1.0) {
            table.cols = cols;
        }
        Block::Table(table)
    }

    fn page_layout<'a, 'i>(&self, styles: N<'a, 'i>, master: &str) -> (Option<N<'a, 'i>>, Option<N<'a, 'i>>) {
        let all = styles.all("master-page");
        let m = all.iter().find(|m| m.attr("name") == Some(master)).or(all.first()).copied();
        let props = m.and_then(|m| m.attr("page-layout-name")).and_then(|n| styles.all("page-layout").into_iter().find(|p| p.attr("name") == Some(n)));
        (m, props.and_then(|p| p.child("page-layout-properties")))
    }
}

pub fn text(data: &[u8]) -> Result<Vec<Section>> {
    let (zip, content, styles) = load(data)?;
    let c = parse(&content).ok_or_else(|| Error::new("El documento está dañado"))?;
    let st = parse(&styles);
    let trees: Vec<_> = st.iter().chain([&c]).collect();
    let o = Odf::new(&zip, &trees);
    let body = c.root_element().path("body/text").ok_or_else(|| Error::new("El documento está vacío"))?;
    let mut s = Section::letter(SERIF, 12.0);
    if let Some(st) = &st {
        let master = body.all("p").first().map(|p| o.style("paragraph", p.attr("style-name")).master).unwrap_or_default();
        let (m, p) = o.page_layout(st.root_element(), &master);
        if let Some(p) = p {
            let g = |k: &str, d: f64| p.attr(k).and_then(length).unwrap_or(d);
            let all = g("margin", 56.7);
            (s.width, s.height) = (g("page-width", 612.0), g("page-height", 792.0));
            s.margins = (g("margin-left", all), g("margin-top", all), g("margin-right", all), g("margin-bottom", all));
        }
        if let Some(h) = m.and_then(|m| m.child("header")) {
            s.header = o.blocks(h, None, 1);
            s.margins.1 += 20.0;
        }
        if let Some(f) = m.and_then(|m| m.child("footer")) {
            s.footer = o.blocks(f, None, 1);
            s.margins.3 += 20.0;
        }
    }
    s.blocks = o.blocks(body, None, 0);
    Ok(vec![s])
}

pub fn sheets(data: &[u8]) -> Result<Vec<Section>> {
    let (zip, content, styles) = load(data)?;
    let c = parse(&content).ok_or_else(|| Error::new("El documento está dañado"))?;
    let st = parse(&styles);
    let trees: Vec<_> = st.iter().chain([&c]).collect();
    let o = Odf::new(&zip, &trees);
    let mut out = Vec::new();
    for t in c.root_element().all("table") {
        let mut widths = Vec::new();
        for c in t.all("table-column") {
            let w = o.style("table-column", c.attr("style-name")).width.unwrap_or(64.0);
            widths.extend(std::iter::repeat_n(w, c.num("number-columns-repeated").unwrap_or(1.0).clamp(1.0, 256.0) as usize));
        }
        let mut cells: Vec<Vec<SheetCell>> = Vec::new();
        for r in t.all("table-row") {
            let mut row = Vec::new();
            for c in r.children().filter(|c| c.is("table-cell") || c.is("covered-table-cell")) {
                let n = c.num("number-columns-repeated").unwrap_or(1.0) as usize;
                let s = o.style("table-cell", c.attr("style-name"));
                let text = c.kids("p").iter().map(|p| p.all_text()).collect::<Vec<_>>().join("\n");
                let numeric = matches!(c.attr("value-type"), Some("float" | "currency" | "percentage" | "date" | "time"));
                let align = if s.para.align != Align::Left { s.para.align } else if numeric { Align::Right } else { Align::Left };
                let cell = SheetCell { run: Run { text, ..s.run }, align, back: s.back, span: c.num("number-columns-spanned").unwrap_or(1.0) as usize, covered: c.is("covered-table-cell") };
                let n = if cell.is_empty() { n.min(256) } else { n.min(1024) };
                row.extend(std::iter::repeat_n(cell, n));
            }
            while row.last().is_some_and(SheetCell::is_empty) {
                row.pop();
            }
            let n = r.num("number-rows-repeated").unwrap_or(1.0) as usize;
            let n = if row.is_empty() { n.min(200) } else { n.min(2000) };
            cells.extend(std::iter::repeat_n(row, n));
        }
        out.extend(sheet::section(t.attr("name").unwrap_or(""), cells, &widths, &[]));
    }
    if out.is_empty() { Err(Error::new("El libro está vacío")) } else { Ok(out) }
}

pub fn slides(data: &[u8]) -> Result<Vec<Slide>> {
    let (zip, content, styles) = load(data)?;
    let c = parse(&content).ok_or_else(|| Error::new("El documento está dañado"))?;
    let st = parse(&styles);
    let trees: Vec<_> = st.iter().chain([&c]).collect();
    let o = Odf::new(&zip, &trees);
    let mut out = Vec::new();
    for p in c.root_element().all("page") {
        let mut s = Slide { width: 720.0, height: 540.0, back: Some(Fill::Color((1.0, 1.0, 1.0))), shapes: Vec::new() };
        if let Some(st) = &st {
            let (m, props) = o.page_layout(st.root_element(), p.attr("master-page-name").unwrap_or(""));
            if let Some(pr) = props {
                s.width = pr.attr("page-width").and_then(length).unwrap_or(720.0);
                s.height = pr.attr("page-height").and_then(length).unwrap_or(540.0);
            }
            if let Some(m) = m {
                if let Some(f) = o.style("drawing-page", m.attr("style-name")).fill {
                    s.back = Some(Fill::Color(f));
                }
                shapes(&o, m, &mut s.shapes, true, 0);
            }
        }
        if let Some(f) = o.style("drawing-page", p.attr("style-name")).fill {
            s.back = Some(Fill::Color(f));
        }
        shapes(&o, p, &mut s.shapes, false, 0);
        out.push(s);
    }
    if out.is_empty() { Err(Error::new("La presentación está vacía")) } else { Ok(out) }
}

fn shapes(o: &Odf<'_, '_>, parent: N<'_, '_>, out: &mut Vec<Shape>, master: bool, depth: usize) {
    if depth > 16 {
        return;
    }
    for n in parent.children().filter(Node::is_element) {
        let kind = match n.tag_name().name() {
            "g" => {
                shapes(o, n, out, master, depth + 1);
                continue;
            }
            // Los huecos del patrón («Pulse para añadir un título») no se enseñan.
            "frame" if master && n.attr("class").is_some() => continue,
            "frame" | "rect" | "text-box" => ShapeKind::Rect,
            "ellipse" | "circle" => ShapeKind::Ellipse,
            "line" | "connector" => ShapeKind::Line,
            "custom-shape" => match n.child("enhanced-geometry").and_then(|g| g.attr("type")) {
                Some("ellipse") => ShapeKind::Ellipse,
                Some("round-rectangle") => ShapeKind::Round,
                _ => ShapeKind::Rect,
            },
            _ => continue,
        };
        let g = |k: &str| n.attr(k).and_then(length);
        let st = o.styles.get(&("graphic".to_string(), n.attr("style-name").unwrap_or("").to_string())).cloned().unwrap_or_else(|| o.style("presentation", n.attr("style-name")));
        let mut s = Shape { kind, x: g("x").unwrap_or(0.0), y: g("y").unwrap_or(0.0), w: g("width").unwrap_or(0.0), h: g("height").unwrap_or(0.0), ..Shape::default() };
        if kind == ShapeKind::Line {
            let (x1, y1, x2, y2) = (g("x1").unwrap_or(0.0), g("y1").unwrap_or(0.0), g("x2").unwrap_or(0.0), g("y2").unwrap_or(0.0));
            (s.x, s.y, s.w, s.h) = (x1, y1, x2 - x1, y2 - y1);
        }
        s.fill = st.fill.map(Fill::Color);
        s.stroke = st.stroke.map(|c| (c, 1.0));
        if n.is("frame") {
            if let Some(i) = o.picture(n) {
                s.fill = Some(Fill::Image(i));
            }
            s.blocks = n.child("text-box").map(|b| o.blocks(b, None, 0)).unwrap_or_default();
            if let Some(t) = n.child("table") {
                s.blocks.push(o.table(t, 0));
            }
        } else {
            s.blocks = o.blocks(n, None, 0);
        }
        // El cuerpo del estilo gráfico manda donde el párrafo no dice nada.
        for b in &mut s.blocks {
            if let Block::Para(p) = b {
                for r in &mut p.runs {
                    r.size = r.size.or(st.run.size).or(Some(18.0));
                    r.color = r.color.or(st.run.color);
                    r.font = r.font.take().or(st.run.font.clone()).or(Some(SANS.into()));
                }
            }
        }
        out.push(s);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lengths() {
        assert!((super::length("2.54cm").unwrap() - 72.0).abs() < 0.01);
        assert_eq!(super::length("12pt"), Some(12.0));
        assert_eq!(super::length("50%"), None);
    }
}

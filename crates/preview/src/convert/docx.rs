//! Word (`.docx`): estilos heredados, listas, tablas, imágenes, enlaces, cabeceras y pies.

use super::flow::{Align, Block, Cell, Para, Rgb, Run, Section, Table, PAGE_FIELD};
use super::html::css_color;
use crate::xml::{parse, NodeExt};
use crate::zipread::{resolve, Zip};
use crate::{raster, Error, Result};
use roxmltree::Node;
use std::collections::HashMap;

type N<'a, 'i> = Node<'a, 'i>;

const TWIP: f64 = 1.0 / 20.0;
const EMU: f64 = 1.0 / 12700.0;

#[derive(Clone, Default)]
struct Style {
    run: Run,
    para: Para,
    /// Regla de interlineado exacta, en puntos.
    num: Option<(String, usize)>,
}

type Rels = HashMap<String, (String, bool)>;

/// Relaciones de una parte: identificador → (destino ya resuelto, si es externo).
pub fn relations(zip: &Zip<'_>, part: &str) -> Rels {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
    let Some(t) = zip.text(&name) else { return Rels::new() };
    let Some(d) = parse(&t) else { return Rels::new() };
    d.root_element()
        .kids("Relationship")
        .into_iter()
        .filter_map(|r| {
            let ext = r.attr("TargetMode") == Some("External");
            let target = r.attr("Target")?;
            Some((r.attr("Id")?.to_string(), (if ext { target.into() } else { resolve(part, target) }, ext)))
        })
        .collect()
}

pub fn hex(s: &str) -> Option<Rgb> {
    (s.len() == 6).then(|| css_color(&format!("#{s}"))).flatten()
}

fn flag(n: Option<N<'_, '_>>, old: bool) -> bool {
    n.map_or(old, |n| !matches!(n.attr("val"), Some("0" | "false" | "off" | "none")))
}

struct Doc<'z, 'd> {
    zip: &'z Zip<'d>,
    styles: HashMap<String, Style>,
    default: Style,
    /// (lista, nivel) → (formato, texto, sangría, colgante, inicio).
    levels: HashMap<(String, usize), Level>,
    counters: HashMap<(String, usize), i64>,
    theme_fonts: (Option<String>, Option<String>),
}

#[derive(Clone, Default)]
struct Level {
    format: String,
    text: String,
    left: Option<f64>,
    start: i64,
}

impl Doc<'_, '_> {
    fn run_props(&self, p: N<'_, '_>, r: &mut Run) {
        r.bold = flag(p.child("b"), r.bold);
        r.italic = flag(p.child("i"), r.italic);
        r.underline = flag(p.child("u"), r.underline);
        r.strike = flag(p.child("strike").or(p.child("dstrike")), r.strike);
        if let Some(s) = p.child("sz").and_then(|s| s.num("val")) {
            r.size = Some((s / 2.0).clamp(1.0, 400.0));
        }
        if let Some(c) = p.child("color").and_then(|c| c.attr("val")) {
            r.color = hex(c);
        }
        if let Some(f) = p.child("rFonts") {
            let theme = f.attr("asciiTheme").and_then(|t| if t.starts_with("major") { self.theme_fonts.0.clone() } else { self.theme_fonts.1.clone() });
            if let Some(f) = f.attr("ascii").map(str::to_owned).or(theme) {
                r.font = Some(super::font_stack(&f));
            }
        }
        if let Some(h) = p.child("highlight").and_then(|h| h.attr("val")) {
            r.back = css_color(&h.to_ascii_lowercase().replace("dark", ""));
        }
        if let Some(h) = p.child("shd").and_then(|h| h.attr("fill")) {
            r.back = hex(h).or(r.back);
        }
        match p.child("vertAlign").and_then(|v| v.attr("val")) {
            Some("superscript") => r.script = 1,
            Some("subscript") => r.script = -1,
            Some(_) => r.script = 0,
            None => {}
        }
    }

    fn para_props(&self, p: N<'_, '_>, s: &mut Style) {
        if let Some(j) = p.child("jc").and_then(|j| j.attr("val")) {
            s.para.align = match j {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                "both" | "distribute" => Align::Justify,
                _ => Align::Left,
            };
        }
        if let Some(i) = p.child("ind") {
            if let Some(v) = i.num("left").or(i.num("start")) {
                s.para.left = v * TWIP;
            }
            if let Some(v) = i.num("right").or(i.num("end")) {
                s.para.right = v * TWIP;
            }
            if let Some(v) = i.num("firstLine") {
                s.para.first = v * TWIP;
            }
            if let Some(v) = i.num("hanging") {
                s.para.first = -v * TWIP;
            }
        }
        if let Some(i) = p.child("spacing") {
            if let Some(v) = i.num("before") {
                s.para.before = v * TWIP;
            }
            if let Some(v) = i.num("after") {
                s.para.after = v * TWIP;
            }
            if let (Some(v), None | Some("auto")) = (i.num("line"), i.attr("lineRule")) {
                s.para.spacing = (v / 240.0).clamp(0.6, 4.0);
            }
        }
        if let Some(b) = p.child("shd").and_then(|h| h.attr("fill")) {
            s.para.back = hex(b);
        }
        if let Some(l) = p.child("outlineLvl").and_then(|l| l.num("val")) {
            s.para.heading = if l < 6.0 { l as u8 + 1 } else { 0 };
        }
        if let Some(n) = p.child("numPr") {
            let level = n.child("ilvl").and_then(|l| l.num("val")).unwrap_or(s.num.as_ref().map_or(0.0, |n| n.1 as f64)) as usize;
            let id = n.child("numId").and_then(|l| l.attr("val")).map(str::to_owned).or(s.num.clone().map(|n| n.0));
            s.num = id.filter(|i| i != "0").map(|i| (i, level));
        }
    }

    fn load_styles(&mut self, text: &str) {
        let Some(d) = parse(text) else { return };
        let root = d.root_element();
        if let Some(p) = root.path("docDefaults/rPrDefault/rPr") {
            let mut r = self.default.run.clone();
            self.run_props(p, &mut r);
            self.default.run = r;
        }
        if let Some(p) = root.path("docDefaults/pPrDefault/pPr") {
            let mut s = self.default.clone();
            self.para_props(p, &mut s);
            self.default = s;
        }
        let nodes: HashMap<&str, N<'_, '_>> = root.kids("style").into_iter().filter_map(|s| Some((s.attr("styleId")?, s))).collect();
        for (id, n) in &nodes {
            // De la raíz de la herencia hacia el propio estilo.
            let mut chain = vec![*n];
            while let Some(b) = chain.last().and_then(|n| n.child("basedOn")?.attr("val")).and_then(|b| nodes.get(b)) {
                if chain.len() > 20 {
                    break;
                }
                chain.push(*b);
            }
            let mut s = self.default.clone();
            for n in chain.iter().rev() {
                if let Some(p) = n.child("rPr") {
                    self.run_props(p, &mut s.run);
                }
                if let Some(p) = n.child("pPr") {
                    self.para_props(p, &mut s);
                }
                let name = n.child("name").and_then(|n| n.attr("val")).unwrap_or("").to_ascii_lowercase();
                if let Some(l) = name.strip_prefix("heading ").and_then(|l| l.parse().ok()) {
                    s.para.heading = l;
                }
            }
            if n.attr("default") == Some("1") && n.attr("type") == Some("paragraph") {
                self.styles.insert(String::new(), s.clone());
            }
            self.styles.insert((*id).to_string(), s);
        }
    }

    fn load_numbering(&mut self, text: &str) {
        let Some(d) = parse(text) else { return };
        let root = d.root_element();
        let abs: HashMap<&str, N<'_, '_>> = root.kids("abstractNum").into_iter().filter_map(|a| Some((a.attr("abstractNumId")?, a))).collect();
        for n in root.kids("num") {
            let (Some(id), Some(a)) = (n.attr("numId"), n.child("abstractNumId").and_then(|a| abs.get(a.attr("val")?))) else { continue };
            for l in a.kids("lvl") {
                let val = |k: &str| l.child(k).and_then(|v| v.attr("val"));
                let level = Level {
                    format: val("numFmt").unwrap_or("decimal").into(),
                    text: val("lvlText").unwrap_or("").into(),
                    left: l.path("pPr/ind").and_then(|i| i.num("left").or(i.num("start"))).map(|v| v * TWIP),
                    start: val("start").and_then(|s| s.parse().ok()).unwrap_or(1),
                };
                self.levels.insert((id.into(), l.num("ilvl").unwrap_or(0.0) as usize), level);
            }
        }
    }

    fn marker(&mut self, id: &str, level: usize) -> Option<(String, Option<f64>)> {
        let l = self.levels.get(&(id.to_string(), level))?.clone();
        for deeper in level + 1..9 {
            self.counters.remove(&(id.to_string(), deeper));
        }
        let n = self.counters.entry((id.to_string(), level)).or_insert(l.start - 1);
        *n += 1;
        if l.format == "none" {
            return Some((String::new(), l.left));
        }
        if l.format == "bullet" {
            let c = l.text.chars().next().unwrap_or('•');
            // Los de la fuente Symbol/Wingdings van en la zona privada.
            let c = match c as u32 {
                0xF0A7 | 0xA7 => '▪',
                0xF0D8 => '➢',
                0xF0FC => '✓',
                0xE000..=0xF8FF | 0xB7 => '•',
                _ if c == 'o' => '◦',
                _ => c,
            };
            return Some((c.to_string(), l.left));
        }
        let mut t = l.text.clone();
        for k in 0..=level {
            let key = (id.to_string(), k);
            let v = self.counters.get(&key).copied().unwrap_or(1);
            let f = self.levels.get(&key).map_or("decimal", |l| l.format.as_str());
            t = t.replace(&format!("%{}", k + 1), &number(v, f));
        }
        Some((t, l.left))
    }

    fn blocks(&mut self, parent: N<'_, '_>, rels: &Rels, depth: usize) -> Vec<Block> {
        let mut out = Vec::new();
        if depth > 24 {
            return out;
        }
        for n in parent.children().filter(Node::is_element) {
            match n.tag_name().name() {
                "p" => self.paragraph(n, rels, depth, &mut out),
                "tbl" => self.table(n, rels, depth, &mut out),
                "sdt" => {
                    if let Some(c) = n.child("sdtContent") {
                        out.extend(self.blocks(c, rels, depth + 1));
                    }
                }
                "ins" | "smartTag" | "customXml" => out.extend(self.blocks(n, rels, depth + 1)),
                _ => {}
            }
        }
        out
    }

    fn paragraph(&mut self, n: N<'_, '_>, rels: &Rels, depth: usize, out: &mut Vec<Block>) {
        let props = n.child("pPr");
        let id = props.and_then(|p| p.child("pStyle")?.attr("val")).unwrap_or("");
        let mut s = self.styles.get(id).or(self.styles.get("")).cloned().unwrap_or(self.default.clone());
        if let Some(p) = props {
            self.para_props(p, &mut s);
        }
        if let Some((id, level)) = s.num.clone() {
            if let Some((m, left)) = self.marker(&id, level) {
                let own = props.and_then(|p| p.child("ind")?.num("left"));
                if own.is_none() {
                    s.para.left = left.unwrap_or(18.0 * (level + 1) as f64);
                }
                s.para.first = 0.0;
                s.para.marker = Some(m).filter(|m| !m.is_empty());
            }
        }
        if s.para.spacing > 0.0 {
            // Word mide el interlineado sobre el natural de la fuente.
            s.para.spacing *= 1.02;
        }
        let mut extra = Vec::new();
        let mut state = Field::default();
        let mut runs = Vec::new();
        self.runs(n, &s, None, rels, depth, &mut runs, &mut extra, &mut state);
        let empty = runs.is_empty();
        let mut chunk = Vec::new();
        let emit = |chunk: &mut Vec<Run>, out: &mut Vec<Block>, force: bool| {
            if chunk.is_empty() && !force {
                return;
            }
            let runs = if chunk.is_empty() { vec![Run { text: " ".into(), ..s.run.clone() }] } else { std::mem::take(chunk) };
            out.push(Block::Para(Para { runs, ..s.para.clone() }));
        };
        for r in runs {
            if r.text == "\u{c}" {
                emit(&mut chunk, out, false);
                out.push(Block::Break);
            } else {
                chunk.push(r);
            }
        }
        emit(&mut chunk, out, empty && extra.is_empty());
        for b in &mut extra {
            if let Block::Image { align, .. } = b {
                *align = s.para.align;
            }
        }
        out.append(&mut extra);
        if props.is_some_and(|p| p.child("sectPr").is_some_and(|s| s.child("type").and_then(|t| t.attr("val")) != Some("continuous"))) {
            out.push(Block::Break);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn runs(&mut self, n: N<'_, '_>, s: &Style, link: Option<&str>, rels: &Rels, depth: usize, out: &mut Vec<Run>, extra: &mut Vec<Block>, f: &mut Field) {
        if depth > 40 {
            return;
        }
        for c in n.children().filter(Node::is_element) {
            match c.tag_name().name() {
                "r" => {
                    let mut r = s.run.clone();
                    if let Some(p) = c.child("rPr") {
                        if let Some(st) = p.child("rStyle").and_then(|s| self.styles.get(s.attr("val")?)) {
                            // Solo lo que el estilo de carácter cambia respecto al documento.
                            let d = &self.default.run;
                            r.bold |= st.run.bold;
                            r.italic |= st.run.italic;
                            r.underline |= st.run.underline;
                            if st.run.color != d.color {
                                r.color = st.run.color;
                            }
                            if st.run.font != d.font {
                                r.font.clone_from(&st.run.font);
                            }
                            if st.run.size != d.size {
                                r.size = st.run.size;
                            }
                        }
                        self.run_props(p, &mut r);
                        if flag(p.child("vanish"), false) {
                            continue;
                        }
                        if flag(p.child("caps"), false) {
                            r.text = "\u{1}".into();
                        }
                    }
                    let caps = !std::mem::take(&mut r.text).is_empty();
                    r.link = link.map(str::to_owned);
                    for t in c.children().filter(Node::is_element) {
                        let text = match t.tag_name().name() {
                            "t" => t.all_text(),
                            "tab" | "ptab" => "\u{2003}\u{2003}".into(),
                            "br" | "cr" => if t.attr("type") == Some("page") { "\u{c}".into() } else { "\n".into() },
                            "noBreakHyphen" => "\u{2011}".into(),
                            "sym" => t.attr("char").and_then(|h| u32::from_str_radix(h, 16).ok()).map_or(String::new(), |v| char::from_u32(v).filter(|c| !('\u{e000}'..='\u{f8ff}').contains(c)).unwrap_or('•').to_string()),
                            "fldChar" => {
                                match t.attr("fldCharType") {
                                    Some("begin") => *f = Field { inside: true, ..Field::default() },
                                    Some("separate") => f.result = true,
                                    _ => *f = Field::default(),
                                }
                                String::new()
                            }
                            "instrText" => {
                                f.page |= t.all_text().trim().starts_with("PAGE") && !t.all_text().contains("PAGEREF");
                                String::new()
                            }
                            "drawing" | "pict" | "object" => {
                                self.drawing(t, rels, depth, extra);
                                String::new()
                            }
                            "AlternateContent" => {
                                if let Some(ch) = t.child("Choice").or(t.child("Fallback")) {
                                    for d in ch.children().filter(Node::is_element) {
                                        self.drawing(d, rels, depth, extra);
                                    }
                                }
                                String::new()
                            }
                            _ => String::new(),
                        };
                        if text.is_empty() {
                            continue;
                        }
                        let text = if f.inside && f.result && f.page { if f.done { continue } else { f.done = true; PAGE_FIELD.to_string() } } else if f.inside && !f.result { continue } else { text };
                        out.push(Run { text: if caps { text.to_uppercase() } else { text }, ..r.clone() });
                    }
                }
                "hyperlink" => {
                    let url = c.attr("id").and_then(|i| rels.get(i)).filter(|r| r.1).map(|r| r.0.clone());
                    self.runs(c, s, url.as_deref().or(link), rels, depth + 1, out, extra, f);
                }
                "fldSimple" if c.attr("instr").is_some_and(|i| i.trim().starts_with("PAGE")) => out.push(Run { text: PAGE_FIELD.to_string(), ..s.run.clone() }),
                "ins" | "smartTag" | "fldSimple" | "customXml" | "dir" | "bdo" => self.runs(c, s, link, rels, depth + 1, out, extra, f),
                "sdt" => {
                    if let Some(c) = c.child("sdtContent") {
                        self.runs(c, s, link, rels, depth + 1, out, extra, f);
                    }
                }
                // Fórmulas: al menos su texto.
                "oMath" | "oMathPara" => out.push(Run { text: c.all("t").iter().map(|t| t.all_text()).collect(), italic: true, ..s.run.clone() }),
                _ => {}
            }
        }
    }

    fn drawing(&mut self, d: N<'_, '_>, rels: &Rels, depth: usize, extra: &mut Vec<Block>) {
        for b in d.all("txbxContent") {
            // Uno dentro de otro ya sale con el de fuera.
            if b.ancestors().skip(1).filter(|a| a.is("txbxContent")).count() == 0 || depth == 0 {
                extra.extend(self.blocks(b, rels, depth + 1));
            }
        }
        for b in d.all("blip").into_iter().chain(d.all("imagedata")) {
            let Some(target) = b.attr("embed").or(b.attr("id")).and_then(|i| rels.get(i)).filter(|r| !r.1) else { continue };
            let Some(image) = image(self.zip, &target.0) else { continue };
            let ext = d.all("extent").first().copied();
            let (mut w, mut h) = (image.width as f64 * 0.75, image.height as f64 * 0.75);
            if let Some((x, y)) = ext.and_then(|e| Some((e.num("cx")? * EMU, e.num("cy")? * EMU))).filter(|s| s.0 > 0.5 && s.1 > 0.5) {
                (w, h) = (x, y);
            }
            extra.push(Block::Image { image, w, h, align: Align::Left });
        }
    }

    fn table(&mut self, t: N<'_, '_>, rels: &Rels, depth: usize, out: &mut Vec<Block>) {
        let cols: Vec<f64> = t.child("tblGrid").map(|g| g.kids("gridCol").iter().map(|c| c.num("w").unwrap_or(0.0) * TWIP).collect()).unwrap_or_default();
        let props = t.child("tblPr");
        let styled = props.and_then(|p| p.child("tblStyle")).is_some();
        let edges = props.and_then(|p| p.child("tblBorders"));
        let visible = |n: N<'_, '_>| n.children().any(|b| b.is_element() && !matches!(b.attr("val"), Some("nil" | "none")));
        let any_cell = t.all("tcBorders").into_iter().any(visible);
        let border = (edges.map_or(styled, visible) || any_cell).then(|| {
            let c = edges.and_then(|e| e.children().find(Node::is_element)).and_then(|b| hex(b.attr("color")?));
            c.unwrap_or((0.45, 0.45, 0.47))
        });
        let mut table = Table { cols: if cols.iter().sum::<f64>() > 10.0 { cols } else { Vec::new() }, border, padding: (5.4, 2.0), ..Table::default() };
        for r in t.children().filter(|n| n.is("tr") || n.is("sdt")) {
            let r = if r.is("sdt") { r.path("sdtContent/tr").unwrap_or(r) } else { r };
            let mut row = Vec::new();
            for c in r.kids("tc") {
                let p = c.child("tcPr");
                let merge = p.and_then(|p| p.child("vMerge"));
                row.push(Cell {
                    span: p.and_then(|p| p.child("gridSpan")?.num("val")).unwrap_or(1.0) as usize,
                    back: p.and_then(|p| p.child("shd")).and_then(|s| hex(s.attr("fill")?)),
                    merged: merge.is_some_and(|m| m.attr("val") != Some("restart")),
                    blocks: self.blocks(c, rels, depth + 1),
                });
            }
            table.heights.push(r.path("trPr/trHeight").and_then(|h| h.num("val")).unwrap_or(0.0) * TWIP);
            table.rows.push(row);
        }
        out.push(Block::Table(table));
    }
}

#[derive(Default)]
struct Field {
    inside: bool,
    result: bool,
    page: bool,
    done: bool,
}

pub fn image(zip: &Zip<'_>, name: &str) -> Option<raster::Raster> {
    let data = zip.read(name)?;
    raster::decode_bytes(&data).ok().or_else(|| {
        let ext = name.rsplit('.').next().unwrap_or("bin");
        raster::decode_via_file(&data, ext).ok()
    })
}

pub fn number(v: i64, format: &str) -> String {
    let roman = |mut v: i64| {
        let mut s = String::new();
        for (n, r) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
            while v >= n {
                s += r;
                v -= n;
            }
        }
        s
    };
    let letter = |v: i64| {
        let c = char::from(b'a' + ((v - 1).rem_euclid(26)) as u8);
        c.to_string().repeat(((v - 1) / 26 + 1).clamp(1, 8) as usize)
    };
    match format {
        "lowerLetter" | "a" => letter(v),
        "upperLetter" | "A" => letter(v).to_uppercase(),
        "lowerRoman" | "i" if (1..4000).contains(&v) => roman(v),
        "upperRoman" | "I" if (1..4000).contains(&v) => roman(v).to_uppercase(),
        "decimalZero" => format!("{v:02}"),
        _ => v.to_string(),
    }
}

pub fn convert(data: &[u8]) -> Result<Vec<Section>> {
    let zip = Zip::open(data)?;
    let main = relations(&zip, "").into_values().map(|r| r.0).find(|t| t.ends_with("document.xml") || t.starts_with("word/document")).unwrap_or_else(|| "word/document.xml".into());
    let text = zip.text(&main).ok_or_else(|| Error::new("El documento está dañado"))?;
    let tree = parse(&text).ok_or_else(|| Error::new("El documento está dañado"))?;
    let body = tree.root_element().child("body").ok_or_else(|| Error::new("El documento está vacío"))?;
    let rels = relations(&zip, &main);
    let part = |suffix: &str| rels.values().find(|r| r.0.ends_with(suffix)).and_then(|r| zip.text(&r.0));
    let mut d = Doc {
        zip: &zip,
        styles: HashMap::new(),
        default: Style { run: Run { size: Some(10.0), ..Run::default() }, ..Style::default() },
        levels: HashMap::new(),
        counters: HashMap::new(),
        theme_fonts: (None, None),
    };
    if let Some(t) = rels.values().find(|r| r.0.contains("theme/theme")).and_then(|r| zip.text(&r.0)) {
        if let Some(x) = parse(&t) {
            let face = |k: &'static str| x.root_element().all(k).first().and_then(|f| f.child("latin")?.attr("typeface")).map(str::to_owned);
            d.theme_fonts = (face("majorFont"), face("minorFont"));
        }
    }
    if let Some(t) = part("styles.xml") {
        d.load_styles(&t);
    }
    if let Some(t) = part("numbering.xml") {
        d.load_numbering(&t);
    }
    let mut s = Section::letter(super::flow::SERIF, d.default.run.size.unwrap_or(10.0));
    if let Some(sect) = body.child("sectPr").or_else(|| body.all("sectPr").last().copied()) {
        if let Some((w, h)) = sect.child("pgSz").and_then(|p| Some((p.num("w")? * TWIP, p.num("h")? * TWIP))) {
            (s.width, s.height) = (w.clamp(72.0, 5000.0), h.clamp(72.0, 5000.0));
        }
        if let Some(m) = sect.child("pgMar") {
            let g = |k: &str, d: f64| m.num(k).map_or(d, |v| (v.abs() * TWIP).min(400.0));
            s.margins = (g("left", 72.0), g("top", 72.0), g("right", 72.0), g("bottom", 72.0));
        }
        for (kind, slot) in [("headerReference", 0), ("footerReference", 1)] {
            let refs = sect.kids(kind);
            let Some(r) = refs.iter().find(|r| r.attr("type") == Some("default")).or(refs.first()) else { continue };
            let Some(name) = r.attr("id").and_then(|i| rels.get(i)).map(|r| r.0.clone()) else { continue };
            let Some(t) = zip.text(&name) else { continue };
            let Some(x) = parse(&t) else { continue };
            let blocks = d.blocks(x.root_element(), &relations(&zip, &name), 1);
            if slot == 0 { s.header = blocks } else { s.footer = blocks }
        }
    }
    s.blocks = d.blocks(body, &rels, 0);
    while matches!(s.blocks.last(), Some(Block::Break)) {
        s.blocks.pop();
    }
    Ok(vec![s])
}

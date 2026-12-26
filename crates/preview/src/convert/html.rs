//! HTML (y con él Markdown y EPUB) a bloques. Analizador tolerante, sin red ni scripts: solo la
//! estructura y un puñado de estilos.

use super::flow::{Align, Block, Cell, Para, Rgb, Run, Table, MONO};
use crate::raster::Raster;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct Node {
    pub tag: String,
    pub attrs: HashMap<String, String>,
    pub kids: Vec<Node>,
    /// Solo en los nodos de texto (`tag` vacío).
    pub text: String,
}

const VOID: &[&str] = &["br", "hr", "img", "input", "meta", "link", "area", "base", "col", "embed", "source", "track", "wbr"];
const MAX_DEPTH: usize = 200;

pub fn entity(s: &str) -> Option<String> {
    let c = match s {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "deg" => '°',
        "euro" => '€',
        "times" => '×',
        "rarr" => '→',
        "larr" => '←',
        "iexcl" => '¡',
        "iquest" => '¿',
        "shy" => '\u{ad}',
        _ => {
            if let Some(n) = s.strip_prefix('#') {
                let v = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
                return char::from_u32(v).map(String::from);
            }
            // á, ñ, ü… por su letra y su acento.
            let (base, mark) = s.split_at_checked(1)?;
            let comb = match mark {
                "acute" => '\u{301}',
                "grave" => '\u{300}',
                "circ" => '\u{302}',
                "tilde" => '\u{303}',
                "uml" => '\u{308}',
                "cedil" => '\u{327}',
                "ring" => '\u{30a}',
                _ => return None,
            };
            let t = format!("{base}{comb}");
            return Some(glib::normalize(t, glib::NormalizeMode::DefaultCompose).to_string());
        }
    };
    Some(c.to_string())
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out += &rest[..i];
        rest = &rest[i..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';').map(|(e, _)| e);
        match end.and_then(|e| Some((e, entity(&rest[1..e])?))) {
            Some((e, v)) => {
                out += &v;
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Cierra lo que HTML deja sin cerrar: `<p>` ante un bloque, `<li>` ante otro…
fn closes(open: &str, new: &str) -> bool {
    match open {
        "p" => matches!(
            new,
            "p" | "div" | "ul" | "ol" | "table" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "blockquote" | "hr" | "section" | "article"
        ),
        "li" => new == "li",
        "td" | "th" => matches!(new, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(new, "tr" | "tbody" | "tfoot"),
        "dt" | "dd" => matches!(new, "dt" | "dd"),
        "option" => new == "option",
        _ => false,
    }
}

pub fn parse(src: &str) -> Node {
    let mut stack = vec![Node { tag: "root".into(), ..Node::default() }];
    let mut rest = src;
    let pop = |stack: &mut Vec<Node>| {
        if stack.len() > 1 {
            let n = stack.pop().expect("comprobado");
            stack.last_mut().expect("raíz").kids.push(n);
        }
    };
    while !rest.is_empty() {
        let Some(i) = rest.find('<') else {
            push_text(&mut stack, rest);
            break;
        };
        push_text(&mut stack, &rest[..i]);
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").unwrap_or(r.len());
            push_text(&mut stack, &r[..e]);
            rest = r.get(e + 3..).unwrap_or("");
            continue;
        }
        let next = rest[1..].chars().next().unwrap_or(' ');
        if !(next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?')) {
            push_text(&mut stack, "<");
            rest = &rest[1..];
            continue;
        }
        // El `>` que cierra, fuera de comillas.
        let mut quote = None;
        let end = rest.char_indices().skip(1).find(|&(_, c)| {
            match quote {
                Some(q) if c == q => quote = None,
                None if c == '"' || c == '\'' => quote = Some(c),
                _ => {}
            }
            quote.is_none() && c == '>'
        });
        let Some((e, _)) = end else { break };
        let body = &rest[1..e];
        rest = &rest[e + 1..];
        if body.starts_with(['!', '?']) {
            continue;
        }
        if let Some(name) = body.strip_prefix('/') {
            let name = local(name.trim());
            if let Some(at) = stack.iter().rposition(|n| n.tag == name).filter(|&a| a > 0) {
                while stack.len() > at {
                    pop(&mut stack);
                }
            }
            continue;
        }
        let self_closed = body.ends_with('/');
        let body = body.trim_end_matches('/');
        let cut = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
        let tag = local(&body[..cut]);
        while stack.last().is_some_and(|n| closes(&n.tag, &tag)) {
            pop(&mut stack);
        }
        let node = Node { attrs: attributes(&body[cut..]), tag: tag.clone(), ..Node::default() };
        if matches!(tag.as_str(), "script" | "style" | "title" | "textarea") && !self_closed {
            let close = format!("</{tag}");
            let low = rest.to_ascii_lowercase();
            let at = low.find(&close).unwrap_or(rest.len());
            let mut node = node;
            node.text = rest[..at].into();
            rest = rest[at..].find('>').map_or("", |g| &rest[at + g + 1..]);
            stack.last_mut().expect("raíz").kids.push(node);
            continue;
        }
        if self_closed || VOID.contains(&tag.as_str()) || stack.len() > MAX_DEPTH {
            stack.last_mut().expect("raíz").kids.push(node);
        } else {
            stack.push(node);
        }
    }
    while stack.len() > 1 {
        pop(&mut stack);
    }
    stack.pop().unwrap_or_default()
}

fn local(tag: &str) -> String {
    tag.rsplit(':').next().unwrap_or(tag).to_ascii_lowercase()
}

fn push_text(stack: &mut [Node], s: &str) {
    if !s.is_empty() {
        if let Some(n) = stack.last_mut() {
            n.kids.push(Node { text: unescape(s), ..Node::default() });
        }
    }
}

fn attributes(mut s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            return out;
        }
        let cut = s.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(s.len());
        let name = local(&s[..cut]);
        s = s[cut..].trim_start();
        let mut value = String::new();
        if let Some(r) = s.strip_prefix('=') {
            let r = r.trim_start();
            let (v, rest) = match r.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let r = &r[1..];
                    let e = r.find(q).unwrap_or(r.len());
                    (&r[..e], r.get(e + 1..).unwrap_or(""))
                }
                _ => r.split_at(r.find(char::is_whitespace).unwrap_or(r.len())),
            };
            value = unescape(v);
            s = rest;
        } else if cut == 0 {
            s = &s[s.chars().next().map_or(1, char::len_utf8)..];
        }
        if !name.is_empty() {
            out.insert(name, value);
        }
    }
}

impl Node {
    pub fn find(&self, tag: &str) -> Option<&Self> {
        if self.tag == tag {
            return Some(self);
        }
        self.kids.iter().find_map(|k| k.find(tag))
    }

    pub fn plain(&self) -> String {
        self.text.clone() + &self.kids.iter().map(Self::plain).collect::<String>()
    }
}

pub fn css_color(s: &str) -> Option<Rgb> {
    let s = s.trim().to_ascii_lowercase();
    let c = |v: u32| f64::from(v) / 255.0;
    if let Some(h) = s.strip_prefix('#') {
        let v = u32::from_str_radix(h.get(..6).or(h.get(..3))?, 16).ok()?;
        return Some(if h.len() >= 6 {
            (c(v >> 16 & 255), c(v >> 8 & 255), c(v & 255))
        } else {
            (c((v >> 8 & 15) * 17), c((v >> 4 & 15) * 17), c((v & 15) * 17))
        });
    }
    if s.starts_with("rgb") {
        let n: Vec<f64> = s.split(|c: char| !(c.is_ascii_digit() || c == '.')).filter_map(|v| v.parse().ok()).collect();
        if n.get(3) == Some(&0.0) {
            return None;
        }
        return Some((n.first()? / 255.0, n.get(1)? / 255.0, n.get(2)? / 255.0));
    }
    let v: u32 = match s.as_str() {
        "black" => 0,
        "white" => 0xFF_FFFF,
        "red" => 0xFF_0000,
        "green" => 0x00_8000,
        "blue" => 0x00_00FF,
        "gray" | "grey" => 0x80_8080,
        "yellow" => 0xFF_FF00,
        "orange" => 0xFF_A500,
        "purple" => 0x80_0080,
        "navy" => 0x00_0080,
        "teal" => 0x00_8080,
        "maroon" => 0x80_0000,
        "silver" => 0xC0_C0C0,
        "lightgray" | "lightgrey" => 0xD3_D3D3,
        "darkgray" | "darkgrey" => 0xA9_A9A9,
        _ => return None,
    };
    Some((c(v >> 16), c(v >> 8 & 255), c(v & 255)))
}

/// De dónde salen las imágenes: la ruta tal como viene en el documento.
pub type ImageLoader<'a> = &'a dyn Fn(&str) -> Option<Raster>;

#[derive(Clone, Default)]
struct Ctx {
    run: Run,
    align: Align,
    left: f64,
    pre: bool,
    quote: bool,
    size: f64,
}

struct Builder<'a> {
    out: Vec<Block>,
    cur: Vec<Run>,
    images: ImageLoader<'a>,
    marker: Option<String>,
    /// Reglas simples de `<style>`: etiqueta, `.clase` o `etiqueta.clase`.
    css: HashMap<String, Vec<(String, String)>>,
}

const GREY: Rgb = (0.45, 0.45, 0.48);
const CODE: Rgb = (0.955, 0.955, 0.965);

pub fn to_blocks(root: &Node, size: f64, images: ImageLoader<'_>) -> Vec<Block> {
    let mut b = Builder { out: Vec::new(), cur: Vec::new(), images, marker: None, css: HashMap::new() };
    b.collect_css(root, 0);
    b.walk(root, &Ctx { size, ..Ctx::default() }, 0);
    b.flush(&Ctx { size, ..Ctx::default() }, 0, (0.0, 0.0));
    b.out
}

fn declarations(s: &str) -> Vec<(String, String)> {
    s.split(';').filter_map(|d| d.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.replace("!important", "").trim().to_string())).collect()
}

impl Builder<'_> {
    fn collect_css(&mut self, n: &Node, depth: usize) {
        if n.tag == "style" {
            let mut s = n.text.as_str();
            while let Some(open) = s.find('{') {
                let sel = s[..open].rsplit("*/").next().unwrap_or("").trim().to_string();
                let close = s[open..].find('}').map_or(s.len(), |c| open + c);
                if !sel.starts_with('@') {
                    for one in sel.split(',').map(str::trim).filter(|o| !o.is_empty() && !o.contains([' ', '>', ':', '['])) {
                        self.css.entry(one.to_string()).or_default().extend(declarations(&s[open + 1..close]));
                    }
                }
                s = s.get(close + 1..).unwrap_or("");
            }
        }
        if depth < MAX_DEPTH {
            n.kids.iter().for_each(|k| self.collect_css(k, depth + 1));
        }
    }

    /// `false` si el estilo la esconde.
    fn style(&self, n: &Node, c: &mut Ctx) -> bool {
        let mut decl: Vec<(String, String)> = self.css.get(&n.tag).cloned().unwrap_or_default();
        for class in n.attrs.get("class").map(String::as_str).unwrap_or("").split_whitespace() {
            for key in [format!(".{class}"), format!("{}.{class}", n.tag)] {
                decl.extend(self.css.get(&key).cloned().unwrap_or_default());
            }
        }
        decl.extend(n.attrs.get("style").map(|s| declarations(s)).unwrap_or_default());
        if let Some(a) = n.attrs.get("align") {
            decl.push(("text-align".into(), a.clone()));
        }
        for (k, v) in decl {
            match (k.as_str(), v.as_str()) {
                ("display", "none") | ("visibility", "hidden") => return false,
                ("color", v) => c.run.color = css_color(v).or(c.run.color),
                ("background-color" | "background", v) => c.run.back = css_color(v).filter(|c| *c != (1.0, 1.0, 1.0)).or(c.run.back),
                ("font-weight", v) => c.run.bold = v == "bold" || v == "bolder" || v.parse::<u32>().is_ok_and(|w| w >= 600),
                ("font-style", v) => c.run.italic = v == "italic" || v == "oblique",
                ("text-decoration" | "text-decoration-line", v) => {
                    c.run.underline = v.contains("underline");
                    c.run.strike = v.contains("line-through");
                }
                ("text-align", v) => {
                    c.align = match v {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        "justify" => Align::Justify,
                        _ => Align::Left,
                    }
                }
                ("font-size", v) => {
                    let base = c.run.size.unwrap_or(c.size);
                    let num = |s: &str| v.strip_suffix(s).and_then(|n| n.trim().parse::<f64>().ok());
                    let size = num("rem").map(|x| x * c.size).or_else(|| num("em").map(|x| x * base)).or_else(|| num("pt")).or_else(|| num("px").map(|x| x * 0.75)).or_else(|| num("%").map(|x| x * base / 100.0));
                    if let Some(s) = size {
                        c.run.size = Some(s.clamp(4.0, 96.0));
                    }
                }
                _ => {}
            }
        }
        true
    }

    fn flush(&mut self, c: &Ctx, heading: u8, gaps: (f64, f64)) {
        let mut runs = std::mem::take(&mut self.cur);
        if !c.pre {
            if let Some(l) = runs.last_mut() {
                l.text.truncate(l.text.trim_end_matches([' ', '\n']).len());
            }
            if let Some(f) = runs.first_mut() {
                f.text = f.text.trim_start_matches(' ').into();
            }
        }
        // La viñeta espera al primer texto de su elemento.
        if runs.iter().all(|r| r.text.is_empty()) {
            return;
        }
        self.out.push(Block::Para(Para {
            runs,
            align: c.align,
            before: gaps.0,
            after: gaps.1,
            left: c.left,
            marker: self.marker.take(),
            spacing: if c.pre { 1.1 } else { 1.22 },
            back: c.pre.then_some(CODE),
            bar: (c.quote && !c.pre).then_some((0.80, 0.81, 0.84)),
            heading,
            ..Para::default()
        }));
    }

    fn text(&mut self, s: &str, c: &Ctx) {
        let mut t = String::with_capacity(s.len());
        if c.pre {
            t += &s.replace('\r', "").replace('\t', "    ");
        } else {
            let mut space = self.cur.last().is_none_or(|r| r.text.ends_with([' ', '\n']));
            for ch in s.chars() {
                if matches!(ch, ' ' | '\n' | '\t' | '\r') {
                    if !space {
                        t.push(' ');
                    }
                    space = true;
                } else {
                    t.push(ch);
                    space = false;
                }
            }
        }
        if t.is_empty() {
            return;
        }
        match self.cur.last_mut() {
            Some(l) if Run { text: String::new(), ..l.clone() } == c.run => l.text += &t,
            _ => self.cur.push(Run { text: t, ..c.run.clone() }),
        }
    }

    fn kids(&mut self, n: &Node, c: &Ctx, depth: usize) {
        n.kids.iter().for_each(|k| self.walk(k, c, depth + 1));
    }

    fn walk(&mut self, n: &Node, parent: &Ctx, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if n.tag.is_empty() {
            self.text(&n.text, parent);
            return;
        }
        let mut c = parent.clone();
        let gap = c.size * 0.7;
        match n.tag.as_str() {
            "script" | "style" | "head" | "template" | "noscript" | "title" | "select" | "textarea" | "input" | "button" | "svg" | "iframe" => return,
            "b" | "strong" | "th" => c.run.bold = true,
            "i" | "em" | "cite" | "dfn" | "var" => c.run.italic = true,
            "u" | "ins" => c.run.underline = true,
            "s" | "del" | "strike" => c.run.strike = true,
            "sup" => c.run.script = 1,
            "sub" => c.run.script = -1,
            "mark" => c.run.back = Some((1.0, 0.93, 0.55)),
            "small" => c.run.size = Some(c.run.size.unwrap_or(c.size) * 0.85),
            "code" | "kbd" | "samp" | "tt" => {
                c.run.font = Some(MONO.into());
                c.run.size = Some(c.run.size.unwrap_or(c.size) * 0.92);
                if !c.pre {
                    c.run.back = Some(CODE);
                }
            }
            "a" => {
                if let Some(h) = n.attrs.get("href").filter(|h| h.contains(':')) {
                    c.run.link = Some(h.clone());
                    c.run.color = Some((0.05, 0.38, 0.80));
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                c.run.bold = true;
                let level = n.tag.as_bytes()[1] - b'0';
                c.run.size = Some(c.size * [2.0, 1.55, 1.27, 1.1, 1.0, 0.9][usize::from(level - 1)]);
            }
            _ => {}
        }
        if !self.style(n, &mut c) {
            return;
        }
        match n.tag.as_str() {
            "br" => self.cur.push(Run { text: "\n".into(), ..c.run }),
            "hr" => {
                self.flush(parent, 0, (0.0, gap));
                self.out.push(Block::Rule);
            }
            "img" | "image" => self.image(n, &c),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(parent, 0, (0.0, gap));
                self.kids(n, &c, depth);
                self.flush(&c, n.tag.as_bytes()[1] - b'0', (c.size * 1.1, c.size * 0.45));
            }
            "p" | "dt" | "figcaption" | "address" => {
                self.flush(parent, 0, (0.0, gap));
                self.kids(n, &c, depth);
                self.flush(&c, 0, (0.0, gap));
            }
            "div" | "section" | "article" | "main" | "header" | "footer" | "nav" | "aside" | "figure" | "body" | "html" | "root" | "form" | "fieldset" | "details"
            | "summary" | "center" => {
                self.flush(parent, 0, (0.0, 0.0));
                if n.tag == "center" {
                    c.align = Align::Center;
                }
                self.kids(n, &c, depth);
                self.flush(&c, 0, (0.0, 0.0));
            }
            "blockquote" => {
                self.flush(parent, 0, (0.0, gap));
                c.quote = true;
                c.left += 20.0;
                c.run.color = c.run.color.or(Some(GREY));
                self.kids(n, &c, depth);
                self.flush(&c, 0, (0.0, gap));
            }
            "dd" => {
                self.flush(parent, 0, (0.0, 0.0));
                c.left += 24.0;
                self.kids(n, &c, depth);
                self.flush(&c, 0, (0.0, gap * 0.5));
            }
            "pre" => {
                self.flush(parent, 0, (0.0, gap));
                c.pre = true;
                c.left += 8.0;
                c.run.font = Some(MONO.into());
                c.run.size = Some(c.size * 0.86);
                self.kids(n, &c, depth);
                if let Some(l) = self.cur.last_mut() {
                    l.text.truncate(l.text.trim_end_matches('\n').len());
                }
                self.flush(&c, 0, (2.0, gap + 2.0));
            }
            "ul" | "ol" => {
                self.flush(parent, 0, (0.0, gap * 0.4));
                c.left += 24.0;
                let mut num: i64 = n.attrs.get("start").and_then(|s| s.parse().ok()).unwrap_or(1);
                let nested = depth > 0 && parent.left > 0.0;
                for li in &n.kids {
                    if li.tag != "li" {
                        self.walk(li, &c, depth + 1);
                        continue;
                    }
                    self.marker = Some(match li.attrs.get("data-task").map(String::as_str) {
                        Some("x") => "☑".into(),
                        Some(_) => "☐".into(),
                        None if n.tag == "ol" => format!("{num}."),
                        None if nested => "◦".into(),
                        None => "•".into(),
                    });
                    num += 1;
                    self.kids(li, &c, depth + 1);
                    self.flush(&c, 0, (0.0, c.size * 0.22));
                    if self.marker.is_some() {
                        self.cur.push(Run::new(" \n"));
                        self.flush(&Ctx { pre: false, ..c.clone() }, 0, (0.0, 0.0));
                        self.marker = None;
                    }
                }
                if !nested {
                    self.out.push(Block::Space(gap * 0.7));
                }
            }
            "table" => {
                self.flush(parent, 0, (0.0, gap * 0.5));
                self.table(n, &c, depth);
            }
            _ => self.kids(n, &c, depth),
        }
    }

    fn image(&mut self, n: &Node, c: &Ctx) {
        let src = ["src", "href"].iter().find_map(|k| n.attrs.get(*k));
        let img = src.and_then(|s| match s.strip_prefix("data:") {
            Some(d) => {
                let (head, data) = d.split_once(',')?;
                head.contains("base64").then(|| crate::raster::decode_bytes(&glib::base64_decode(data)).ok())?
            }
            None => (self.images)(s),
        });
        let Some(image) = img else {
            if let Some(alt) = n.attrs.get("alt").filter(|a| !a.is_empty()) {
                self.text(&format!("[{alt}]"), c);
            }
            return;
        };
        self.flush(c, 0, (0.0, 4.0));
        let px = |k: &str| n.attrs.get(k).and_then(|v| v.trim_end_matches("px").parse::<f64>().ok()).filter(|v| *v > 0.0);
        let (iw, ih) = image.logical();
        let (w, h) = match (px("width"), px("height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ih / iw),
            (None, Some(h)) => (h * iw / ih, h),
            _ => (iw, ih),
        };
        self.out.push(Block::Image { image, w: w * 0.75, h: h * 0.75, align: c.align });
        self.out.push(Block::Space(6.0));
    }

    fn table(&mut self, n: &Node, c: &Ctx, depth: usize) {
        fn rows<'n>(n: &'n Node, out: &mut Vec<&'n Node>) {
            for k in &n.kids {
                match k.tag.as_str() {
                    "tr" => out.push(k),
                    "thead" | "tbody" | "tfoot" => rows(k, out),
                    _ => {}
                }
            }
        }
        let mut list = Vec::new();
        rows(n, &mut list);
        let mut t = Table { border: Some((0.82, 0.82, 0.85)), padding: (6.0, 4.0), ..Table::default() };
        for r in list {
            let mut row = Vec::new();
            for cell in r.kids.iter().filter(|k| k.tag == "td" || k.tag == "th") {
                let mut cc = Ctx { left: 0.0, quote: false, ..c.clone() };
                cc.run.bold |= cell.tag == "th";
                self.style(cell, &mut cc);
                let back = cc.run.back.take().or((cell.tag == "th").then_some(CODE));
                let (out, cur, marker) = (std::mem::take(&mut self.out), std::mem::take(&mut self.cur), self.marker.take());
                self.kids(cell, &cc, depth + 1);
                self.flush(&cc, 0, (0.0, 0.0));
                let blocks = std::mem::replace(&mut self.out, out);
                self.cur = cur;
                self.marker = marker;
                row.push(Cell { blocks, span: cell.attrs.get("colspan").and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 200), back, merged: false });
            }
            t.rows.push(row);
        }
        if !t.rows.is_empty() {
            self.out.push(Block::Table(t));
            self.out.push(Block::Space(c.size * 0.5));
        }
    }
}

// ---- Markdown ----

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Marcas dentro de un renglón: código, énfasis, enlaces, imágenes y tachado.
fn inline(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let find = |from: usize, pat: &str| -> Option<usize> {
        let p: Vec<char> = pat.chars().collect();
        (from..c.len().saturating_sub(p.len() - 1)).find(|&k| c[k..].starts_with(&p))
    };
    let sub = |a: usize, b: usize| c[a..b].iter().collect::<String>();
    while i < c.len() {
        match c[i] {
            '\\' if c.get(i + 1).is_some_and(|n| n.is_ascii_punctuation()) => {
                out += &escape(&c[i + 1].to_string());
                i += 2;
            }
            '`' => {
                let n = c[i..].iter().take_while(|&&x| x == '`').count();
                match find(i + n, &"`".repeat(n)) {
                    Some(e) => {
                        out += &format!("<code>{}</code>", escape(sub(i + n, e).trim()));
                        i = e + n;
                    }
                    None => {
                        out += &"`".repeat(n);
                        i += n;
                    }
                }
            }
            '!' | '[' => {
                let img = c[i] == '!' && c.get(i + 1) == Some(&'[');
                let open = i + usize::from(img);
                let mut depth = 0;
                let close = (c.get(open) == Some(&'['))
                    .then(|| {
                        (open..c.len()).find(|&k| {
                            depth += i32::from(c[k] == '[') - i32::from(c[k] == ']');
                            depth == 0
                        })
                    })
                    .flatten();
                let end = close.filter(|&k| c.get(k + 1) == Some(&'(')).and_then(|k| Some((k, find(k + 2, ")")?)));
                if let Some((k, e)) = end {
                    let url = sub(k + 2, e);
                    let url = escape(url.split(" \"").next().unwrap_or("").trim().trim_matches(['<', '>']));
                    out += &if img {
                        format!("<img src=\"{url}\" alt=\"{}\">", escape(&sub(open + 1, k)))
                    } else {
                        format!("<a href=\"{url}\">{}</a>", inline(&sub(open + 1, k)))
                    };
                    i = e + 1;
                } else {
                    out.push(c[i]);
                    i += 1;
                }
            }
            '*' | '_' | '~' => {
                let m = c[i];
                let n = c[i..].iter().take_while(|&&x| x == m).count().min(3);
                let word = |k: Option<&char>| k.is_some_and(|x| x.is_alphanumeric());
                // snake_case no es énfasis.
                let blocked = m == '_' && i > 0 && word(c.get(i - 1)) || m == '~' && n < 2 || c.get(i + n).is_none_or(|x| x.is_whitespace());
                let close = (!blocked)
                    .then(|| {
                        let mut from = i + n;
                        loop {
                            let k = find(from, &m.to_string().repeat(n))?;
                            if !c[k - 1].is_whitespace() && !(m == '_' && word(c.get(k + n))) {
                                break Some(k);
                            }
                            from = k + 1;
                        }
                    })
                    .flatten();
                match close {
                    Some(k) => {
                        let body = inline(&sub(i + n, k));
                        out += &match (m, n) {
                            ('~', _) => format!("<del>{body}</del>"),
                            (_, 1) => format!("<em>{body}</em>"),
                            (_, 2) => format!("<strong>{body}</strong>"),
                            _ => format!("<strong><em>{body}</em></strong>"),
                        };
                        i = k + n;
                    }
                    None => {
                        out += &m.to_string().repeat(n);
                        i += n;
                    }
                }
            }
            'h' if sub(i, (i + 8).min(c.len())).starts_with("http") && find(i, "://") == find(i, ":") && (i == 0 || !c[i - 1].is_alphanumeric()) => {
                let e = (i..c.len()).find(|&k| c[k].is_whitespace() || matches!(c[k], '<' | '>' | ')' | '"')).unwrap_or(c.len());
                let mut u = sub(i, e);
                while u.ends_with(['.', ',', ';', ':']) {
                    u.pop();
                }
                i += u.chars().count();
                out += &format!("<a href=\"{0}\">{0}</a>", escape(&u));
            }
            '<' if c.get(i + 1).is_some_and(|x| x.is_ascii_alphabetic() || *x == '/' || *x == '!') => {
                // HTML incrustado, tal cual.
                let e = find(i, ">").map_or(c.len(), |e| e + 1);
                let tag = sub(i, e);
                if tag.starts_with("<http") {
                    let u = escape(tag.trim_matches(['<', '>']));
                    out += &format!("<a href=\"{u}\">{u}</a>");
                } else {
                    out += &tag;
                }
                i = e;
            }
            '&' if find(i, ";").is_some_and(|e| entity(&sub(i + 1, e)).is_some()) => {
                out.push('&');
                i += 1;
            }
            x => {
                out += &escape(&x.to_string());
                i += 1;
            }
        }
    }
    out
}

/// Viñeta o número al principio de un renglón: (sangría, ordenada, inicio, contenido).
fn list_item(l: &str) -> Option<(usize, bool, String, &str)> {
    let indent = l.len() - l.trim_start().len();
    let t = l.trim_start();
    if let Some(r) = t.strip_prefix(['-', '*', '+']) {
        return r.starts_with(' ').then(|| (indent, false, String::new(), r.trim_start()));
    }
    let n = t.bytes().take_while(u8::is_ascii_digit).count();
    let r = t.get(n..)?.strip_prefix(['.', ')'])?;
    ((1..10).contains(&n) && r.starts_with(' ')).then(|| (indent, true, t[..n].into(), r.trim_start()))
}

pub fn markdown(src: &str) -> String {
    let src = src.strip_prefix("---\n").and_then(|r| r.split_once("\n---\n")).map_or(src, |(_, b)| b);
    let lines: Vec<String> = src.lines().map(|l| l.replace('\t', "    ")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    md_blocks(&refs, 0)
}

fn md_blocks(l: &[&str], depth: usize) -> String {
    let mut out = String::new();
    let mut i = 0;
    let rule = |s: &str| {
        let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        t.len() >= 3 && ["-", "*", "_"].iter().any(|c| t == c.repeat(t.len()))
    };
    let fence = |s: &str| ["```", "~~~"].iter().find(|f| s.trim_start().starts_with(**f)).copied();
    while i < l.len() {
        let t = l[i].trim();
        if t.is_empty() {
            i += 1;
        } else if let Some(f) = fence(l[i]) {
            let end = (i + 1..l.len()).find(|&k| l[k].trim_start().starts_with(f)).unwrap_or(l.len());
            out += &format!("<pre><code>{}</code></pre>", escape(&l[i + 1..end].join("\n")));
            i = end + 1;
        } else if t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') && t.bytes().take_while(|b| *b == b'#').count() <= 6 {
            let n = t.bytes().take_while(|b| *b == b'#').count();
            out += &format!("<h{n}>{}</h{n}>", inline(t[n..].trim().trim_end_matches('#').trim_end()));
            i += 1;
        } else if rule(t) {
            out += "<hr>";
            i += 1;
        } else if t.starts_with('>') {
            let end = (i..l.len()).find(|&k| l[k].trim().is_empty()).unwrap_or(l.len());
            let inner: Vec<&str> = l[i..end].iter().map(|s| s.trim_start().strip_prefix('>').map_or(*s, |r| r.strip_prefix(' ').unwrap_or(r))).collect();
            out += &if depth < 12 { format!("<blockquote>{}</blockquote>", md_blocks(&inner, depth + 1)) } else { escape(&inner.join(" ")) };
            i = end;
        } else if let Some((base, ordered, start, _)) = list_item(l[i]).filter(|_| depth < 12) {
            out += &if ordered { format!("<ol start=\"{start}\">") } else { "<ul>".into() };
            while let Some((ind, ord, _, body)) = l.get(i).and_then(|s| list_item(s)).filter(|x| x.0 <= base + 1 && x.1 == ordered) {
                let _ = (ind, ord);
                let mut inner = vec![body];
                i += 1;
                while let Some(s) = l.get(i) {
                    let deep = s.len() - s.trim_start().len() > base + 1;
                    let blank_then_deep = s.trim().is_empty() && l.get(i + 1).is_some_and(|n| !n.trim().is_empty() && n.len() - n.trim_start().len() > base + 1);
                    let lazy = !s.trim().is_empty() && list_item(s).is_none() && !inner.last().is_some_and(|p| p.trim().is_empty()) && fence(s).is_none();
                    if !(deep || blank_then_deep || lazy) {
                        break;
                    }
                    let cut = (s.len() - s.trim_start().len()).min(base + 2);
                    inner.push(&s[cut..]);
                    i += 1;
                }
                // Los renglones sueltos entre elementos no parten la lista.
                if l.get(i).is_some_and(|s| s.trim().is_empty()) && l.get(i + 1).and_then(|s| list_item(s)).is_some_and(|x| x.0 <= base + 1 && x.1 == ordered) {
                    i += 1;
                }
                let task = [("[ ] ", " "), ("[x] ", "x"), ("[X] ", "x")].iter().find(|(p, _)| inner[0].starts_with(p));
                let attr = task.map_or(String::new(), |(_, v)| format!(" data-task=\"{v}\""));
                if task.is_some() {
                    inner[0] = &inner[0][4..];
                }
                let body = if inner.len() == 1 { inline(inner[0]) } else { md_blocks(&inner, depth + 1) };
                out += &format!("<li{attr}>{body}</li>");
            }
            out += if ordered { "</ol>" } else { "</ul>" };
        } else if t.contains('|') && l.get(i + 1).is_some_and(|s| s.contains('-') && s.contains('|') && s.chars().all(|c| "|-: ".contains(c))) {
            let cells = |s: &str| -> Vec<String> { s.trim().trim_matches('|').replace("\\|", "\u{1}").split('|').map(|c| c.trim().replace('\u{1}', "|")).collect() };
            let align: Vec<&str> = cells(l[i + 1])
                .iter()
                .map(|c| match (c.starts_with(':'), c.ends_with(':')) {
                    (true, true) => "center",
                    (_, true) => "right",
                    _ => "left",
                })
                .collect();
            let row = |s: &str, tag: &str| {
                let c = cells(s);
                let tds: String = (0..align.len()).map(|k| format!("<{tag} align=\"{}\">{}</{tag}>", align[k], inline(c.get(k).map_or("", String::as_str)))).collect();
                format!("<tr>{tds}</tr>")
            };
            out += &format!("<table>{}", row(l[i], "th"));
            i += 2;
            while i < l.len() && l[i].contains('|') {
                out += &row(l[i], "td");
                i += 1;
            }
            out += "</table>";
        } else if l[i].starts_with("    ") {
            let end = (i..l.len()).find(|&k| !l[k].starts_with("    ") && !l[k].trim().is_empty()).unwrap_or(l.len());
            let code: Vec<&str> = l[i..end].iter().map(|s| s.get(4..).unwrap_or("")).collect();
            out += &format!("<pre><code>{}</code></pre>", escape(code.join("\n").trim_end()));
            i = end;
        } else {
            let mut text: Vec<String> = Vec::new();
            let mut head = 0;
            while i < l.len() {
                let s = l[i].trim();
                if s.is_empty() || !text.is_empty() && (s.starts_with('#') || s.starts_with('>') || fence(l[i]).is_some() || list_item(l[i]).is_some()) {
                    break;
                }
                if !text.is_empty() && s.chars().all(|c| c == '=') {
                    head = 1;
                } else if !text.is_empty() && s.chars().all(|c| c == '-') {
                    head = 2;
                }
                i += 1;
                if head > 0 {
                    break;
                }
                text.push(if l[i - 1].ends_with("  ") { format!("{s}<br>") } else { s.into() });
            }
            let body = inline(&text.join(" "));
            // Un bloque de HTML suelto no va dentro de un párrafo.
            out += &match head {
                0 if body.starts_with('<') && !body.starts_with("<a ") && !body.starts_with("<em") && !body.starts_with("<strong") && !body.starts_with("<code") => body,
                0 => format!("<p>{body}</p>"),
                h => format!("<h{h}>{body}</h{h}>"),
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(html: &str) -> Vec<Block> {
        to_blocks(&parse(html), 11.0, &|_| None)
    }

    fn texts(b: &[Block]) -> Vec<String> {
        b.iter().filter_map(|b| if let Block::Para(p) = b { Some(format!("{}{}", p.marker.as_deref().unwrap_or(""), p.plain())) } else { None }).collect()
    }

    #[test]
    fn tag_soup_and_entities() {
        let b = blocks("<p>Uno &amp; <b>dos<p>Tres&nbsp;&ntilde;</b><ul><li>a<li>b</ul><script>x<y</script> fin 3 < 4");
        assert_eq!(texts(&b), ["Uno & dos", "Tres\u{a0}ñ", "•a", "•b", "fin 3 < 4"]);
    }

    #[test]
    fn markdown_structure() {
        let h = markdown("# T *x*\n\ntexto `a<b` y snake_case_x\n\n- [x] uno\n  - dos\n- tres\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n> cita\n\n```\nfn a() {}\n```\n");
        let b = blocks(&h);
        assert_eq!(texts(&b), ["T x", "texto a<b y snake_case_x", "☑uno", "◦dos", "•tres", "cita", "fn a() {}"]);
        let Some(Block::Table(t)) = b.iter().find(|b| matches!(b, Block::Table(_))) else { panic!() };
        assert_eq!((t.rows.len(), t.rows[1].len()), (2, 2));
    }

    #[test]
    fn colors() {
        assert_eq!(css_color("#f00"), Some((1.0, 0.0, 0.0)));
        assert_eq!(css_color("rgb(0, 255, 0)"), Some((0.0, 1.0, 0.0)));
        assert_eq!(css_color("rgba(0,0,0,0)"), None);
    }
}

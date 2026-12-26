//! Texto llano, código, CSV y RTF.

use super::flow::{Align, Block, Cell, Para, Rgb, Run, Section, Table, MONO, SANS, SERIF};
use crate::raster::Raster;

/// Tope de renglones que se maquetan.
const MAX_LINES: usize = 60_000;

/// UTF-8, UTF-16 con marca o Latin-1.
pub fn decode(data: &[u8]) -> String {
    let wide = |b: &[u8], le: bool| {
        let u: Vec<u16> = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&u)
    };
    match data {
        [0xFF, 0xFE, r @ ..] => wide(r, true),
        [0xFE, 0xFF, r @ ..] => wide(r, false),
        [0xEF, 0xBB, 0xBF, r @ ..] => String::from_utf8_lossy(r).into_owned(),
        _ => match std::str::from_utf8(data) {
            Ok(s) => s.into(),
            // Cortado a mitad de un carácter o con alguno roto suelto.
            Err(e) if e.valid_up_to() + 4 > data.len() => String::from_utf8_lossy(data).into_owned(),
            Err(_) => data.iter().map(|&b| cp1252(b)).collect(),
        },
    }
}

pub fn cp1252(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019,
        0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&b) { char::from_u32(u32::from(HIGH[usize::from(b - 0x80)])).unwrap_or('?') } else { char::from(b) }
}

const KEYWORDS: &[&str] = &[
    "abstract", "and", "as", "async", "await", "bool", "break", "case", "catch", "char", "class", "const", "continue", "def", "default", "del", "do", "done",
    "double", "elif", "else", "elsif", "end", "enum", "esac", "except", "export", "extends", "extern", "false", "False", "fi", "final", "finally", "float", "fn",
    "for", "foreach", "from", "func", "function", "go", "goto", "if", "impl", "implements", "import", "in", "include", "int", "interface", "is", "lambda", "let",
    "local", "long", "loop", "match", "mod", "module", "mut", "namespace", "new", "nil", "None", "not", "null", "or", "package", "pass", "private", "protected",
    "pub", "public", "raise", "ref", "require", "return", "select", "self", "Self", "short", "signed", "sizeof", "static", "string", "struct", "super", "switch",
    "template", "then", "this", "throw", "throws", "trait", "true", "True", "try", "type", "typedef", "typeof", "union", "unsafe", "unsigned", "use", "using",
    "var", "virtual", "void", "volatile", "where", "while", "with", "yield", "SELECT", "FROM", "WHERE", "INSERT", "UPDATE", "DELETE", "CREATE", "TABLE", "JOIN",
];

const KW: Rgb = (0.61, 0.14, 0.58);
const STR: Rgb = (0.77, 0.10, 0.09);
const COM: Rgb = (0.36, 0.42, 0.47);
const NUM: Rgb = (0.11, 0.0, 0.81);

/// Extensiones que son prosa: se maquetan con ajuste de línea y sin colorear.
fn is_prose(ext: &str) -> bool {
    matches!(ext, "txt" | "text" | "log" | "nfo" | "srt" | "vtt" | "")
}

/// Colorea un renglón con una idea general de los lenguajes. `block` es si sigue un comentario.
fn color_line(l: &str, ext: &str, block: &mut bool) -> Vec<Run> {
    let hash = matches!(ext, "py" | "sh" | "bash" | "zsh" | "fish" | "rb" | "yml" | "yaml" | "toml" | "conf" | "cfg" | "pl" | "r" | "mk" | "cmake" | "ini" | "properties" | "nix");
    let dash = matches!(ext, "sql" | "lua" | "hs" | "ada");
    let markup = matches!(ext, "xml" | "html" | "svg" | "plist" | "xsl" | "xsd");
    let slash = !hash && !dash && !markup;
    let c: Vec<char> = l.chars().collect();
    let mut out: Vec<Run> = Vec::new();
    let mut put = |s: String, color: Option<Rgb>| match out.last_mut() {
        Some(r) if r.color == color => r.text += &s,
        _ => out.push(Run { color, ..Run::new(s) }),
    };
    let at = |i: usize, p: &str| p.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x));
    let (open, close) = if markup { ("<!--", "-->") } else { ("/*", "*/") };
    let mut i = 0;
    while i < c.len() {
        if *block || (slash || markup) && at(i, open) {
            *block = true;
            let end = (i..c.len()).find(|&k| at(k, close)).map(|k| k + close.len());
            *block = end.is_none();
            let e = end.unwrap_or(c.len());
            put(c[i..e].iter().collect(), Some(COM));
            i = e;
        } else if slash && at(i, "//") || hash && c[i] == '#' || dash && at(i, "--") {
            put(c[i..].iter().collect(), Some(COM));
            break;
        } else if c[i] == '"' || c[i] == '`' || c[i] == '\'' && !(ext == "rs" && c.get(i + 2) != Some(&'\'') && c.get(i + 1) != Some(&'\\')) && !markup {
            let q = c[i];
            let mut e = i + 1;
            while e < c.len() && c[e] != q {
                e += if c[e] == '\\' { 2 } else { 1 };
            }
            let e = (e + 1).min(c.len());
            put(c[i..e].iter().collect(), Some(STR));
            i = e;
        } else if c[i].is_alphabetic() || c[i] == '_' {
            let e = (i..c.len()).find(|&k| !(c[k].is_alphanumeric() || c[k] == '_')).unwrap_or(c.len());
            let w: String = c[i..e].iter().collect();
            let key = !markup && KEYWORDS.contains(&w.as_str()) || markup && i > 0 && matches!(c[i - 1], '<' | '/');
            put(w, key.then_some(KW));
            i = e;
        } else if c[i].is_ascii_digit() {
            let e = (i..c.len()).find(|&k| !(c[k].is_ascii_alphanumeric() || c[k] == '.' || c[k] == '_')).unwrap_or(c.len());
            put(c[i..e].iter().collect(), Some(NUM));
            i = e;
        } else {
            put(c[i].to_string(), None);
            i += 1;
        }
    }
    out
}

pub fn plain(text: &str, ext: &str) -> Vec<Section> {
    let ext = ext.to_ascii_lowercase();
    let prose = is_prose(&ext);
    let mut s = Section::letter(MONO, if prose { 10.0 } else { 9.0 });
    s.margins = (48.0, 44.0, 48.0, 44.0);
    let pretty;
    let text = if ext == "json" && text.lines().count() < 3 {
        // Un JSON en un solo renglón no hay quien lo lea.
        pretty = serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_else(|| text.into());
        &pretty[..]
    } else {
        text
    };
    let mut block = false;
    for l in text.lines().take(MAX_LINES) {
        let l: String = l.chars().filter(|c| !c.is_control() || *c == '\t').collect::<String>().replace('\t', "    ");
        let mut runs = if prose { vec![Run::new(l)] } else { color_line(&l, &ext, &mut block) };
        if runs.iter().all(|r| r.text.is_empty()) {
            runs = vec![Run::new(" ")];
        }
        s.blocks.push(Block::Para(Para { runs, spacing: 1.15, ..Para::default() }));
    }
    vec![s]
}

/// Filas de un CSV; el separador se deduce del primer renglón.
pub fn csv_rows(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().next().unwrap_or("");
    let sep = [',', ';', '\t', '|'].into_iter().max_by_key(|s| first.matches(*s).count()).unwrap_or(',');
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                it.next();
                cell.push('"');
            }
            '"' if quoted || cell.is_empty() => quoted = !quoted,
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

pub fn is_number(s: &str) -> bool {
    let t = s.trim().trim_matches(['$', '€', '%', ' ']);
    !t.is_empty() && t.chars().any(|c| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | '\u{a0}' | '\''))
}

pub fn csv(text: &str) -> Vec<Section> {
    let rows: Vec<Vec<Cell>> = csv_rows(text)
        .into_iter()
        .take(MAX_LINES)
        .enumerate()
        .map(|(i, r)| {
            r.into_iter()
                .map(|v| {
                    let align = if i > 0 && is_number(&v) { Align::Right } else { Align::Left };
                    let p = Para { runs: vec![Run { bold: i == 0, ..Run::new(v) }], align, ..Para::default() };
                    Cell { blocks: vec![Block::Para(p)], span: 1, back: (i == 0).then_some((0.94, 0.94, 0.955)), merged: false }
                })
                .collect()
        })
        .collect();
    let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
    let mut s = Section::letter(SANS, 9.0);
    s.margins = (30.0, 30.0, 30.0, 30.0);
    // Ancha si hace falta: mejor alejarse que partir palabras.
    s.width = (cols as f64 * 90.0 + 60.0).clamp(612.0, 4000.0);
    s.blocks.push(Block::Table(Table { rows, border: Some((0.85, 0.85, 0.87)), padding: (5.0, 3.0), ..Table::default() }));
    vec![s]
}

// ---- RTF ----

#[derive(Clone)]
struct RtfState {
    run: Run,
    para: Para,
    skip: bool,
    unicode_skip: usize,
    pict: bool,
}

pub fn rtf(data: &[u8]) -> Vec<Section> {
    let mut s = Section::letter(SERIF, 12.0);
    let mut st = RtfState { run: Run { size: Some(12.0), ..Run::default() }, para: Para::default(), skip: false, unicode_skip: 1, pict: false };
    let mut stack: Vec<RtfState> = Vec::new();
    let mut fonts: std::collections::HashMap<i64, String> = Default::default();
    let mut colors: Vec<Option<Rgb>> = Vec::new();
    let mut rgb = (0.0, 0.0, 0.0);
    let (mut in_fonts, mut in_colors, mut font_id) = (0usize, 0usize, 0i64);
    let mut runs: Vec<Run> = Vec::new();
    let mut hex = String::new();
    let (mut pw, mut ph) = (0.0, 0.0);
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut in_table = false;
    let mut pending_skip = 0usize;
    let mut i = 0;
    let twip = 1.0 / 20.0;

    macro_rules! put {
        ($t:expr) => {{
            let t: String = $t;
            if in_fonts > 0 && stack.len() >= in_fonts {
                let e = fonts.entry(font_id).or_default();
                *e += t.trim_end_matches(';');
            } else if !st.skip && !st.pict && in_colors == 0 {
                match runs.last_mut() {
                    Some(l) if Run { text: String::new(), ..l.clone() } == st.run => l.text += &t,
                    _ => runs.push(Run { text: t, ..st.run.clone() }),
                }
            }
        }};
    }
    macro_rules! para {
        () => {{
            let r = std::mem::take(&mut runs);
            let r = if r.is_empty() { vec![Run { text: " ".into(), ..st.run.clone() }] } else { r };
            Block::Para(Para { runs: r, ..st.para.clone() })
        }};
    }
    while i < data.len() {
        match data[i] {
            b'{' => {
                stack.push(st.clone());
                i += 1;
            }
            b'}' => {
                if st.pict && !hex.is_empty() {
                    let bytes: Vec<u8> = hex.as_bytes().chunks_exact(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
                    hex.clear();
                    if let Ok(image) = crate::raster::decode_bytes(&bytes) {
                        if !runs.is_empty() {
                            s.blocks.push(para!());
                        }
                        let (w, h) = if pw > 0.0 && ph > 0.0 { (pw, ph) } else { (image.width as f64 * 0.75, image.height as f64 * 0.75) };
                        s.blocks.push(Block::Image { image, w, h, align: st.para.align });
                    }
                }
                if in_fonts > stack.len().saturating_sub(1) {
                    in_fonts = 0;
                }
                if in_colors > stack.len().saturating_sub(1) {
                    in_colors = 0;
                }
                if let Some(p) = stack.pop() {
                    // El párrafo no se restaura: sus propiedades viven hasta `\pard`.
                    let para = st.para.clone();
                    st = p;
                    st.para = para;
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = data.get(i) else { break };
                if !c.is_ascii_alphabetic() {
                    i += 1;
                    match c {
                        b'\'' => {
                            let v = data.get(i..i + 2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                            i += 2;
                            if pending_skip > 0 {
                                pending_skip -= 1;
                            } else if let Some(v) = v {
                                put!(cp1252(v).to_string());
                            }
                        }
                        b'~' => put!("\u{a0}".into()),
                        b'_' => put!("\u{2011}".into()),
                        b'*' => st.skip = true,
                        b'\n' | b'\r' => s.blocks.push(para!()),
                        b'\\' | b'{' | b'}' => put!(char::from(c).to_string()),
                        _ => {}
                    }
                    continue;
                }
                let from = i;
                while data.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    i += 1;
                }
                let word = std::str::from_utf8(&data[from..i]).unwrap_or("");
                let nfrom = i;
                if data.get(i) == Some(&b'-') {
                    i += 1;
                }
                while data.get(i).is_some_and(u8::is_ascii_digit) {
                    i += 1;
                }
                let num: Option<i64> = std::str::from_utf8(&data[nfrom..i]).ok().and_then(|n| n.parse().ok());
                if data.get(i) == Some(&b' ') {
                    i += 1;
                }
                let n = num.unwrap_or(0) as f64;
                let on = num != Some(0);
                match word {
                    "fonttbl" => in_fonts = stack.len(),
                    "colortbl" => in_colors = stack.len(),
                    "stylesheet" | "info" | "generator" | "listtable" | "listoverridetable" | "themedata" | "datastore" | "latentstyles" | "header" | "footer"
                    | "footnote" | "fldinst" | "xmlnstbl" | "rsidtbl" | "nonshppict" | "filetbl" | "revtbl" | "headerl" | "headerr" | "footerl" | "footerr" => st.skip = true,
                    "shppict" => st.skip = false,
                    "pict" => {
                        st.pict = !st.skip;
                        hex.clear();
                        (pw, ph) = (0.0, 0.0);
                    }
                    "picwgoal" => pw = n * twip,
                    "pichgoal" => ph = n * twip,
                    "f" if in_fonts > 0 => font_id = num.unwrap_or(0),
                    "f" => st.run.font = fonts.get(&num.unwrap_or(0)).filter(|f| !f.is_empty()).map(|f| super::font_stack(f)),
                    "fs" => st.run.size = Some((n / 2.0).clamp(4.0, 200.0)),
                    "red" => rgb.0 = n / 255.0,
                    "green" => rgb.1 = n / 255.0,
                    "blue" => rgb.2 = n / 255.0,
                    "cf" => st.run.color = colors.get(num.unwrap_or(0) as usize).copied().flatten(),
                    "highlight" | "cb" | "chcbpat" => st.run.back = colors.get(num.unwrap_or(0) as usize).copied().flatten(),
                    "b" => st.run.bold = on,
                    "i" => st.run.italic = on,
                    "ul" => st.run.underline = on,
                    "ulnone" => st.run.underline = false,
                    "strike" => st.run.strike = on,
                    "super" => st.run.script = 1,
                    "sub" => st.run.script = -1,
                    "nosupersub" => st.run.script = 0,
                    "plain" => st.run = Run { size: Some(12.0), ..Run::default() },
                    "pard" => {
                        st.para = Para::default();
                        in_table = false;
                    }
                    "intbl" => in_table = true,
                    "qc" => st.para.align = Align::Center,
                    "qr" => st.para.align = Align::Right,
                    "qj" => st.para.align = Align::Justify,
                    "ql" => st.para.align = Align::Left,
                    "li" => st.para.left = n * twip,
                    "ri" => st.para.right = n * twip,
                    "fi" => st.para.first = n * twip,
                    "sb" => st.para.before = n * twip,
                    "sa" => st.para.after = n * twip,
                    "par" if !st.skip => {
                        if !in_table && !rows.is_empty() {
                            s.blocks.push(Block::Table(Table { rows: std::mem::take(&mut rows), border: Some((0.6, 0.6, 0.6)), padding: (5.0, 3.0), ..Table::default() }));
                        }
                        if in_table { put!("\n".into()) } else { s.blocks.push(para!()) }
                    }
                    "cell" => row.push(Cell { blocks: vec![para!()], span: 1, ..Cell::default() }),
                    "row" => rows.push(std::mem::take(&mut row)),
                    "line" => put!("\n".into()),
                    "page" => {
                        s.blocks.push(para!());
                        s.blocks.push(Block::Break);
                    }
                    "tab" => put!("\u{2003}".into()),
                    "emdash" => put!("—".into()),
                    "endash" => put!("–".into()),
                    "lquote" => put!("‘".into()),
                    "rquote" => put!("’".into()),
                    "ldblquote" => put!("“".into()),
                    "rdblquote" => put!("”".into()),
                    "bullet" => put!("•".into()),
                    "uc" => st.unicode_skip = num.unwrap_or(1).max(0) as usize,
                    "u" => {
                        let v = num.unwrap_or(63);
                        let v = if v < 0 { v + 65536 } else { v } as u32;
                        put!(char::from_u32(v).unwrap_or('?').to_string());
                        pending_skip = st.unicode_skip;
                    }
                    "bin" => i += num.unwrap_or(0).max(0) as usize,
                    "paperw" => s.width = (n * twip).clamp(100.0, 4000.0),
                    "paperh" => s.height = (n * twip).clamp(100.0, 4000.0),
                    "margl" => s.margins.0 = (n * twip).clamp(0.0, 300.0),
                    "margr" => s.margins.2 = (n * twip).clamp(0.0, 300.0),
                    "margt" => s.margins.1 = (n * twip).clamp(0.0, 300.0),
                    "margb" => s.margins.3 = (n * twip).clamp(0.0, 300.0),
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            c => {
                i += 1;
                if in_colors > 0 {
                    if c == b';' {
                        colors.push(if colors.is_empty() && rgb == (0.0, 0.0, 0.0) { None } else { Some(rgb) });
                        rgb = (0.0, 0.0, 0.0);
                    }
                } else if st.pict {
                    if c.is_ascii_hexdigit() {
                        hex.push(char::from(c));
                    }
                } else if pending_skip > 0 {
                    pending_skip -= 1;
                } else {
                    put!(cp1252(c).to_string());
                }
            }
        }
    }
    if !rows.is_empty() {
        s.blocks.push(Block::Table(Table { rows, border: Some((0.6, 0.6, 0.6)), padding: (5.0, 3.0), ..Table::default() }));
    }
    if !runs.is_empty() {
        s.blocks.push(para!());
    }
    vec![s]
}

pub fn no_images(_: &str) -> Option<Raster> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_and_separators() {
        assert_eq!(csv_rows("a;b\n\"x;\"\"y\";2\n"), [["a", "b"], ["x;\"y", "2"]]);
        assert!(is_number("1.234,50 €") && !is_number("a1"));
    }

    #[test]
    fn legacy_text_is_not_garbled() {
        assert_eq!(decode(b"ma\xf1ana \x93x\x94"), "mañana “x”");
        assert_eq!(decode("mañana".as_bytes()), "mañana");
        assert_eq!(decode(&[0xFF, 0xFE, b'a', 0, 0xF1, 0]), "añ");
    }

    #[test]
    fn rtf_styles_unicode_and_tables() {
        let s = rtf(br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\colortbl;\red255\green0\blue0;}\f0\fs28 Hola {\b\cf1 mundo} \u241?\'e1\par\trowd\intbl uno\cell dos\cell\row\pard fin\par}");
        let Block::Para(p) = &s[0].blocks[0] else { panic!() };
        assert_eq!(p.plain(), "Hola mundo ñá");
        let b = p.runs.iter().find(|r| r.bold).unwrap();
        assert_eq!((b.text.as_str(), b.color, b.size), ("mundo", Some((1.0, 0.0, 0.0)), Some(14.0)));
        let Block::Table(t) = &s[0].blocks[1] else { panic!("{:?}", s[0].blocks) };
        assert_eq!(t.rows[0].len(), 2);
    }

    #[test]
    fn code_is_colored_across_lines() {
        let mut b = false;
        let r = color_line("let a = \"x\"; /* uno", "rs", &mut b);
        assert!(b && r[0].color == Some(KW) && r.iter().any(|r| r.text == "\"x\"" && r.color == Some(STR)));
        let r = color_line("dos */ fn", "rs", &mut b);
        assert!(!b && r[0].color == Some(COM) && r.last().unwrap().color == Some(KW));
    }
}

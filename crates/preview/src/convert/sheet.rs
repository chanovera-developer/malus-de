//! Hojas de cálculo: rejilla común y lector de Excel (`.xlsx`).

use super::docx::relations;
use super::flow::{Align, Block, Cell, Para, Rgb, Run, Section, Table, SANS};
use crate::xml::{parse, NodeExt};
use crate::zipread::Zip;
use crate::{Error, Result};

const MAX_ROWS: usize = 20_000;

#[derive(Debug, Clone, Default)]
pub struct SheetCell {
    pub run: Run,
    pub align: Align,
    pub back: Option<Rgb>,
    pub span: usize,
    pub covered: bool,
}

impl SheetCell {
    pub fn is_empty(&self) -> bool {
        self.run.text.is_empty() && self.back.is_none()
    }
}

/// Letras de una columna desde 0: A, B… Z, AA…
pub fn column(mut i: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, char::from(b'A' + (i % 26) as u8));
        if i < 26 {
            return s;
        }
        i = i / 26 - 1;
    }
}

/// Una hoja como página ancha, con letras y números en los bordes, como en Vista Rápida.
pub fn section(name: &str, mut rows: Vec<Vec<SheetCell>>, widths: &[f64], heights: &[f64]) -> Option<Section> {
    while rows.last().is_some_and(|r| r.iter().all(SheetCell::is_empty)) {
        rows.pop();
    }
    rows.truncate(MAX_ROWS);
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    if n == 0 {
        return None;
    }
    let grey = (0.955, 0.955, 0.965);
    let head = |t: String, align: Align| Cell {
        blocks: vec![Block::Para(Para { runs: vec![Run { size: Some(8.0), color: Some((0.45, 0.45, 0.48)), ..Run::new(t) }], align, ..Para::default() })],
        span: 1,
        back: Some(grey),
        merged: false,
    };
    let mut cols = vec![(rows.len().to_string().len() as f64 * 6.0 + 12.0).max(26.0)];
    cols.extend((0..n).map(|i| widths.get(i).copied().unwrap_or(64.0).clamp(8.0, 900.0)));
    let mut table = Table { border: Some((0.86, 0.86, 0.88)), padding: (4.0, 2.0), heights: vec![15.0], ..Table::default() };
    let mut first = vec![head(" ".into(), Align::Center)];
    first.extend((0..n).map(|i| head(column(i), Align::Center)));
    table.rows.push(first);
    for (i, r) in rows.into_iter().enumerate() {
        let mut row = vec![head((i + 1).to_string(), Align::Center)];
        let len = r.len();
        let mut skip = 0usize;
        for c in r {
            if skip > 0 || c.covered {
                skip = skip.saturating_sub(1);
                continue;
            }
            let span = c.span.clamp(1, n);
            skip = span - 1;
            let blocks = if c.run.text.is_empty() { Vec::new() } else { vec![Block::Para(Para { runs: vec![c.run], align: c.align, ..Para::default() })] };
            row.push(Cell { blocks, span, back: c.back, merged: false });
        }
        row.extend((len..n).map(|_| Cell { span: 1, ..Cell::default() }));
        table.rows.push(row);
        table.heights.push(heights.get(i).copied().filter(|h| *h > 1.0).unwrap_or(15.0).min(600.0));
    }
    let width = cols.iter().sum::<f64>() + 40.0;
    table.cols = cols;
    let title = Para { runs: vec![Run { bold: true, size: Some(13.0), ..Run::new(name) }], after: 8.0, heading: 1, ..Para::default() };
    Some(Section {
        width: width.max(400.0),
        // Proporción de folio, para que un libro ancho no salga a tiras.
        height: (width * 1.3).clamp(560.0, 4000.0),
        margins: (20.0, 24.0, 20.0, 20.0),
        blocks: vec![Block::Para(title), Block::Table(table)],
        ..Section::letter(SANS, 10.0)
    })
}

#[derive(Clone, Default)]
struct Xf {
    run: Run,
    back: Option<Rgb>,
    align: Option<Align>,
    format: String,
}

/// «B12» → (fila, columna) desde 0.
fn reference(r: &str) -> Option<(usize, usize)> {
    let cut = r.find(|c: char| c.is_ascii_digit())?;
    let col = r[..cut].bytes().fold(0usize, |a, b| a * 26 + usize::from(b.to_ascii_uppercase().saturating_sub(b'@')));
    Some((r[cut..].parse::<usize>().ok()?.checked_sub(1)?, col.checked_sub(1)?))
}

fn builtin_format(id: u32) -> &'static str {
    match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "dd/mm/yyyy",
        15 | 16 => "d-mmm-yy",
        17 => "mmm-yy",
        18..=21 | 45..=47 => "h:mm:ss",
        22 => "dd/mm/yyyy h:mm",
        37..=40 => "#,##0.00",
        44 => "$#,##0.00",
        _ => "",
    }
}

/// Un número con su formato de celda. Cubre lo habitual: decimales, miles, moneda, % y fechas.
pub fn format_number(v: f64, format: &str) -> String {
    let f = format.split(';').next().unwrap_or("");
    let mut plain = String::new();
    let mut literal = String::new();
    let mut quoted = false;
    let mut bracket = false;
    let mut chars = f.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => literal.push(c),
            '[' => bracket = true,
            ']' => bracket = false,
            '$' if bracket => literal.extend(chars.by_ref().take_while(|c| *c != '-' && *c != ']').inspect(|c| if *c == ']' { bracket = false })),
            _ if bracket => {}
            '\\' | '_' | '*' => {
                chars.next();
            }
            _ => plain.push(c),
        }
    }
    let low = plain.to_ascii_lowercase();
    let general = low.is_empty() || low.contains("general") || low == "@";
    if !general && !low.contains('0') && !low.contains('#') && low.chars().any(|c| matches!(c, 'd' | 'y' | 'h' | 's' | 'm')) {
        return date(v, &low);
    }
    if general {
        if v == v.trunc() && v.abs() < 1e15 {
            return format!("{v:.0}");
        }
        let s = format!("{v:.10}");
        return s.trim_end_matches('0').trim_end_matches('.').into();
    }
    if low.contains("e+") {
        return format!("{v:.2E}");
    }
    let percent = low.contains('%');
    let v = if percent { v * 100.0 } else { v };
    let decimals = plain.split_once('.').map_or(0, |(_, d)| d.chars().take_while(|c| matches!(c, '0' | '#' | '?')).count()).min(12);
    let mut s = format!("{:.*}", decimals, v.abs());
    if plain.contains(',') {
        let (int, dec) = s.split_once('.').map_or((s.clone(), String::new()), |(a, b)| (a.into(), format!(".{b}")));
        let grouped: Vec<String> = int.as_bytes().rchunks(3).rev().map(|c| String::from_utf8_lossy(c).into_owned()).collect();
        s = grouped.join(",") + &dec;
    }
    let money = plain.chars().find(|c| matches!(c, '$' | '€' | '£' | '¥')).map(String::from).unwrap_or_default();
    let sign = if v < 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) { "-" } else { "" };
    let after = !literal.is_empty() && f.trim_start().starts_with(['0', '#']);
    let (pre, post) = if after { (String::new(), literal) } else { (literal, String::new()) };
    format!("{sign}{pre}{money}{s}{}{post}", if percent { "%" } else { "" })
}

fn date(v: f64, f: &str) -> String {
    // Día 0 de Excel: 30-12-1899.
    let secs = (v * 86400.0).round() as i64 - 2_209_161_600;
    let Ok(d) = glib::DateTime::from_unix_utc(secs) else { return v.to_string() };
    let day = f.contains('d') || f.contains('y');
    let time = f.contains('h') || f.contains('s');
    let pat = match (day, time) {
        (true, true) => "%d/%m/%Y %H:%M",
        (true, false) if !f.contains('d') => "%m/%Y",
        (true, false) if f.contains("mmm") => "%d-%b-%Y",
        (true, false) => "%d/%m/%Y",
        _ if f.contains('s') => "%H:%M:%S",
        _ => "%H:%M",
    };
    d.format(pat).map(|s| s.to_string()).unwrap_or_default()
}

pub fn xlsx(data: &[u8]) -> Result<Vec<Section>> {
    let zip = Zip::open(data)?;
    let bad = || Error::new("El libro está dañado");
    let book_name = "xl/workbook.xml";
    let book = zip.text(book_name).ok_or_else(bad)?;
    let book = parse(&book).ok_or_else(bad)?;
    let rels = relations(&zip, book_name);
    let theme: Vec<Rgb> = rels.values().find(|r| r.0.contains("theme")).and_then(|r| zip.text(&r.0)).map(|t| theme_colors(&t)).unwrap_or_default();
    let strings: Vec<String> = zip
        .text("xl/sharedStrings.xml")
        .and_then(|t| {
            let d = parse(&t)?;
            // Sin la lectura fonética (`rPh`), que repetiría el texto.
            Some(d.root_element().kids("si").iter().map(|s| s.all("t").iter().filter(|t| !t.ancestors().any(|a| a.is("rPh"))).map(|t| t.all_text()).collect()).collect())
        })
        .unwrap_or_default();
    let styles = zip.text("xl/styles.xml").map(|t| load_styles(&t, &theme)).unwrap_or_default();
    let date1904 = book.root_element().child("workbookPr").and_then(|p| p.attr("date1904")).is_some_and(|v| v == "1" || v == "true");
    let mut out = Vec::new();
    for s in book.root_element().path("sheets").map(|s| s.kids("sheet")).unwrap_or_default() {
        if matches!(s.attr("state"), Some("hidden" | "veryHidden")) {
            continue;
        }
        let id = s.attributes().filter(|a| a.name() == "id").last().map(|a| a.value()).unwrap_or("");
        let Some(text) = rels.get(id).and_then(|r| zip.text(&r.0)) else { continue };
        let Some(d) = parse(&text) else { continue };
        let root = d.root_element();
        let dw = root.child("sheetFormatPr").and_then(|f| f.num("defaultColWidth")).unwrap_or(9.0);
        let mut widths = vec![dw * 5.6 + 5.0; 64];
        for c in root.child("cols").map(|c| c.kids("col")).unwrap_or_default() {
            let (a, b) = (c.num("min").unwrap_or(1.0) as usize, (c.num("max").unwrap_or(1.0) as usize).min(1024));
            if widths.len() < b {
                widths.resize(b, dw * 5.6 + 5.0);
            }
            let w = if c.attr("hidden") == Some("1") { 0.0 } else { c.num("width").unwrap_or(dw) * 5.6 + 5.0 };
            widths[a.clamp(1, b) - 1..b].fill(w);
        }
        let mut rows: Vec<Vec<SheetCell>> = Vec::new();
        let mut heights = Vec::new();
        for r in root.child("sheetData").map(|s| s.kids("row")).unwrap_or_default() {
            let at = r.num("r").map_or(rows.len(), |v| (v as usize).saturating_sub(1));
            if at >= MAX_ROWS {
                break;
            }
            if rows.len() <= at {
                rows.resize(at + 1, Vec::new());
                heights.resize(at + 1, 15.0);
            }
            heights[at] = r.num("ht").unwrap_or(15.0);
            for c in r.kids("c") {
                let col = c.attr("r").and_then(reference).map_or(rows[at].len(), |p| p.1);
                if col >= 1024 {
                    continue;
                }
                let xf = styles.get(c.num("s").unwrap_or(0.0) as usize).cloned().unwrap_or_default();
                let raw = c.child("v").map(|v| v.all_text()).unwrap_or_default();
                let (text, num) = match c.attr("t") {
                    Some("s") => (raw.parse::<usize>().ok().and_then(|i| strings.get(i)).cloned().unwrap_or_default(), false),
                    Some("inlineStr") => (c.all("t").iter().map(|t| t.all_text()).collect(), false),
                    Some("b") => (if raw == "1" { "VERDADERO".into() } else { "FALSO".into() }, false),
                    Some("str" | "e" | "d") => (raw, false),
                    _ => match raw.parse::<f64>() {
                        Ok(v) => {
                            let t = format_number(v, &xf.format);
                            let is_date = date1904 && t.contains(['/', ':']);
                            (if is_date { format_number(v + 1462.0, &xf.format) } else { t }, true)
                        }
                        Err(_) => (raw, false),
                    },
                };
                if rows[at].len() <= col {
                    rows[at].resize(col + 1, SheetCell::default());
                }
                rows[at][col] = SheetCell { run: Run { text, ..xf.run }, align: xf.align.unwrap_or(if num { Align::Right } else { Align::Left }), back: xf.back, span: 1, covered: false };
            }
        }
        for m in root.child("mergeCells").map(|m| m.kids("mergeCell")).unwrap_or_default() {
            let Some((a, b)) = m.attr("ref").and_then(|r| r.split_once(':')) else { continue };
            let (Some(a), Some(b)) = (reference(a), reference(b)) else { continue };
            if let Some(c) = rows.get_mut(a.0).and_then(|r| r.get_mut(a.1)) {
                c.span = (b.1 + 1).saturating_sub(a.1);
            }
        }
        // Un texto que desborda sobre vecinas vacías las ocupa, como en Excel.
        for r in &mut rows {
            for i in 0..r.len() {
                if r[i].span <= 1 && r[i].align == Align::Left && !r[i].run.text.is_empty() {
                    let need = r[i].run.text.chars().count() as f64 * r[i].run.size.unwrap_or(10.0) * 0.52 + 8.0;
                    let (mut w, mut k) = (widths.get(i).copied().unwrap_or(55.0), i + 1);
                    while w < need && k < r.len() && r[k].is_empty() {
                        w += widths.get(k).copied().unwrap_or(55.0);
                        k += 1;
                    }
                    r[i].span = k - i;
                }
            }
        }
        out.extend(section(s.attr("name").unwrap_or(""), rows, &widths, &heights));
    }
    if out.is_empty() { Err(Error::new("El libro está vacío")) } else { Ok(out) }
}

/// Colores del tema en el orden con el que los cita Excel: claro 1, oscuro 1, claro 2…
fn theme_colors(t: &str) -> Vec<Rgb> {
    let Some(d) = parse(t) else { return Vec::new() };
    let Some(s) = d.root_element().all("clrScheme").first().copied() else { return Vec::new() };
    let mut v: Vec<Rgb> = s
        .children()
        .filter(roxmltree::Node::is_element)
        .map(|c| c.children().find(roxmltree::Node::is_element).and_then(|v| super::docx::hex(v.attr("lastClr").or(v.attr("val"))?)).unwrap_or_default())
        .collect();
    if v.len() >= 4 {
        v.swap(0, 1);
        v.swap(2, 3);
    }
    v
}

fn load_styles(t: &str, theme: &[Rgb]) -> Vec<Xf> {
    let Some(d) = parse(t) else { return Vec::new() };
    let root = d.root_element();
    let color = |n: Option<roxmltree::Node<'_, '_>>| -> Option<Rgb> {
        let n = n?;
        if let Some(c) = n.attr("rgb") {
            return super::docx::hex(c.get(c.len().checked_sub(6)?..)?);
        }
        let c = *theme.get(n.num("theme")? as usize)?;
        let t = n.num("tint").unwrap_or(0.0);
        let f = |v: f64| if t < 0.0 { v * (1.0 + t) } else { v + (1.0 - v) * t };
        Some((f(c.0), f(c.1), f(c.2)))
    };
    let fonts: Vec<Run> = root
        .child("fonts")
        .map(|f| f.kids("font"))
        .unwrap_or_default()
        .iter()
        .map(|f| Run {
            size: f.child("sz").and_then(|s| s.num("val")).map(|s| s * 0.92),
            bold: f.child("b").is_some(),
            italic: f.child("i").is_some(),
            underline: f.child("u").is_some(),
            strike: f.child("strike").is_some(),
            color: color(f.child("color")),
            font: f.child("name").and_then(|n| n.attr("val")).map(super::font_stack),
            ..Run::default()
        })
        .collect();
    let fills: Vec<Option<Rgb>> = root
        .child("fills")
        .map(|f| f.kids("fill"))
        .unwrap_or_default()
        .iter()
        .map(|f| f.child("patternFill").filter(|p| p.attr("patternType") == Some("solid")).and_then(|p| color(p.child("fgColor"))))
        .collect();
    let formats: std::collections::HashMap<u32, String> = root
        .child("numFmts")
        .map(|f| f.kids("numFmt"))
        .unwrap_or_default()
        .iter()
        .filter_map(|f| Some((f.num("numFmtId")? as u32, f.attr("formatCode")?.to_string())))
        .collect();
    root.child("cellXfs")
        .map(|x| x.kids("xf"))
        .unwrap_or_default()
        .iter()
        .map(|x| {
            let id = x.num("numFmtId").unwrap_or(0.0) as u32;
            Xf {
                run: fonts.get(x.num("fontId").unwrap_or(0.0) as usize).cloned().unwrap_or_default(),
                back: fills.get(x.num("fillId").unwrap_or(0.0) as usize).copied().flatten(),
                align: x.child("alignment").and_then(|a| match a.attr("horizontal")? {
                    "center" | "centerContinuous" => Some(Align::Center),
                    "right" => Some(Align::Right),
                    "left" => Some(Align::Left),
                    _ => None,
                }),
                format: formats.get(&id).cloned().unwrap_or_else(|| builtin_format(id).into()),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_dates() {
        assert_eq!(format_number(1234.5, "#,##0.00"), "1,234.50");
        assert_eq!(format_number(0.256, "0.0%"), "25.6%");
        assert_eq!(format_number(-3.0, "\"$\"#,##0"), "-$3");
        assert_eq!(format_number(45292.0, "dd/mm/yyyy"), "01/01/2024");
        assert_eq!(format_number(0.5, "h:mm"), "12:00");
        assert_eq!(format_number(3.25, ""), "3.25");
        assert_eq!(format_number(12.0, "[$€-x]#,##0.0"), "€12.0");
    }

    #[test]
    fn references() {
        assert_eq!((reference("AB10"), column(27)), (Some((9, 27)), "AB".to_string()));
    }
}

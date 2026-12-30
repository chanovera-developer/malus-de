//! El contenido de una nota: una lista de bloques.
//!
//! Los campos con su valor de siempre no se escriben, y los bloques que esta versión no conoce se
//! conservan tal cual, para no perder nada de una nota hecha con otra más nueva.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    Title,
    Heading,
    Subheading,
    #[default]
    Body,
    Mono,
    Bullet,
    Dash,
    Number,
    Check,
}

impl Style {
    pub const ALL: [Self; 9] = [
        Self::Title,
        Self::Heading,
        Self::Subheading,
        Self::Body,
        Self::Mono,
        Self::Bullet,
        Self::Dash,
        Self::Number,
        Self::Check,
    ];

    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Dash | Self::Number | Self::Check)
    }

    /// Encabezados que abren una sección que se puede contraer. Cuanto menor, más arriba.
    pub fn level(self) -> Option<u8> {
        match self {
            Self::Title => Some(0),
            Self::Heading => Some(1),
            Self::Subheading => Some(2),
            _ => None,
        }
    }

    /// El estilo del párrafo que sale al pulsar Intro al final de uno con este.
    pub fn next(self) -> Self {
        if self.level().is_some() {
            Self::Body
        } else {
            self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Fill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Baseline {
    #[default]
    Normal,
    Super,
    Sub,
}

/// Colores del resaltador.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Highlight {
    Purple,
    Pink,
    Orange,
    Mint,
    Blue,
}

impl Highlight {
    pub const ALL: [Self; 5] = [Self::Purple, Self::Pink, Self::Orange, Self::Mint, Self::Blue];
}

/// Formato de un trozo de texto.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    #[serde(skip_serializing_if = "is_default")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub strike: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub highlight: Option<Highlight>,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "is_default")]
    pub baseline: Baseline,
    /// Pasos de «Más grande» y «Más chico» sobre el tamaño del estilo.
    #[serde(skip_serializing_if = "is_default")]
    pub size: i8,
    #[serde(skip_serializing_if = "is_default")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    #[serde(flatten)]
    pub marks: Marks,
}

impl Run {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), marks: Marks::default() }
    }
}

/// Junta los trozos seguidos con el mismo formato y quita los vacíos.
pub fn tidy(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs.into_iter().filter(|r| !r.text.is_empty()) {
        match out.last_mut() {
            Some(last) if last.marks == run.marks => last.text.push_str(&run.text),
            _ => out.push(run),
        }
    }
    out
}

pub fn runs_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Paragraph {
    pub style: Style,
    #[serde(skip_serializing_if = "is_default")]
    pub indent: u8,
    #[serde(skip_serializing_if = "is_default")]
    pub align: Align,
    #[serde(skip_serializing_if = "is_default")]
    pub quote: bool,
    /// Solo en listas de control.
    #[serde(skip_serializing_if = "is_default")]
    pub checked: bool,
    /// Solo en encabezados: lo que cuelga de él no se ve.
    #[serde(skip_serializing_if = "is_default")]
    pub collapsed: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<Run>,
}

impl Paragraph {
    pub fn new(style: Style, text: &str) -> Self {
        let runs = if text.is_empty() { Vec::new() } else { vec![Run::plain(text)] };
        Self { style, runs, ..Self::default() }
    }

    pub fn text(&self) -> String {
        runs_text(&self.runs)
    }
}

/// Celda de una tabla: texto con formato, que puede tener saltos de línea.
pub type Cell = Vec<Run>;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Table {
    /// Todas las filas tienen las mismas celdas ([`Table::square`]).
    pub rows: Vec<Vec<Cell>>,
}

impl Table {
    pub fn new(rows: usize, columns: usize) -> Self {
        Self { rows: vec![vec![Cell::new(); columns]; rows] }
    }

    pub fn columns(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// Completa las filas cortas y garantiza al menos una celda.
    pub fn square(&mut self) {
        let columns = self.columns().max(1);
        if self.rows.is_empty() {
            self.rows.push(Vec::new());
        }
        self.rows.iter_mut().for_each(|row| row.resize(columns, Cell::new()));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum View {
    #[default]
    Large,
    Small,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Attachment {
    /// Archivo dentro de `files/` de la nota.
    pub file: String,
    /// Nombre que se enseña.
    pub name: String,
    pub mime: String,
    #[serde(skip_serializing_if = "is_default")]
    pub view: View,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Document,
}

impl Attachment {
    pub fn kind(&self) -> Kind {
        match self.mime.split('/').next() {
            Some("image") => Kind::Image,
            Some("video") => Kind::Video,
            Some("audio") => Kind::Audio,
            _ => Kind::Document,
        }
    }
}

/// Dibujo. Los trazos están en su propio archivo, `files/<id>.ink`: pueden ocupar mucho más que el
/// texto y no hay que volver a escribirlos con cada letra.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Drawing {
    pub id: String,
    /// Alto en píxeles. El ancho es el de la nota.
    pub height: u32,
}

impl Drawing {
    pub fn file(&self) -> String {
        format!("{}.ink", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    Attachment(Attachment),
    Drawing(Drawing),
    Divider,
    /// De una versión más nueva: se guarda como vino.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

impl Block {
    pub fn paragraph(style: Style, text: &str) -> Self {
        Self::Paragraph(Paragraph::new(style, text))
    }

    pub fn as_paragraph(&self) -> Option<&Paragraph> {
        match self {
            Self::Paragraph(p) => Some(p),
            _ => None,
        }
    }
}

/// Lo que se enseña de una nota debajo de su título.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Summary {
    Text(String),
    Handwritten,
    Tables(usize),
    Images(usize),
    Files(usize),
    Empty,
}

/// Letras de más no caben en la lista y harían lenta la medida del texto.
const SUMMARY_CHARS: usize = 160;

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(SUMMARY_CHARS).collect()
}

/// Las líneas con texto, sin espacios de sobra.
fn lines(blocks: &[Block]) -> impl Iterator<Item = String> + '_ {
    blocks.iter().flat_map(|block| {
        let cells: Vec<String> = match block {
            Block::Paragraph(p) => vec![one_line(&p.text())],
            Block::Table(t) => t.rows.iter().flatten().map(|c| one_line(&runs_text(c))).collect(),
            _ => Vec::new(),
        };
        cells.into_iter().filter(|line| !line.is_empty())
    })
}

/// La primera línea con texto. `None` si no hay ninguna.
pub fn title(blocks: &[Block]) -> Option<String> {
    lines(blocks).next()
}

pub fn summary(blocks: &[Block]) -> Summary {
    if let Some(text) = lines(blocks).nth(1) {
        return Summary::Text(text);
    }
    let count = |f: fn(&Block) -> bool| blocks.iter().filter(|b| f(b)).count();
    let tables = count(|b| matches!(b, Block::Table(_)));
    let images = count(|b| matches!(b, Block::Attachment(a) if a.kind() == Kind::Image));
    let files = count(|b| matches!(b, Block::Attachment(_)));
    if count(|b| matches!(b, Block::Drawing(_))) > 0 {
        Summary::Handwritten
    } else if images > 0 {
        Summary::Images(images)
    } else if files > 0 {
        Summary::Files(files)
    } else if tables > 0 {
        Summary::Tables(tables)
    } else {
        Summary::Empty
    }
}

/// Todo el texto, para buscar. Los adjuntos cuentan por su nombre.
pub fn plain_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        match block {
            Block::Paragraph(p) => p.runs.iter().for_each(|r| out.push_str(&r.text)),
            Block::Table(t) => {
                for row in &t.rows {
                    let cells: Vec<String> = row.iter().map(|c| runs_text(c)).collect();
                    out.push_str(&cells.join("\t"));
                    out.push('\n');
                }
                continue;
            }
            Block::Attachment(a) => out.push_str(&a.name),
            Block::Drawing(_) | Block::Divider | Block::Unknown(_) => {}
        }
        out.push('\n');
    }
    out.pop();
    out
}

/// Si no hay nada que guardar: ni texto ni otra cosa.
pub fn is_empty(blocks: &[Block]) -> bool {
    blocks.iter().all(|b| b.as_paragraph().is_some_and(|p| p.text().trim().is_empty()))
}

/// Dónde están las etiquetas (`#así`) de un texto, en bytes. Una etiqueta empieza tras un espacio o al
/// principio, y tiene alguna letra: `#1` es un número, no una etiqueta.
pub fn tag_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut before = ' ';
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c == '#' && !before.is_alphanumeric() && before != '#' && before != '/' && before != '&' {
            let mut end = start + 1;
            let mut letters = false;
            let mut last = c;
            while let Some(&(at, next)) = chars.peek() {
                if !(next.is_alphanumeric() || next == '_' || next == '-') {
                    break;
                }
                letters |= next.is_alphabetic();
                end = at + next.len_utf8();
                last = next;
                chars.next();
            }
            if letters {
                out.push(start..end);
            }
            before = last;
        } else {
            before = c;
        }
    }
    out
}

/// Las etiquetas de la nota, sin `#`. No distinguen mayúsculas: queda la primera forma escrita.
pub fn tags(blocks: &[Block]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut read = |runs: &[Run]| {
        let text = runs_text(runs);
        for range in tag_ranges(&text) {
            let tag = &text[range.start + 1..range.end];
            if seen.insert(tag.to_lowercase()) {
                out.push(tag.to_string());
            }
        }
    };
    for block in blocks {
        match block {
            Block::Paragraph(p) if p.style != Style::Mono => read(&p.runs),
            Block::Table(t) => t.rows.iter().flatten().for_each(|c| read(c)),
            _ => {}
        }
    }
    out
}

/// El número de cada elemento de lista numerada (0 en los demás). La cuenta sigue aunque haya elementos
/// más adentro y vuelve a empezar con cualquier otra cosa a su altura o más afuera.
pub fn numbers(paragraphs: impl IntoIterator<Item = Option<(Style, u8)>>) -> Vec<u32> {
    let mut counts: Vec<u32> = Vec::new();
    paragraphs
        .into_iter()
        .map(|p| {
            let Some((style, indent)) = p.filter(|(style, _)| style.is_list()) else {
                counts.clear();
                return 0;
            };
            let level = usize::from(indent);
            counts.resize(level + 1, 0);
            if style != Style::Number {
                counts[level] = 0;
                return 0;
            }
            counts[level] += 1;
            counts[level]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(style: Style, text: &str) -> Block {
        Block::paragraph(style, text)
    }

    #[test]
    fn the_first_line_with_text_is_the_title() {
        let blocks = [p(Style::Title, "  "), p(Style::Body, " Lista   de compra "), p(Style::Check, "pan")];
        assert_eq!(title(&blocks).as_deref(), Some("Lista de compra"));
        assert_eq!(summary(&blocks), Summary::Text("pan".into()));
        assert_eq!(title(&[p(Style::Title, "")]), None);
    }

    #[test]
    fn without_more_text_the_summary_says_what_there_is() {
        let drawing = Block::Drawing(Drawing { id: "a".into(), height: 300 });
        let photo = Block::Attachment(Attachment { mime: "image/png".into(), ..Default::default() });
        let title = p(Style::Title, "Uno");
        assert_eq!(summary(&[title.clone(), Block::Table(Table::new(2, 2))]), Summary::Tables(1));
        assert_eq!(summary(&[title.clone(), photo.clone(), photo]), Summary::Images(2));
        assert_eq!(summary(&[title.clone(), drawing]), Summary::Handwritten);
        assert_eq!(summary(&[title, p(Style::Body, "")]), Summary::Empty);
    }

    #[test]
    fn tags_need_a_letter_and_a_boundary() {
        let found = |text: &str| tags(&[p(Style::Body, text)]);
        assert_eq!(found("#casa y #Casa, #obra-2; correo#no #1 ##dos https://a.b/#c"), ["casa", "obra-2"]);
        assert_eq!(found("(#niño)"), ["niño"]);
        assert!(tags(&[p(Style::Mono, "#include")]).is_empty());
    }

    #[test]
    fn blocks_of_a_newer_version_survive() {
        let json = r#"[{"type":"paragraph","style":"title","runs":[{"text":"Hola","bold":true}]},{"type":"divider"},{"type":"map","lat":1.5}]"#;
        let blocks: Vec<Block> = serde_json::from_str(json).unwrap();
        assert!(matches!(&blocks[0], Block::Paragraph(p) if p.style == Style::Title && p.runs[0].marks.bold));
        assert_eq!(blocks[1], Block::Divider);
        assert!(matches!(blocks[2], Block::Unknown(_)));
        assert!(!is_empty(&blocks));
        let before: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(serde_json::to_value(&blocks).unwrap(), before);
    }

    #[test]
    fn numbers_follow_each_level() {
        use Style::{Body, Bullet, Number};
        let list = [(Number, 0), (Number, 1), (Number, 1), (Number, 0), (Bullet, 0), (Number, 0), (Body, 0), (Number, 0)];
        assert_eq!(numbers(list.map(Some)), [1, 1, 2, 2, 0, 1, 0, 1]);
        assert_eq!(numbers([Some((Number, 1)), Some((Number, 0)), Some((Number, 1)), None, Some((Number, 0))]), [1, 1, 1, 0, 1]);
    }

    #[test]
    fn tidy_joins_equal_neighbours() {
        let bold = Marks { bold: true, ..Default::default() };
        let run = |text: &str, marks: &Marks| Run { text: text.into(), marks: marks.clone() };
        let runs = tidy(vec![run("a", &bold), run("", &Marks::default()), run("b", &bold), Run::plain("c")]);
        assert_eq!(runs, [run("ab", &bold), Run::plain("c")]);
    }

    #[test]
    fn tables_are_rectangular() {
        let mut table = Table { rows: vec![vec![Cell::new()], vec![Cell::new(); 3]] };
        table.square();
        assert!(table.rows.iter().all(|r| r.len() == 3));
        let mut none = Table::default();
        none.square();
        assert_eq!((none.rows.len(), none.columns()), (1, 1));
    }
}

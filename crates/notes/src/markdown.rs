//! De una nota a Markdown y al revés.
//!
//! Cada línea de una nota es un párrafo suyo, así que dos seguidas se separan con un salto forzado (dos
//! espacios) y una vacía, con una línea en blanco. Los dos estilos de lista sin números salen igual, y el
//! color, el tamaño y la alineación, que Markdown no tiene, se pierden.

use crate::doc::{numbers, runs_text, tidy, Attachment, Block, Cell, Marks, Paragraph, Run, Style, Table};

// ---- Escribir ----

/// Zonas entre comillas invertidas, que se dejan como están.
fn code_end(rest: &str) -> Option<usize> {
    let ticks = rest.bytes().take_while(|b| *b == b'`').count();
    if ticks == 0 {
        return None;
    }
    let fence = &rest[..ticks];
    let mut from = ticks;
    while let Some(at) = rest[from..].find(fence) {
        let end = from + at + ticks;
        if !rest[end..].starts_with('`') {
            return Some(end);
        }
        from = end + rest[end..].bytes().take_while(|b| *b == b'`').count();
    }
    None
}

fn escape(text: &str, out: &mut String) {
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        if let Some(end) = code_end(&text[at..]) {
            out.push_str(&text[at..at + end]);
            at += end;
            continue;
        }
        let double = |d: &str| text[at..].starts_with(d) || text[..at].ends_with(c);
        if matches!(c, '\\' | '*' | '_' | '[' | ']' | '<') || (c == '~' && double("~~")) || (c == '=' && double("==")) {
            out.push('\\');
        }
        out.push(c);
        at += c.len_utf8();
    }
}

fn write_run(run: &Run, out: &mut String) {
    // «**negrita **» no es negrita: los espacios van fuera.
    let inner = run.text.trim_matches(' ');
    if inner.is_empty() {
        out.push_str(&run.text);
        return;
    }
    let start = run.text.len() - run.text.trim_start_matches(' ').len();
    out.push_str(&run.text[..start]);
    let m = &run.marks;
    let mut close = Vec::new();
    for (on, open, shut) in [
        (m.link.is_some(), "[", ""),
        (m.underline, "<u>", "</u>"),
        (m.highlight.is_some(), "==", "=="),
        (m.strike, "~~", "~~"),
        (m.bold, "**", "**"),
        (m.italic, "*", "*"),
    ] {
        if on {
            out.push_str(open);
            close.push(shut);
        }
    }
    escape(inner, out);
    close.iter().rev().for_each(|shut| out.push_str(shut));
    if let Some(link) = &m.link {
        out.push_str("](");
        write_target(link, out);
        out.push(')');
    }
    out.push_str(&run.text[start + inner.len()..]);
}

fn write_target(target: &str, out: &mut String) {
    if target.contains([' ', '(', ')', '<', '>']) {
        out.push('<');
        out.push_str(&target.replace('<', "%3C").replace('>', "%3E"));
        out.push('>');
    } else {
        out.push_str(target);
    }
}

fn runs(list: &[Run]) -> String {
    let mut out = String::new();
    list.iter().for_each(|run| write_run(run, &mut out));
    out
}

/// Una línea de texto que empieza como un encabezado, una lista o una cita no lo es.
fn guard(line: String) -> String {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    if line.starts_with(['#', '>', '-', '+', '|']) || line.starts_with("```") {
        return format!("\\{line}");
    }
    line
}

/// `asset` da la ruta de lo que no es texto (adjuntos y dibujos); lo que no tenga, no sale.
pub fn write(blocks: &[Block], asset: impl Fn(&Block) -> Option<String>) -> String {
    #[derive(PartialEq, Clone, Copy)]
    enum Last {
        Start,
        Blank,
        Text,
        List,
        Quote,
        Mono,
        Other,
    }
    let count = numbers(blocks.iter().map(|b| b.as_paragraph().map(|p| (p.style, p.indent))));
    let mut out = String::new();
    let mut last = Last::Start;
    for (block, number) in blocks.iter().zip(count) {
        if last == Last::Mono && block.as_paragraph().is_none_or(|p| p.style != Style::Mono) {
            out.push_str("```\n");
            last = Last::Other;
        }
        let gap = |out: &mut String, last: Last| {
            if !matches!(last, Last::Start | Last::Blank) {
                out.push('\n');
            }
        };
        match block {
            Block::Paragraph(p) if p.style == Style::Mono => {
                if last != Last::Mono {
                    gap(&mut out, last);
                    out.push_str("```\n");
                }
                out.push_str(&p.text());
                out.push('\n');
                last = Last::Mono;
            }
            Block::Paragraph(p) if p.runs.is_empty() && !p.style.is_list() => {
                out.push('\n');
                last = Last::Blank;
            }
            Block::Paragraph(p) => {
                let text = runs(&p.runs).replace('\u{2028}', "<br>");
                let quote = if p.quote { "> " } else { "" };
                let pad = "    ".repeat(p.indent.into());
                let (now, line) = match p.style {
                    Style::Title => (Last::Other, format!("# {text}")),
                    Style::Heading => (Last::Other, format!("## {text}")),
                    Style::Subheading => (Last::Other, format!("### {text}")),
                    Style::Bullet | Style::Dash => (Last::List, format!("{pad}- {text}")),
                    Style::Number => (Last::List, format!("{pad}{number}. {text}")),
                    Style::Check => (Last::List, format!("{pad}- [{}] {text}", if p.checked { 'x' } else { ' ' })),
                    Style::Body | Style::Mono => (if p.quote { Last::Quote } else { Last::Text }, guard(text)),
                };
                if now == last && matches!(now, Last::Text | Last::Quote) {
                    // El párrafo anterior sigue en esta línea.
                    out.truncate(out.trim_end_matches('\n').len());
                    out.push_str("  \n");
                } else if (now == Last::Text && matches!(last, Last::List | Last::Quote)) || (now == Last::List && matches!(last, Last::Text | Last::Quote)) || (now == Last::Quote && matches!(last, Last::Text | Last::List)) {
                    out.push('\n');
                }
                out.push_str(quote);
                out.push_str(&line);
                out.push('\n');
                last = now;
            }
            Block::Divider => {
                gap(&mut out, last);
                out.push_str("---\n");
                last = Last::Other;
            }
            Block::Table(t) => {
                gap(&mut out, last);
                let mut t = t.clone();
                t.square();
                for (i, row) in t.rows.iter().enumerate() {
                    for cell in row {
                        out.push_str("| ");
                        out.push_str(&runs(cell).replace('|', "\\|").replace(['\n', '\u{2028}'], "<br>"));
                        out.push(' ');
                    }
                    out.push_str("|\n");
                    if i == 0 {
                        out.push_str(&"| --- ".repeat(row.len()));
                        out.push_str("|\n");
                    }
                }
                out.push('\n');
                last = Last::Blank;
            }
            Block::Attachment(_) | Block::Drawing(_) => {
                let Some(path) = asset(block) else { continue };
                gap(&mut out, last);
                let (image, name) = match block {
                    Block::Attachment(a) => (a.mime.starts_with("image/"), a.name.as_str()),
                    _ => (true, ""),
                };
                out.push_str(if image { "![" } else { "[" });
                escape(name, &mut out);
                out.push_str("](");
                write_target(&path, &mut out);
                out.push_str(")\n\n");
                last = Last::Blank;
            }
            Block::Unknown(_) => {}
        }
    }
    if last == Last::Mono {
        out.push_str("```\n");
    }
    let end = out.trim_end_matches('\n').len();
    out.truncate(end);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

// ---- Leer ----

/// Dirección y largo de lo que hay entre paréntesis: `(ruta "título")`.
fn target(rest: &str) -> Option<(String, usize)> {
    let inside = rest.strip_prefix('(')?;
    if let Some(angle) = inside.strip_prefix('<') {
        let end = angle.find('>')?;
        let close = angle[end..].find(')')?;
        return Some((angle[..end].to_string(), 2 + end + close + 1));
    }
    let mut depth = 0;
    let end = inside.char_indices().find_map(|(i, c)| match c {
        '(' => {
            depth += 1;
            None
        }
        ')' if depth == 0 => Some(i),
        ')' => {
            depth -= 1;
            None
        }
        _ => None,
    })?;
    let link = inside[..end].split_whitespace().next().unwrap_or_default();
    Some((link.to_string(), end + 2))
}

fn closing_bracket(rest: &str) -> Option<usize> {
    let mut depth = 0;
    let mut skip = false;
    for (i, c) in rest.char_indices() {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Dónde se cierra lo que se abre con `mark` al principio de `rest`.
fn closing_mark(rest: &str, mark: &str) -> Option<usize> {
    let body = &rest[mark.len()..];
    if body.is_empty() || body.starts_with(char::is_whitespace) {
        return None;
    }
    let mut at = 0;
    while at < body.len() {
        let here = &body[at..];
        let c = here.chars().next()?;
        if c == '\\' {
            at += 1 + here[1..].chars().next().map_or(0, char::len_utf8);
        } else if let Some(end) = code_end(here) {
            at += end;
        } else if at > 0 && here.starts_with(mark) && !body[..at].ends_with(char::is_whitespace) {
            let run = here.chars().take_while(|x| *x == c).count();
            // En «*a **b** c*», el asterisco de dentro es de otra marca.
            if mark.len() == 1 && run == 2 {
                at += 2;
                continue;
            }
            let after = here[mark.len()..].chars().next();
            if c == '_' && after.is_some_and(char::is_alphanumeric) {
                at += mark.len();
                continue;
            }
            // «**a *b***»: se cierra con lo último.
            return Some(mark.len() + at + run.saturating_sub(mark.len()));
        } else {
            at += c.len_utf8();
        }
    }
    None
}

fn inline(text: &str, marks: &Marks, out: &mut Vec<Run>) {
    let mut plain = String::new();
    let mut at = 0;
    let flush = |plain: &mut String, out: &mut Vec<Run>| {
        if !plain.is_empty() {
            out.push(Run { text: std::mem::take(plain), marks: marks.clone() });
        }
    };
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().expect("quedan letras");
        if c == '\\' {
            if let Some(next) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
                plain.push(next);
                at += 2;
                continue;
            }
        }
        if let Some(end) = code_end(rest) {
            plain.push_str(&rest[..end]);
            at += end;
            continue;
        }
        if let Some(tag) = ["<br>", "<br/>", "<br />"].iter().find(|tag| rest.starts_with(**tag)) {
            plain.push('\u{2028}');
            at += tag.len();
            continue;
        }
        if let Some(end) = rest.strip_prefix("<u>").and_then(|r| r.find("</u>")) {
            flush(&mut plain, out);
            inline(&rest[3..3 + end], &Marks { underline: true, ..marks.clone() }, out);
            at += end + 7;
            continue;
        }
        if c == '<' {
            let link = rest[1..].find('>').map(|end| &rest[1..=end]);
            if let Some(link) = link.filter(|l| (l.contains("://") || l.starts_with("mailto:")) && !l.contains(char::is_whitespace)) {
                flush(&mut plain, out);
                out.push(Run { text: link.into(), marks: Marks { link: Some(link.into()), ..marks.clone() } });
                at += link.len() + 2;
                continue;
            }
        }
        // Una imagen dentro del texto queda como enlace.
        let bracket = usize::from(rest.starts_with("!["));
        if rest[bracket..].starts_with('[') {
            let found = closing_bracket(&rest[bracket..]).map(|end| end + bracket).and_then(|end| target(&rest[end + 1..]).map(|t| (end, t)));
            if let Some((end, (link, length))) = found {
                flush(&mut plain, out);
                let label = &rest[bracket + 1..end];
                let label = if label.is_empty() { link.as_str() } else { label };
                inline(label, &Marks { link: Some(link.clone()), ..marks.clone() }, out);
                at += end + 1 + length;
                continue;
            }
        }
        let inside_word = c == '_' && text[..at].ends_with(char::is_alphanumeric);
        let mark = ["**", "__", "~~", "==", "*", "_"].into_iter().find(|mark| rest.starts_with(*mark)).filter(|_| !inside_word);
        if let Some((mark, end)) = mark.and_then(|mark| closing_mark(rest, mark).map(|end| (mark, end))) {
            flush(&mut plain, out);
            let mut inner = marks.clone();
            match mark {
                "**" | "__" => inner.bold = true,
                "~~" => inner.strike = true,
                "==" => inner.highlight = Some(crate::doc::Highlight::Orange),
                _ => inner.italic = true,
            }
            inline(&rest[mark.len()..end], &inner, out);
            at += end + mark.len();
            continue;
        }
        plain.push(c);
        at += c.len_utf8();
    }
    flush(&mut plain, out);
}

fn read_runs(text: &str) -> Vec<Run> {
    let mut out = Vec::new();
    inline(text, &Marks::default(), &mut out);
    tidy(out)
}

/// Marca de lista al principio de la línea: estilo, si está hecha y el texto.
fn list_item(line: &str) -> Option<(Style, bool, &str)> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let rest = line[digits..].strip_prefix(['.', ')'])?;
        return (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (Style::Number, false, rest.trim_start()));
    }
    let rest = line.strip_prefix(['-', '*', '+', '•'])?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let rest = rest.trim_start();
    for (mark, done) in [("[ ]", false), ("[]", false), ("[x]", true), ("[X]", true)] {
        if let Some(text) = rest.strip_prefix(mark).filter(|t| t.is_empty() || t.starts_with(' ')) {
            return Some((Style::Check, done, text.trim_start()));
        }
    }
    Some((Style::Bullet, false, rest))
}

fn is_rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && ['-', '*', '_'].iter().any(|m| marks.chars().all(|c| c == *m))
}

fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut out = Vec::new();
    let mut start = 0;
    let mut skip = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            '|' => {
                out.push(line[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if !line[start..].trim().is_empty() {
        out.push(line[start..].trim());
    }
    out
}

fn is_table_rule(line: &str) -> bool {
    let cells = cells(line);
    line.contains('-') && !cells.is_empty() && cells.iter().all(|c| c.contains('-') && c.trim_matches(':').bytes().all(|b| b == b'-'))
}

/// Una línea que es solo una imagen.
fn image(line: &str) -> Option<Block> {
    let rest = line.trim().strip_prefix('!')?;
    let end = closing_bracket(rest)?;
    let (path, length) = target(&rest[end + 1..])?;
    if end + 1 + length != rest.len() {
        return None;
    }
    Some(Block::Attachment(Attachment { file: path, name: runs_text(&read_runs(&rest[1..end])), mime: "image/*".into(), ..Attachment::default() }))
}

/// Una imagen en su propia línea sale como un adjunto con la ruta tal como está escrita: quien llama la
/// busca y la copia, o la quita.
pub fn read(text: &str) -> Vec<Block> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = text.lines().collect();
    // Los datos del principio de muchos archivos (`---` … `---`) no son parte del texto.
    if lines.first() == Some(&"---") {
        let end = lines.iter().skip(1).position(|l| matches!(*l, "---" | "...")).map(|at| at + 1);
        if let Some(end) = end.filter(|end| lines[1..*end].iter().all(|l| l.contains(':') || l.trim_start().starts_with(['-', '#']) || l.trim().is_empty())) {
            lines.drain(..=end);
        }
    }
    let mut out: Vec<Block> = Vec::new();
    let mut indents: Vec<usize> = Vec::new();
    // Si la línea anterior es un párrafo que puede seguir, y si había una en blanco.
    let (mut open, mut blank) = (false, false);
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        i += 1;
        let mut line = raw.trim_end_matches(['\t', '\u{b}']).trim_start();
        let width: usize = raw.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum();
        if line.trim().is_empty() {
            blank = true;
            open = false;
            continue;
        }
        let quote = line.starts_with('>');
        while let Some(rest) = line.strip_prefix('>') {
            line = rest.trim_start();
        }
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| line.starts_with(*f)) {
            while i < lines.len() && !lines[i].trim_start().starts_with(fence) {
                out.push(Block::Paragraph(Paragraph { quote, ..Paragraph::new(Style::Mono, lines[i]) }));
                i += 1;
            }
            i += 1;
            (open, blank) = (false, false);
            indents.clear();
            continue;
        }
        if open && line.trim_end().bytes().all(|b| b == b'=') {
            if let Some(Block::Paragraph(p)) = out.last_mut() {
                p.style = Style::Title;
            }
            open = false;
            continue;
        }
        let hashes = line.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with([' ', '\t']) {
            let style = [Style::Title, Style::Heading, Style::Subheading][hashes.min(3) - 1];
            let title = line[hashes..].trim();
            let title = title.trim_end_matches('#').trim_end();
            out.push(Block::Paragraph(Paragraph { style, quote, runs: read_runs(title), ..Paragraph::default() }));
        } else if is_rule(line) {
            out.push(Block::Divider);
        } else if let Some(image) = image(line) {
            out.push(image);
        } else if line.contains('|') && lines.get(i).is_some_and(|next| is_table_rule(next)) {
            let read_row = |line: &str| -> Vec<Cell> {
                cells(line)
                    .into_iter()
                    .map(|c| {
                        let mut cell = read_runs(c);
                        cell.iter_mut().for_each(|run| run.text = run.text.replace('\u{2028}', "\n"));
                        cell
                    })
                    .collect()
            };
            let mut table = Table { rows: vec![read_row(line)] };
            i += 1;
            while i < lines.len() && lines[i].contains('|') {
                table.rows.push(read_row(lines[i]));
                i += 1;
            }
            table.square();
            out.push(Block::Table(table));
        } else if let Some((style, checked, text)) = list_item(line) {
            while indents.last().is_some_and(|w| *w > width) {
                indents.pop();
            }
            if indents.last().is_none_or(|w| width >= w + 2) {
                indents.push(width);
            }
            let indent = (indents.len() - 1).min(8) as u8;
            out.push(Block::Paragraph(Paragraph { style, indent, quote, checked, runs: read_runs(text.trim_end()), ..Paragraph::default() }));
            (open, blank) = (false, false);
            continue;
        } else {
            let hard = line.ends_with("  ") || line.ends_with('\\');
            let text = line.trim_end();
            let text = text.strip_suffix('\\').unwrap_or(text);
            let mut runs = read_runs(text);
            match out.last_mut() {
                // La línea sigue el párrafo anterior, también el de un elemento de lista.
                Some(Block::Paragraph(p)) if (open || (!blank && p.style.is_list())) && p.quote == quote => {
                    p.runs.push(Run::plain(" "));
                    p.runs.append(&mut runs);
                    p.runs = tidy(std::mem::take(&mut p.runs));
                    if !p.style.is_list() {
                        indents.clear();
                    }
                }
                last => {
                    indents.clear();
                    let body = matches!(last, Some(Block::Paragraph(p)) if p.style == Style::Body);
                    if blank && body {
                        out.push(Block::paragraph(Style::Body, ""));
                    }
                    out.push(Block::Paragraph(Paragraph { quote, runs, ..Paragraph::default() }));
                }
            }
            (open, blank) = (!hard, false);
            continue;
        }
        (open, blank) = (false, false);
        indents.clear();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(style: Style, text: &str) -> Block {
        Block::Paragraph(Paragraph { style, runs: read_runs(text), ..Paragraph::default() })
    }

    fn round(blocks: &[Block]) -> String {
        let text = write(blocks, |_| None);
        assert_eq!(read(&text), blocks, "\n{text}");
        text
    }

    #[test]
    fn a_whole_note_comes_back_the_same() {
        let nested = Block::Paragraph(Paragraph { indent: 1, ..Paragraph::new(Style::Bullet, "dentro") });
        let done = Block::Paragraph(Paragraph { checked: true, ..Paragraph::new(Style::Check, "hecho") });
        let quote = Block::Paragraph(Paragraph { quote: true, ..Paragraph::new(Style::Body, "cita") });
        let table = Block::Table(Table { rows: vec![vec![vec![Run::plain("a|b")], vec![]], vec![vec![Run::plain("1\n2")], vec![Run::plain("c")]]] });
        let text = round(&[
            p(Style::Title, "Título"),
            p(Style::Body, "uno"),
            p(Style::Body, "dos"),
            p(Style::Body, ""),
            p(Style::Body, "tres"),
            p(Style::Heading, "Lista"),
            p(Style::Bullet, "fuera"),
            nested,
            p(Style::Number, "primero"),
            p(Style::Number, "segundo"),
            p(Style::Check, "por hacer"),
            done,
            quote.clone(),
            quote,
            Block::Divider,
            p(Style::Mono, "let a = 1;"),
            p(Style::Mono, "  # nada"),
            table,
            p(Style::Subheading, "Fin"),
        ]);
        assert!(text.starts_with("# Título\nuno  \ndos\n\ntres\n## Lista\n- fuera\n    - dentro\n1. primero\n2. segundo\n- [ ] por hacer\n- [x] hecho\n"), "{text}");
    }

    #[test]
    fn formats_come_back_the_same() {
        let marks = |f: fn(&mut Marks)| {
            let mut m = Marks::default();
            f(&mut m);
            m
        };
        let run = |text: &str, marks: Marks| Run { text: text.into(), marks };
        let runs = vec![
            run("a ", Marks::default()),
            run("negrita", marks(|m| m.bold = true)),
            run(" y ", Marks::default()),
            run("todo", marks(|m| (m.bold, m.italic, m.strike, m.underline) = (true, true, true, true))),
            run(" ", Marks::default()),
            run("enlace", marks(|m| m.link = Some("https://a.b/c d".into()))),
            run(" snake_case 2*3 `x*y` [no] ~~", Marks::default()),
        ];
        round(&[Block::Paragraph(Paragraph { runs, ..Paragraph::default() })]);
    }

    #[test]
    fn text_that_looks_like_markdown_stays_text() {
        for text in ["# no", "- no", "1. no", "> no", "2) no", "**no", "a < b", "\\*", "+ no", "==", "``` no"] {
            let runs = vec![Run::plain(text)];
            round(&[Block::Paragraph(Paragraph { runs, ..Paragraph::default() })]);
        }
    }

    #[test]
    fn reads_what_others_write() {
        let text = "\u{feff}---\ntitle: x\n---\nTítulo\n===\r\n\r\nUna línea\nque sigue.\n\n* uno\n  sigue\n   * dos\n+ tres\n\n~~~rust\nfn x() {}\n~~~\n![foto](<mi foto.png>)\n__a__ _b_ <https://a.b>";
        let blocks = read(text);
        let texts: Vec<(Style, u8, String)> = blocks.iter().filter_map(Block::as_paragraph).map(|p| (p.style, p.indent, p.text())).collect();
        assert_eq!(
            texts,
            [
                (Style::Title, 0, "Título".into()),
                (Style::Body, 0, "Una línea que sigue.".into()),
                (Style::Bullet, 0, "uno sigue".into()),
                (Style::Bullet, 1, "dos".into()),
                (Style::Bullet, 0, "tres".into()),
                (Style::Mono, 0, "fn x() {}".into()),
                (Style::Body, 0, "a b https://a.b".into()),
            ]
        );
        assert!(blocks.iter().any(|b| matches!(b, Block::Attachment(a) if a.file == "mi foto.png" && a.name == "foto")));
        let last = blocks.last().and_then(Block::as_paragraph).unwrap();
        assert!(last.runs[0].marks.bold && last.runs[2].marks.italic && last.runs[4].marks.link.is_some());
    }

    #[test]
    fn odd_input_does_not_fail() {
        for text in ["", "\n\n", "|", "|-", "a|b\n-|-", "[", "![](", "\\", "**", "`", "<", "<u>", "- ", "#", "> ", "[a](b", "é*é*", "***a***", "_é_", "[a](<b"] {
            let blocks = read(text);
            let again = write(&blocks, |_| None);
            read(&again);
        }
    }

    #[test]
    fn attachments_use_the_given_path() {
        let photo = Block::Attachment(Attachment { name: "Mi foto".into(), mime: "image/png".into(), ..Attachment::default() });
        let pdf = Block::Attachment(Attachment { name: "a.pdf".into(), mime: "application/pdf".into(), ..Attachment::default() });
        assert_eq!(write(&[photo.clone(), pdf], |_| Some("x/a b".into())), "![Mi foto](<x/a b>)\n\n[a.pdf](<x/a b>)\n");
        assert_eq!(write(&[photo], |_| None), "");
    }
}

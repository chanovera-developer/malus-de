//! Órdenes de formato: las del popover `Aa`, el menú global y los atajos.

use super::{Enter, Line, NoteView};
use gtk4::prelude::*;
use notes_core::doc::{Align, Baseline, Block, Highlight, Marks, Paragraph, Run, Style, Table};

/// Formato del texto que se pone y se quita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
}

impl Mark {
    pub fn is_on(self, m: &Marks) -> bool {
        match self {
            Self::Bold => m.bold,
            Self::Italic => m.italic,
            Self::Underline => m.underline,
            Self::Strike => m.strike,
        }
    }

    fn set(self, m: &mut Marks, on: bool) {
        match self {
            Self::Bold => m.bold = on,
            Self::Italic => m.italic = on,
            Self::Underline => m.underline = on,
            Self::Strike => m.strike = on,
        }
    }
}

/// Del bloque de una línea de lista hasta el final de lo que cuelga de ella.
fn item_end(blocks: &[Block], at: usize) -> usize {
    let indent = blocks[at].as_paragraph().map_or(0, |p| p.indent);
    let inside = |b: &Block| b.as_paragraph().is_some_and(|p| p.style.is_list() && p.indent > indent);
    at + 1 + blocks[at + 1..].iter().take_while(|b| inside(b)).count()
}

/// Principio y final de la lista en la que está una línea.
fn list_around(blocks: &[Block], at: usize) -> Option<(usize, usize)> {
    let is_list = |b: &Block| b.as_paragraph().is_some_and(|p| p.style.is_list());
    is_list(&blocks[at]).then(|| {
        let start = at - blocks[..at].iter().rev().take_while(|b| is_list(b)).count();
        let end = at + blocks[at..].iter().take_while(|b| is_list(b)).count();
        (start, end)
    })
}

/// Pasa los elementos marcados detrás de los demás, con lo que cuelga de cada uno.
pub fn sink_checked(blocks: &mut [Block], start: usize, end: usize) {
    let mut open = Vec::new();
    let mut done = Vec::new();
    let mut at = start;
    while at < end {
        let next = item_end(blocks, at).min(end);
        let checked = blocks[at].as_paragraph().is_some_and(|p| p.style == Style::Check && p.checked);
        if checked { &mut done } else { &mut open }.extend_from_slice(&blocks[at..next]);
        at = next;
    }
    open.append(&mut done);
    blocks[start..end].clone_from_slice(&open);
}

/// Una línea por fila, con las celdas separadas por tabuladores.
fn table_text(table: &Table) -> Vec<Block> {
    let tab = || Run::plain("\t");
    table
        .rows
        .iter()
        .map(|row| {
            let mut runs: Vec<Run> = Vec::new();
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    runs.push(tab());
                }
                runs.extend(cell.iter().map(|r| Run { text: r.text.replace('\n', " "), marks: r.marks.clone() }));
            }
            Block::Paragraph(Paragraph { runs: notes_core::doc::tidy(runs), ..Paragraph::default() })
        })
        .collect()
}

impl NoteView {
    /// Cambia el estilo de las líneas seleccionadas.
    pub fn format_lines(&self, f: impl Fn(&mut Line)) {
        self.checkpoint();
        let (first, last) = self.note().selected_lines();
        self.note().edit_lines(first, last, f);
        self.after_program();
        self.changed();
        self.tell_format();
    }

    fn format_text(&self, f: impl Fn(&mut Marks)) {
        if self.note().has_selection() {
            self.checkpoint();
            self.note().edit_marks(f);
            self.changed();
        } else {
            self.note().edit_marks(f);
        }
        self.tell_format();
    }

    pub fn toggle_mark(&self, mark: Mark) {
        let on = !self.note().all_marks(|m| mark.is_on(m));
        self.format_text(|m| mark.set(m, on));
    }

    pub fn toggle_highlight(&self, color: Highlight) {
        let on = !self.note().all_marks(|m| m.highlight == Some(color));
        self.format_text(|m| m.highlight = on.then_some(color));
    }

    pub fn resize(&self, by: i8) {
        self.format_text(|m| m.size = if by == 0 { 0 } else { m.size.saturating_add(by).clamp(-4, 8) });
    }

    pub fn set_baseline(&self, baseline: Baseline) {
        self.format_text(|m| m.baseline = baseline);
    }

    pub fn clear_marks(&self) {
        self.format_text(|m| *m = Marks { link: m.link.take(), ..Marks::default() });
    }

    pub fn paste_marks(&self, marks: &Marks) {
        self.format_text(|m| *m = Marks { link: m.link.take(), ..marks.clone() });
    }

    /// Pone un estilo de párrafo. Volver a elegir la misma lista la quita.
    pub fn set_style(&self, style: Style) {
        let (first, last) = self.note().selected_lines();
        let already = style.is_list() && (first..=last).all(|l| self.note().line_info(l).style == style);
        let new = if already { Style::Body } else { style };
        self.format_lines(|l| {
            l.style = new;
            l.checked &= new == Style::Check;
            l.collapsed &= new.level().is_some();
        });
    }

    pub fn toggle_quote(&self) {
        let (first, last) = self.note().selected_lines();
        let on = !(first..=last).all(|l| self.note().line_info(l).quote);
        self.format_lines(|l| l.quote = on);
    }

    pub fn change_indent(&self, by: i8) {
        self.indent(by);
    }

    pub fn set_align(&self, align: Align) {
        self.format_lines(|l| l.align = align);
    }

    // ---- Listas de control ----

    pub fn toggle_checked_line(&self, line: usize) {
        self.checkpoint();
        self.note().edit_lines(line, line, |l| l.checked = !l.checked);
        self.sort_checked(line);
        self.after_program();
        self.changed();
    }

    /// Con «Ordenar automáticamente los elementos seleccionados», lo marcado pasa al final de su lista.
    fn sort_checked(&self, line: usize) {
        if !crate::app::settings::get().sort_checked {
            return;
        }
        let now = self.blocks();
        let Some((start, end)) = list_around(&now, line) else { return };
        let mut new = now.clone();
        sink_checked(&mut new, start, end);
        let cursor = self.cursor_place();
        self.show(&now, &new, cursor);
    }

    pub fn toggle_checked(&self) {
        let (first, last) = self.note().selected_lines();
        let on = !(first..=last).filter(|l| self.note().line_info(*l).style == Style::Check).all(|l| self.note().line_info(l).checked);
        self.format_lines(|l| l.checked = on && l.style == Style::Check);
        self.sort_checked(first);
    }

    /// Marca o desmarca toda la lista en la que está el cursor.
    pub fn check_all(&self, on: bool) {
        self.edit_list(|blocks, start, end| {
            for block in &mut blocks[start..end] {
                if let Block::Paragraph(p) = block {
                    p.checked = on && p.style == Style::Check;
                }
            }
        });
    }

    pub fn sink_checked(&self) {
        self.edit_list(|blocks, start, end| sink_checked(blocks, start, end));
    }

    pub fn delete_checked(&self) {
        self.edit_list(|blocks, start, end| {
            let mut at = 0;
            blocks.retain(|b| {
                at += 1;
                !(start..end).contains(&(at - 1)) || !b.as_paragraph().is_some_and(|p| p.checked && p.style == Style::Check)
            });
        });
    }

    fn edit_list(&self, f: impl FnOnce(&mut Vec<Block>, usize, usize)) {
        let cursor = self.cursor_place();
        let now = self.blocks();
        if let Some((start, end)) = list_around(&now, cursor.0) {
            let last = now.len() - 1;
            self.rewrite((cursor.0.min(last), cursor.1), |blocks| f(blocks, start, end));
        }
    }

    /// Mueve el elemento (o el párrafo) del cursor hacia arriba o hacia abajo, con lo que cuelga de él.
    pub fn move_item(&self, up: bool) {
        let (line, column) = self.cursor_place();
        let blocks = self.blocks();
        let end = item_end(&blocks, line);
        let to = if up {
            let Some(mut to) = line.checked_sub(1) else { return };
            let indent = blocks[line].as_paragraph().map_or(0, |p| p.indent);
            while to > 0 && blocks[to].as_paragraph().is_some_and(|p| p.style.is_list() && p.indent > indent) {
                to -= 1;
            }
            to
        } else {
            if end >= blocks.len() {
                return;
            }
            line + item_end(&blocks, end) - end
        };
        self.rewrite((to, column), |blocks| {
            let item: Vec<Block> = blocks.drain(line..end).collect();
            blocks.splice(to..to, item);
        });
    }

    /// Cambia las letras de lo seleccionado sin tocar su formato (mayúsculas y minúsculas).
    pub fn transform(&self, f: impl Fn(&str) -> String) {
        let note = self.note();
        let Some((start, end)) = note.selection_bounds() else { return };
        self.checkpoint();
        let (from, spans) = (start.offset(), note.blocks_between(&start, &end));
        // De atrás adelante: lo de antes no se mueve si cambia el largo.
        let mut lines: Vec<(usize, i32, Vec<notes_core::doc::Run>)> = Vec::new();
        for (i, block) in spans.iter().enumerate() {
            let line = start.line() as usize + i;
            let at = if i == 0 { from } else { note.line_start(line).offset() };
            if let Block::Paragraph(p) = block {
                lines.push((line, at, p.runs.clone()));
            }
        }
        let mut to = end.offset();
        note.quietly(|| {
            for (line, at, runs) in lines.into_iter().rev() {
                let old: i32 = runs.iter().map(|r| r.text.chars().count() as i32).sum();
                note.delete(&mut note.iter_at_offset(at), &mut note.iter_at_offset(at + old));
                let mut place = note.iter_at_offset(at);
                for run in runs {
                    let begin = place.offset();
                    let text = f(&run.text);
                    note.insert(&mut place, &text);
                    note.set_marks(&note.iter_at_offset(begin), &place, &run.marks);
                }
                to += place.offset() - at - old;
                note.restyle(line, line);
            }
        });
        note.quietly(|| note.select_range(&note.iter_at_offset(from), &note.iter_at_offset(to)));
        self.after_program();
        self.changed();
    }

    // ---- Tablas y secciones ----

    pub fn insert_table(&self) {
        let line = self.insert_objects(vec![Block::Table(Table::new(2, 2))]);
        if let Some(o) = self.note().object(line) {
            o.embed.enter(Enter::Start);
        }
    }

    /// La línea de la tabla en la que está el cursor.
    pub fn table_line(&self) -> Option<usize> {
        let note = self.note();
        let inside = note.objects().iter().find(|o| o.embed.place().is_some()).and_then(|o| note.line_of(&o.widget));
        inside.or_else(|| {
            let line = note.cursor().line() as usize;
            note.object(line).filter(|o| matches!(o.embed.read(), Block::Table(_))).map(|_| line)
        })
    }

    /// Cambia la tabla por una línea de texto por fila.
    pub fn table_to_text(&self) {
        let Some(line) = self.table_line() else { return };
        self.rewrite((line, 0), |blocks| {
            if let Block::Table(t) = &blocks[line] {
                let text = table_text(t);
                blocks.splice(line..=line, text);
            }
        });
        self.grab_focus();
    }

    pub fn set_folded(&self, line: usize, folded: bool) {
        let note = self.note();
        if note.section(line).is_empty() {
            return;
        }
        self.checkpoint();
        note.edit_lines(line, line, |l| l.collapsed = folded && l.style.level().is_some());
        self.folded();
    }

    fn folded(&self) {
        let note = self.note();
        note.refold();
        // El cursor no se queda en lo que ya no se ve.
        let mut line = note.cursor().line() as usize;
        if note.is_hidden(line) {
            while note.is_hidden(line) {
                line -= 1;
            }
            note.place_cursor(&note.line_end(line));
        }
        self.after_program();
        self.changed();
        self.tell_format();
    }

    /// Contrae o abre la sección del cursor.
    pub fn fold_here(&self, folded: bool) {
        let note = self.note();
        if let Some(line) = note.heading_of(note.cursor().line() as usize) {
            self.set_folded(line, folded);
        }
    }

    pub fn fold_all(&self, folded: bool) {
        let note = self.note();
        self.checkpoint();
        for line in 0..note.line_count() as usize {
            // El título de la nota no: se quedaría sola.
            let is = folded && line > 0 && !note.section(line).is_empty();
            if note.line_info(line).collapsed != is {
                note.edit_lines(line, line, |l| l.collapsed = is);
            }
        }
        self.folded();
    }

    // ---- Enlaces ----

    /// Texto y dirección del enlace bajo el cursor o de lo seleccionado.
    pub fn link_here(&self) -> (String, String) {
        let note = self.note();
        if let Some((start, end)) = note.selection_bounds() {
            let url = note.link_at(&start).map(|(url, ..)| url).unwrap_or_default();
            return (note.slice(&start, &end, false).to_string(), url);
        }
        note.link_at(&note.cursor())
            .map(|(url, a, b)| (note.slice(&a, &b, false).to_string(), url))
            .unwrap_or_default()
    }

    /// Pone un enlace en lugar de lo seleccionado, del enlace del cursor o donde esté. Sin dirección, lo quita.
    pub fn set_link(&self, text: &str, url: &str) {
        self.checkpoint();
        let note = self.note();
        let (mut start, mut end) = note
            .selection_bounds()
            .or_else(|| note.link_at(&note.cursor()).map(|(_, a, b)| (a, b)))
            .unwrap_or((note.cursor(), note.cursor()));
        let mut marks = note.marks_before(&start);
        marks.link = (!url.is_empty()).then(|| url.to_string());
        let from = start.offset();
        let text = if text.is_empty() { url } else { text };
        let same = note.slice(&start, &end, false) == text;
        if !same {
            note.quietly(|| {
                note.delete(&mut start, &mut end);
                note.insert(&mut start, &text.replace('\n', " "));
            });
        }
        let to = from + text.chars().count() as i32;
        note.set_marks(&note.iter_at_offset(from), &note.iter_at_offset(to), &marks);
        note.quietly(|| note.place_cursor(&note.iter_at_offset(to)));
        let line = note.cursor().line() as usize;
        note.restyle(line, line);
        self.after_program();
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::doc::Paragraph;

    fn item(text: &str, indent: u8, checked: bool) -> Block {
        Block::Paragraph(Paragraph { indent, checked, ..Paragraph::new(Style::Check, text) })
    }

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks.iter().filter_map(Block::as_paragraph).map(Paragraph::text).collect()
    }

    #[test]
    fn checked_items_go_last_with_their_children() {
        let mut blocks = vec![item("a", 0, true), item("a1", 1, false), item("b", 0, false), item("c", 0, true)];
        assert_eq!(list_around(&blocks, 2), Some((0, 4)));
        sink_checked(&mut blocks, 0, 4);
        assert_eq!(texts(&blocks), ["b", "a", "a1", "c"]);
    }

    #[test]
    fn an_item_ends_where_the_next_begins() {
        let blocks = [item("a", 0, false), item("a1", 1, false), item("a2", 2, false), item("b", 0, false)];
        assert_eq!(item_end(&blocks, 0), 3);
        assert_eq!(item_end(&blocks, 3), 4);
    }
}

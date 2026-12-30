//! Teclas del editor: listas que siguen solas, sangría, atajos al escribir y copiar y pegar.

use super::{look, Enter, NoteView};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib};
use notes_core::doc::{self, Block, Paragraph, Style};

/// Nombre con el que las notas se copian entre ellas, con su formato.
const MIME: &str = "application/x-malus-notes";

/// La lista que empieza con lo escrito antes de un espacio.
fn list_for(prefix: &str) -> Option<(Style, bool)> {
    Some(match prefix {
        "*" | "•" => (Style::Bullet, false),
        "-" | "–" => (Style::Dash, false),
        "1." | "1)" => (Style::Number, false),
        "[]" | "[ ]" => (Style::Check, false),
        "[x]" | "[X]" => (Style::Check, true),
        _ => return None,
    })
}

/// La dirección que hay al final de un texto, si lo es: desde qué letra y a dónde lleva.
fn address(text: &str) -> Option<(usize, String)> {
    let start = text.rfind(char::is_whitespace).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    let word = text[start..].trim_end_matches(['.', ',', ';', ':', ')', '!', '?']);
    let rest = ["https://", "http://", "www."].iter().find_map(|p| word.strip_prefix(p))?;
    if rest.len() < 3 || !rest.contains('.') {
        return None;
    }
    let url = if word.starts_with("www.") { format!("https://{word}") } else { word.to_string() };
    Some((text[..start].chars().count(), url))
}

impl NoteView {
    pub(super) fn install_keys(&self) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = self.downgrade();
        keys.connect_key_pressed(move |c, key, _, mods| {
            let Some(view) = weak.upgrade().filter(|v| v.is_editable()) else { return glib::Propagation::Proceed };
            // Dentro de una tabla, las teclas son de la celda.
            if !view.has_focus() || c.current_event().is_none() {
                return glib::Propagation::Proceed;
            }
            if view.key(key, mods) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.add_controller(keys);

        let weak = self.downgrade();
        self.note().connect_local("insert-text", true, move |values| {
            let text = values.get(2).and_then(|v| v.get::<String>().ok());
            let view = weak.upgrade()?;
            if !view.note().imp().raw.get() {
                if text.as_deref() == Some(" ") {
                    let weak = view.downgrade();
                    glib::idle_add_local_full(glib::Priority::HIGH, move || {
                        if let Some(view) = weak.upgrade() {
                            view.after_space();
                        }
                        glib::ControlFlow::Break
                    });
                } else if text.as_deref() == Some("=") {
                    let weak = view.downgrade();
                    glib::idle_add_local_full(glib::Priority::HIGH, move || {
                        if let Some(view) = weak.upgrade() {
                            Self::call(&view.imp().on_equals, ());
                        }
                        glib::ControlFlow::Break
                    });
                }
            }
            None
        });
    }

    fn key(&self, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        use gdk::ModifierType as M;
        let control = mods.intersects(M::CONTROL_MASK | M::SUPER_MASK);
        let shift = mods.contains(M::SHIFT_MASK);
        let alt = mods.contains(M::ALT_MASK);
        if alt {
            return false;
        }
        if control {
            // En una celda se deshace lo de toda la nota.
            let note = self.imp().outer.upgrade().unwrap_or_else(|| self.clone());
            return match key {
                gdk::Key::z if !shift => {
                    note.undo();
                    true
                }
                gdk::Key::z | gdk::Key::Z | gdk::Key::y => {
                    note.redo();
                    true
                }
                _ => false,
            };
        }
        if self.is_cell() {
            let f = self.imp().on_key.borrow().clone();
            return f.is_some_and(|f| f(key, mods));
        }
        if key == gdk::Key::Tab && !shift {
            let f = self.imp().on_key.borrow().clone();
            if f.is_some_and(|f| f(key, mods)) {
                return true;
            }
        }
        match key {
            gdk::Key::Down | gdk::Key::Up | gdk::Key::Left | gdk::Key::Right if !shift => self.step_into(key),
            gdk::Key::Return | gdk::Key::KP_Enter => self.enter(),
            gdk::Key::BackSpace => self.backspace(),
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab => self.tab(shift || key == gdk::Key::ISO_Left_Tab),
            _ => false,
        }
    }

    fn enter(&self) -> bool {
        let note = self.note();
        if note.has_selection() {
            return false;
        }
        let line = note.cursor().line() as usize;
        if note.has_object(line) {
            return false;
        }
        let info = note.line_info(line);
        if note.is_line_empty(line) && (info.style.is_list() || info.quote || info.indent > 0) {
            // Un elemento vacío termina la lista, de fuera adentro.
            self.format_lines(|l| {
                if l.indent > 0 {
                    l.indent -= 1;
                } else if l.style.is_list() {
                    l.style = Style::Body;
                } else {
                    l.quote = false;
                }
            });
            return true;
        }
        let ends = note.cursor().ends_line();
        let starts = note.cursor().starts_line() && !ends;
        note.begin_user_action();
        note.insert_at_cursor("\n");
        if info.style.level().is_some() && (ends || starts) {
            // Detrás de un título, texto normal; y el que se abre encima de uno, también.
            let new = if ends { line + 1 } else { line };
            note.edit_lines(new, new, |l| l.style = l.style.next());
        }
        note.end_user_action();
        // Cada línea se deshace por su lado.
        self.imp().last_edit.set(None);
        self.after_program();
        self.scroll_mark_onscreen(&note.get_insert());
        true
    }

    /// Las flechas entran en la tabla que hay al lado.
    fn step_into(&self, key: gdk::Key) -> bool {
        let note = self.note();
        if note.has_selection() {
            return false;
        }
        let cursor = note.cursor();
        let line = cursor.line() as usize;
        let mut to = cursor;
        let target = match key {
            gdk::Key::Down => self.forward_display_line(&mut to).then_some(to.line() as usize),
            gdk::Key::Up => self.backward_display_line(&mut to).then_some(to.line() as usize),
            gdk::Key::Right if note.has_object(line) => Some(line),
            gdk::Key::Right => cursor.ends_line().then_some(line + 1),
            _ if note.has_object(line) && !cursor.starts_line() => Some(line),
            _ => cursor.starts_line().then(|| line.checked_sub(1)).flatten(),
        };
        let from = if matches!(key, gdk::Key::Down | gdk::Key::Right) { Enter::Start } else { Enter::End };
        target.filter(|t| !note.is_hidden(*t)).and_then(|t| note.object(t)).is_some_and(|o| o.embed.enter(from))
    }

    /// Sale de una tabla hacia el párrafo de encima o el de debajo, que se hace si no lo hay.
    pub fn step_out(&self, line: usize, down: bool) {
        let note = self.note();
        let count = note.line_count() as usize;
        if down && line + 1 >= count {
            self.rewrite((line + 1, 0), |blocks| blocks.push(Block::Paragraph(Paragraph::default())));
        } else if !down && line == 0 {
            self.rewrite((0, 0), |blocks| blocks.insert(0, Block::Paragraph(Paragraph::default())));
        } else {
            note.place_cursor(&if down { note.line_start(line + 1) } else { note.line_end(line - 1) });
        }
        self.grab_focus();
        self.scroll_mark_onscreen(&note.get_insert());
    }

    /// Pone algo que no es texto donde está el cursor, en su propia línea. Devuelve cuál.
    pub fn insert_objects(&self, new: Vec<Block>) -> usize {
        let note = self.note();
        let line = note.selected_lines().1;
        let empty = note.is_line_empty(line);
        let at = if empty { line } else { line + 1 };
        let many = new.len();
        self.rewrite((at + many, 0), |blocks| {
            // En una línea vacía, ocupa su sitio.
            blocks.splice(at..at + usize::from(empty), new);
            if at + many >= blocks.len() || blocks[at + many].as_paragraph().is_none() {
                blocks.insert(at + many, Block::Paragraph(Paragraph::default()));
            }
        });
        self.scroll_mark_onscreen(&note.get_insert());
        at
    }

    fn backspace(&self) -> bool {
        let note = self.note();
        let cursor = note.cursor();
        if note.has_selection() || !cursor.starts_line() {
            return false;
        }
        let line = cursor.line() as usize;
        let info = note.line_info(line);
        if !note.has_object(line) && (info.style.is_list() || info.indent > 0 || info.quote) {
            self.format_lines(|l| {
                if l.style.is_list() {
                    l.style = Style::Body;
                } else if l.indent > 0 {
                    l.indent -= 1;
                } else {
                    l.quote = false;
                }
            });
            return true;
        }
        if line > 0 && note.has_object(line - 1) && !note.is_line_empty(line) {
            // El texto no puede ir pegado a una tabla: se pasa a ella, sin borrar nada.
            note.place_cursor(&note.line_end(line - 1));
            return true;
        }
        if line == 0 && info.style != Style::Body && note.is_line_empty(0) && note.line_count() == 1 {
            return true;
        }
        false
    }

    fn tab(&self, back: bool) -> bool {
        let (first, last) = self.note().selected_lines();
        let list = (first..=last).any(|l| self.note().line_info(l).style.is_list());
        if !list && !self.note().has_selection() && !back {
            return false;
        }
        self.indent(if back { -1 } else { 1 });
        true
    }

    /// Tras escribir un espacio: puede haber empezado una lista o terminado una dirección.
    fn after_space(&self) {
        let note = self.note();
        let cursor = note.cursor();
        if note.has_selection() || cursor.line_offset() < 2 {
            return;
        }
        let line = cursor.line() as usize;
        let mut space = cursor;
        space.backward_char();
        if space.char() != ' ' {
            return;
        }
        let before = note.slice(&note.line_start(line), &space, true).to_string();
        let info = note.line_info(line);
        if !self.is_cell() && info.style == Style::Body {
            if let Some((style, checked)) = list_for(&before) {
                self.checkpoint();
                note.quietly(|| note.delete(&mut note.line_start(line), &mut note.cursor()));
                note.edit_lines(line, line, |l| (l.style, l.checked) = (style, checked));
                self.after_program();
                self.changed();
                self.tell_format();
                return;
            }
        }
        if info.style != Style::Mono {
            if let Some((from, url)) = address(&before) {
                let start = note.at(line, from);
                if note.link_at(&start).is_none() {
                    let end = note.at(line, from + url.chars().count() - if before[..].contains("://") { 0 } else { "https://".len() });
                    let mut marks = note.marks_before(&end);
                    marks.link = Some(url);
                    note.set_marks(&start, &end, &marks);
                    self.changed();
                }
            }
        }
    }

    // ---- Copiar y pegar ----

    /// Copia lo seleccionado con su formato y, para otras apps, como texto. Dice si había algo.
    pub fn copy(&self) -> bool {
        let note = self.note();
        let Some((start, end)) = note.selection_bounds() else { return false };
        let blocks = note.blocks_between(&start, &end);
        let text = plain(&blocks);
        let own = serde_json::to_vec(&blocks).unwrap_or_default();
        let provider = gdk::ContentProvider::new_union(&[
            gdk::ContentProvider::for_bytes(MIME, &glib::Bytes::from_owned(own)),
            gdk::ContentProvider::for_value(&text.to_value()),
        ]);
        let _ = self.clipboard().set_content(Some(&provider));
        true
    }

    pub fn paste(&self) {
        let hook = self.imp().on_paste.borrow().clone();
        if hook.is_some_and(|f| f()) {
            return;
        }
        self.paste_text(false);
    }

    /// Pega el texto; `plain`, sin su formato.
    pub fn paste_text(&self, plain: bool) {
        let clipboard = self.clipboard();
        let own = !plain && clipboard.formats().contain_mime_type(MIME);
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            if own {
                if let Ok((stream, _)) = clipboard.read_future(&[MIME], glib::Priority::DEFAULT).await {
                    let out = gtk4::gio::MemoryOutputStream::new_resizable();
                    let flags = gtk4::gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gtk4::gio::OutputStreamSpliceFlags::CLOSE_TARGET;
                    if out.splice_future(&stream, flags, glib::Priority::DEFAULT).await.is_ok() {
                        if let Ok(blocks) = serde_json::from_slice::<Vec<Block>>(&out.steal_as_bytes()) {
                            if let Some(view) = weak.upgrade() {
                                view.insert_blocks(blocks);
                            }
                            return;
                        }
                    }
                }
            }
            if let (Ok(Some(text)), Some(view)) = (clipboard.read_text_future().await, weak.upgrade()) {
                let note = view.note();
                note.begin_user_action();
                note.delete_selection(true, view.is_editable());
                note.insert_interactive_at_cursor(&text, view.is_editable());
                note.end_user_action();
                view.scroll_mark_onscreen(&note.get_insert());
            }
        });
    }

    /// Mete unos bloques donde está el cursor, en lugar de lo seleccionado.
    pub fn insert_blocks(&self, mut blocks: Vec<Block>) {
        let note = self.note();
        if blocks.is_empty() {
            return;
        }
        if self.is_cell() {
            blocks.retain(|b| b.as_paragraph().is_some());
        }
        self.checkpoint();
        let now = self.blocks();
        let (start, end) = note.selection_bounds().unwrap_or((note.cursor(), note.cursor()));
        let (first, last) = (start.line() as usize, end.line() as usize);
        let head = note.blocks_between(&note.line_start(first), &start);
        let tail = note.blocks_between(&end, &note.line_end(last));
        let mut new = now[..first].to_vec();
        let (cursor, middle) = join(head, blocks, tail);
        let cursor = (first + cursor.0, cursor.1);
        new.extend(middle);
        new.extend_from_slice(&now[last + 1..]);
        self.show(&now, &new, cursor);
        self.changed();
        self.tell_format();
        self.scroll_mark_onscreen(&note.get_insert());
    }

    pub(super) fn indent(&self, by: i8) {
        self.format_lines(|l| l.indent = l.indent.saturating_add_signed(by).min(look::MAX_INDENT));
    }
}

/// Une lo que había antes, lo que se mete y lo que había después. Devuelve además dónde queda el cursor.
fn join(head: Vec<Block>, mut middle: Vec<Block>, tail: Vec<Block>) -> ((usize, usize), Vec<Block>) {
    let filled = |b: &Block| b.as_paragraph().is_none_or(|p| !p.runs.is_empty());
    let mut out: Vec<Block> = Vec::new();
    if let Some(head) = head.into_iter().next() {
        match (head, middle.first_mut()) {
            (Block::Paragraph(mut h), Some(Block::Paragraph(m))) if !h.runs.is_empty() => {
                // Lo primero sigue en la línea en la que se estaba.
                h.runs.append(&mut m.runs);
                *m = h;
            }
            (Block::Paragraph(h), Some(Block::Paragraph(m))) if m.style == Style::Body && !m.quote && m.indent == 0 => {
                // En una línea vacía, el texto sin estilo toma el de ella.
                *m = Paragraph { runs: std::mem::take(&mut m.runs), ..h };
            }
            (h, _) if filled(&h) => out.push(h),
            _ => {}
        }
    }
    out.append(&mut middle);
    let line = out.len() - 1;
    let mut column = out[line].as_paragraph().map_or(1, |p| p.text().chars().count());
    if let Some(tail) = tail.into_iter().next() {
        match (out.last_mut(), tail) {
            (Some(Block::Paragraph(last)), Block::Paragraph(mut t)) => last.runs.append(&mut t.runs),
            (_, t) if filled(&t) => out.push(t),
            _ => {}
        }
    }
    for block in &mut out {
        if let Block::Paragraph(p) = block {
            p.runs = doc::tidy(std::mem::take(&mut p.runs));
        }
    }
    column = column.max(0);
    ((line, column), out)
}

/// El texto para otras apps, con las marcas de las listas.
pub fn plain(blocks: &[Block]) -> String {
    if let [only] = blocks {
        return doc::plain_text(std::slice::from_ref(only));
    }
    let numbers = doc::numbers(blocks.iter().map(|b| b.as_paragraph().map(|p| (p.style, p.indent))));
    let lines = blocks.iter().zip(numbers).map(|(block, number)| {
        let text = doc::plain_text(std::slice::from_ref(block));
        let Some(p) = block.as_paragraph() else { return text };
        let mark = match p.style {
            Style::Bullet => "• ".to_string(),
            Style::Dash => "– ".to_string(),
            Style::Number => format!("{number}. "),
            Style::Check => if p.checked { "[x] " } else { "[ ] " }.to_string(),
            _ => String::new(),
        };
        format!("{}{mark}{text}", "\t".repeat(usize::from(p.indent)))
    });
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(style: Style, text: &str) -> Block {
        Block::paragraph(style, text)
    }

    #[test]
    fn typed_prefixes_start_lists() {
        assert_eq!(list_for("*"), Some((Style::Bullet, false)));
        assert_eq!(list_for("[x]"), Some((Style::Check, true)));
        assert_eq!(list_for("2."), None);
    }

    #[test]
    fn addresses_at_the_end() {
        assert_eq!(address("ver https://a.example/b"), Some((4, "https://a.example/b".into())));
        assert_eq!(address("www.example.org."), Some((0, "https://www.example.org".into())));
        assert_eq!(address("ñu www.example.org"), Some((3, "https://www.example.org".into())));
        assert_eq!(address("https://"), None);
        assert_eq!(address("hola"), None);
    }

    #[test]
    fn pasting_joins_the_ends() {
        let ((line, column), out) = join(vec![p(Style::Bullet, "ab")], vec![p(Style::Body, "1"), p(Style::Title, "22")], vec![p(Style::Bullet, "cd")]);
        assert_eq!((line, column), (1, 2));
        assert_eq!(out, [p(Style::Bullet, "ab1"), p(Style::Title, "22cd")]);
        let ((line, column), out) = join(vec![p(Style::Check, "")], vec![p(Style::Body, "x")], vec![p(Style::Check, "")]);
        assert_eq!((line, column), (0, 1));
        assert_eq!(out, [p(Style::Check, "x")]);
        let ((line, _), out) = join(vec![p(Style::Body, "a")], vec![Block::Divider], vec![p(Style::Body, "b")]);
        assert_eq!(line, 1);
        assert_eq!(out, [p(Style::Body, "a"), Block::Divider, p(Style::Body, "b")]);
    }

    #[test]
    fn plain_text_keeps_the_marks() {
        let blocks = [p(Style::Title, "Uno"), p(Style::Number, "a"), p(Style::Number, "b"), p(Style::Check, "c")];
        assert_eq!(plain(&blocks), "Uno\n1. a\n2. b\n[ ] c");
        assert_eq!(plain(&[p(Style::Bullet, "solo")]), "solo");
    }
}

//! El texto de una nota en un `GtkTextBuffer`: cada bloque es una línea.
//!
//! El estilo de los párrafos vive en un vector con una entrada por línea, y las etiquetas de GTK salen de
//! él: así un párrafo vacío conserva el suyo (ADR 0029, punto 4). Lo que no es texto (tablas, dibujos,
//! adjuntos) es un widget anclado, solo en su línea.

use super::look::{self, Look};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, TextChildAnchor, TextIter, TextTag};
use notes_core::doc::{self, Align, Baseline, Block, Highlight, Marks, Paragraph, Run, Style};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Lo de un párrafo que no es su texto.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub style: Style,
    pub indent: u8,
    pub align: Align,
    pub quote: bool,
    pub checked: bool,
    pub collapsed: bool,
}

impl Line {
    pub fn of(block: &Block) -> Self {
        block.as_paragraph().map_or_else(Self::default, |p| Self {
            style: p.style,
            indent: p.indent,
            align: p.align,
            quote: p.quote,
            checked: p.checked,
            collapsed: p.collapsed,
        })
    }

    fn with(&self, runs: Vec<Run>) -> Paragraph {
        Paragraph {
            style: self.style,
            indent: self.indent,
            align: self.align,
            quote: self.quote,
            checked: self.checked,
            collapsed: self.collapsed,
            runs,
        }
    }
}

/// Por dónde se entra a algo que no es texto, o a qué celda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enter {
    Start,
    End,
    Cell(usize, usize),
}

/// Lo que va anclado al texto: una tabla, un dibujo, un adjunto o una línea divisoria.
pub trait Embed {
    fn read(&self) -> Block;
    /// Ancho que hay para él.
    fn fit(&self, _width: i32) {}
    /// Cuánto sale por la izquierda del texto (las asas de una tabla).
    fn outside(&self) -> i32 {
        0
    }
    /// Los textos que tiene dentro, para buscar en ellos.
    fn views(&self) -> Vec<super::NoteView> {
        Vec::new()
    }
    /// La celda en la que se está escribiendo.
    fn place(&self) -> Option<(usize, usize)> {
        None
    }
    /// Lleva el cursor dentro. `false` si no hay dónde escribir.
    fn enter(&self, _from: Enter) -> bool {
        false
    }
}

pub struct Object {
    pub widget: gtk4::Widget,
    pub embed: Rc<dyn Embed>,
}

/// Un bloque que esta versión no entiende: se guarda como vino.
struct Kept(Block);

impl Embed for Kept {
    fn read(&self) -> Block {
        self.0.clone()
    }
}

/// Qué clase de cambio va a hacerse: los seguidos de la misma se deshacen juntos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Insert,
    Delete,
    Format,
}

type Make = Box<dyn Fn(&Block, &TextChildAnchor) -> Option<Object>>;
type Before = Box<dyn Fn(Edit)>;
type After = Box<dyn Fn()>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct NoteBuffer {
        pub lines: RefCell<Vec<Line>>,
        /// Los cambios los hace el programa: ni se deshacen ni toman formato de lo que tienen al lado.
        pub raw: Cell<bool>,
        /// Formato elegido sin nada seleccionado, para lo siguiente que se escriba.
        pub typing: RefCell<Option<Marks>>,
        pub objects: RefCell<Vec<(TextChildAnchor, Rc<Object>)>>,
        pub make: RefCell<Option<Make>>,
        pub before: RefCell<Option<Before>>,
        pub after: RefCell<Option<After>>,
        /// Margen izquierdo fijo: el de la celda de una tabla.
        pub side: Cell<Option<i32>>,
        /// Hay secciones contraídas.
        pub folded: Cell<bool>,
        pub paragraph_tags: RefCell<Vec<TextTag>>,
        pub action_depth: Cell<u32>,
        pub action_told: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NoteBuffer {
        const NAME: &'static str = "MalusNoteBuffer";
        type Type = super::NoteBuffer;
        type ParentType = gtk4::TextBuffer;
    }

    impl ObjectImpl for NoteBuffer {
        fn constructed(&self) {
            self.parent_constructed();
            self.lines.replace(vec![Line::default()]);
            self.obj().set_enable_undo(false);
        }
    }

    impl NoteBuffer {
        fn tell(&self, edit: Edit) {
            if self.raw.get() || (self.action_depth.get() > 0 && self.action_told.replace(true)) {
                return;
            }
            if let Some(f) = self.before.borrow().as_ref() {
                f(edit);
            }
        }

        /// Con las líneas y las etiquetas ya al día.
        fn told(&self) {
            if let Some(f) = self.after.borrow().as_ref() {
                f();
            }
        }
    }

    impl TextBufferImpl for NoteBuffer {
        fn begin_user_action(&self) {
            self.action_depth.set(self.action_depth.get() + 1);
            self.parent_begin_user_action();
        }

        fn end_user_action(&self) {
            self.parent_end_user_action();
            self.action_depth.set(self.action_depth.get().saturating_sub(1));
            if self.action_depth.get() == 0 {
                self.action_told.set(false);
            }
        }

        fn insert_text(&self, iter: &mut TextIter, text: &str) {
            let obj = self.obj();
            // Los otros saltos que GTK entiende como línea nueva.
            let mut text = text.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n").replace('\0', "");
            if self.raw.get() {
                let line = iter.line() as usize;
                self.parent_insert_text(iter, &text);
                let added = text.matches('\n').count();
                self.lines.borrow_mut().splice(line + 1..line + 1, std::iter::repeat_n(Line::default(), added));
                return;
            }
            if text.is_empty() {
                return;
            }
            self.tell(Edit::Insert);
            let line = iter.line() as usize;
            let at_start = iter.starts_line();
            let object = obj.has_object(line);
            // Junto a una tabla o un dibujo no se escribe: el texto va a su propia línea.
            let above = object && at_start;
            if above {
                text.push('\n');
            } else if object {
                text.insert(0, '\n');
            }
            let marks = self.typing.take().unwrap_or_else(|| obj.marks_before(iter));
            let from = iter.offset();
            let empty = at_start && iter.ends_line();
            self.parent_insert_text(iter, &text);
            let to = iter.offset();
            let added = text.matches('\n').count();
            if added > 0 {
                let mut lines = self.lines.borrow_mut();
                let own = lines[line].clone();
                let new = if object { Line::default() } else { Line { checked: false, collapsed: false, ..own.clone() } };
                lines.splice(line + 1..line + 1, std::iter::repeat_n(new.clone(), added));
                if at_start && !empty {
                    lines[line] = new;
                    lines[line + added] = own;
                }
            }
            obj.set_marks(&obj.iter_at_offset(from), &obj.iter_at_offset(to), &marks);
            obj.restyle(line, line + added);
            *iter = obj.iter_at_offset(to);
            if above && obj.cursor_position() == to {
                obj.place_cursor(&obj.iter_at_offset(to - 1));
            }
            self.told();
            *iter = obj.iter_at_offset(to);
        }

        fn delete_range(&self, start: &mut TextIter, end: &mut TextIter) {
            let obj = self.obj();
            if start.offset() > end.offset() {
                std::mem::swap(start, end);
            }
            let (first, last) = (start.line() as usize, end.line() as usize);
            self.tell(Edit::Delete);
            // Al borrar desde el principio de una línea hasta dentro de otra, manda lo que queda.
            let keep_last = last > first && start.starts_line() && !end.ends_line();
            self.parent_delete_range(start, end);
            {
                let mut lines = self.lines.borrow_mut();
                let removed: Vec<Line> = lines.drain(first + 1..=last).collect();
                if let Some(line) = removed.into_iter().next_back().filter(|_| keep_last) {
                    lines[first] = line;
                }
            }
            self.objects.borrow_mut().retain(|(anchor, _)| !anchor.is_deleted());
            if self.raw.get() {
                return;
            }
            let at = start.offset();
            let split = obj.split_object(first);
            obj.restyle(first, first + usize::from(split));
            self.told();
            *start = obj.iter_at_offset(at);
            *end = obj.iter_at_offset(at);
        }
    }
}

glib::wrapper! {
    pub struct NoteBuffer(ObjectSubclass<imp::NoteBuffer>) @extends gtk4::TextBuffer;
}

impl Default for NoteBuffer {
    fn default() -> Self {
        let buffer: Self = glib::Object::new();
        look::watch(&buffer);
        buffer
    }
}

/// Etiquetas que se ven pero no son formato de la nota.
const SHOWN: [&str; 5] = ["hash", "done", "fold", "found", "found-now"];

fn read_mark(marks: &mut Marks, tag: &str) {
    match tag.split_once(':') {
        None => match tag {
            "bold" => marks.bold = true,
            "italic" => marks.italic = true,
            "underline" => marks.underline = true,
            "strike" => marks.strike = true,
            "super" => marks.baseline = Baseline::Super,
            "sub" => marks.baseline = Baseline::Sub,
            _ => {}
        },
        Some(("highlight", name)) => marks.highlight = Highlight::ALL.into_iter().find(|h| look::highlight_name(*h) == name),
        Some(("size", n)) => marks.size = n.parse().unwrap_or(0),
        Some(("color", hex)) => marks.color = u32::from_str_radix(hex, 16).ok().map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]),
        Some(("link", url)) => marks.link = Some(url.to_string()),
        Some(_) => {}
    }
}

fn mark_tags(marks: &Marks) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (on, name) in [
        (marks.bold, "bold"),
        (marks.italic, "italic"),
        (marks.underline, "underline"),
        (marks.strike, "strike"),
        (marks.baseline == Baseline::Super, "super"),
        (marks.baseline == Baseline::Sub, "sub"),
    ] {
        if on {
            out.push(name.into());
        }
    }
    if let Some(h) = marks.highlight {
        out.push(format!("highlight:{}", look::highlight_name(h)));
    }
    if marks.size != 0 {
        out.push(format!("size:{}", marks.size));
    }
    if let Some([r, g, b]) = marks.color {
        out.push(format!("color:{r:02x}{g:02x}{b:02x}"));
    }
    if let Some(url) = &marks.link {
        out.push(format!("link:{url}"));
    }
    out
}

fn is_mark(name: &str) -> bool {
    !name.starts_with("p:") && !SHOWN.contains(&name)
}

impl NoteBuffer {
    // ---- Líneas ----

    pub fn line_info(&self, line: usize) -> Line {
        self.imp().lines.borrow().get(line).cloned().unwrap_or_default()
    }

    pub fn with_lines<T>(&self, f: impl FnOnce(&[Line]) -> T) -> T {
        f(&self.imp().lines.borrow())
    }

    pub fn line_start(&self, line: usize) -> TextIter {
        self.iter_at_line(line as i32).unwrap_or_else(|| self.end_iter())
    }

    pub fn line_end(&self, line: usize) -> TextIter {
        let mut iter = self.line_start(line);
        if !iter.ends_line() {
            iter.forward_to_line_end();
        }
        iter
    }

    pub fn line_text(&self, line: usize) -> String {
        self.slice(&self.line_start(line), &self.line_end(line), true).to_string()
    }

    pub fn is_line_empty(&self, line: usize) -> bool {
        self.line_start(line).ends_line()
    }

    pub fn cursor(&self) -> TextIter {
        self.iter_at_mark(&self.get_insert())
    }

    /// Primera y última línea de la selección, o la del cursor. Una selección que acaba al principio de
    /// una línea no la incluye.
    pub fn selected_lines(&self) -> (usize, usize) {
        match self.selection_bounds() {
            Some((a, b)) => {
                let last = if b.starts_line() && b.line() > a.line() { b.line() - 1 } else { b.line() };
                (a.line() as usize, last as usize)
            }
            None => {
                let line = self.cursor().line() as usize;
                (line, line)
            }
        }
    }

    /// Cambia el estilo de unas líneas. Las que tienen un objeto se quedan como están.
    pub fn edit_lines(&self, first: usize, last: usize, f: impl Fn(&mut Line)) {
        for line in first..=last {
            if !self.has_object(line) {
                if let Some(l) = self.imp().lines.borrow_mut().get_mut(line) {
                    f(l);
                }
            }
        }
        self.restyle(first, last);
    }

    // ---- Objetos ----

    pub fn object(&self, line: usize) -> Option<Rc<Object>> {
        let anchor = self.line_start(line).child_anchor()?;
        self.imp().objects.borrow().iter().find(|(a, _)| *a == anchor).map(|(_, o)| o.clone())
    }

    pub fn has_object(&self, line: usize) -> bool {
        self.line_start(line).child_anchor().is_some()
    }

    pub fn objects(&self) -> Vec<Rc<Object>> {
        self.imp().objects.borrow().iter().map(|(_, o)| o.clone()).collect()
    }

    /// La línea en la que está un widget anclado.
    pub fn line_of(&self, widget: &impl IsA<gtk4::Widget>) -> Option<usize> {
        let objects = self.imp().objects.borrow();
        let (anchor, _) = objects.iter().find(|(_, o)| o.widget == *widget.as_ref())?;
        Some(self.iter_at_child_anchor(anchor).line() as usize)
    }

    pub fn set_make_object(&self, f: impl Fn(&Block, &TextChildAnchor) -> Option<Object> + 'static) {
        *self.imp().make.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_before_edit(&self, f: impl Fn(Edit) + 'static) {
        *self.imp().before.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_after_edit(&self, f: impl Fn() + 'static) {
        *self.imp().after.borrow_mut() = Some(Box::new(f));
    }

    /// Separa un objeto del texto que se le haya pegado al borrar un salto.
    fn split_object(&self, line: usize) -> bool {
        let start = self.line_start(line);
        let mut found = start;
        while found.child_anchor().is_none() {
            if found.ends_line() || !found.forward_char() {
                return false;
            }
        }
        let before = !found.starts_line();
        if !before {
            found.forward_char();
            if found.ends_line() {
                return false;
            }
        }
        let cursor = self.cursor_position();
        let at = found.offset();
        self.quietly(|| self.insert(&mut found, "\n"));
        if cursor == at {
            self.place_cursor(&self.iter_at_offset(at));
        }
        true
    }

    // ---- Formato del texto ----

    fn marks_of(iter: &TextIter) -> Marks {
        let mut marks = Marks::default();
        for tag in iter.tags() {
            if let Some(name) = tag.name() {
                read_mark(&mut marks, &name);
            }
        }
        marks
    }

    /// El formato que tendría lo que se escriba aquí: el de la letra de antes o, al empezar la línea, el
    /// de la primera. Un enlace no sigue más allá de su final.
    pub fn marks_before(&self, iter: &TextIter) -> Marks {
        let here = Self::marks_of(iter);
        if iter.starts_line() {
            return if iter.ends_line() { Marks::default() } else { Marks { link: None, ..here } };
        }
        let mut before = *iter;
        before.backward_char();
        let mut marks = Self::marks_of(&before);
        if marks.link != here.link {
            marks.link = None;
        }
        marks
    }

    pub fn mark_tag(&self, name: &str) -> TextTag {
        let table = self.tag_table();
        table.lookup(name).unwrap_or_else(|| {
            let tag = TextTag::new(Some(name));
            look::mark(&tag, name);
            table.add(&tag);
            tag
        })
    }

    pub fn set_marks(&self, start: &TextIter, end: &TextIter, marks: &Marks) {
        if start.offset() >= end.offset() {
            return;
        }
        let mut present = Vec::new();
        let mut at = *start;
        while at.offset() < end.offset() {
            present.extend(at.tags());
            if !at.forward_to_tag_toggle(None::<&TextTag>) {
                break;
            }
        }
        for tag in present {
            if tag.name().is_some_and(|n| is_mark(&n)) {
                self.remove_tag(&tag, start, end);
            }
        }
        for name in mark_tags(marks) {
            self.apply_tag(&self.mark_tag(&name), start, end);
        }
    }

    /// Los trozos con distinto formato entre dos puntos.
    fn spans(&self, start: &TextIter, end: &TextIter) -> Vec<(i32, i32, Marks)> {
        let mut out = Vec::new();
        let mut at = *start;
        while at.offset() < end.offset() {
            let marks = Self::marks_of(&at);
            let from = at.offset();
            if !at.forward_to_tag_toggle(None::<&TextTag>) || at.offset() > end.offset() {
                at = *end;
            }
            out.push((from, at.offset(), marks));
        }
        out
    }

    /// Cambia el formato de lo seleccionado o, sin selección, el de lo que se escriba a continuación.
    pub fn edit_marks(&self, f: impl Fn(&mut Marks)) {
        let Some((start, end)) = self.selection_bounds() else {
            let mut marks = self.current_marks();
            f(&mut marks);
            *self.imp().typing.borrow_mut() = Some(marks);
            return;
        };
        for (from, to, mut marks) in self.spans(&start, &end) {
            f(&mut marks);
            self.set_marks(&self.iter_at_offset(from), &self.iter_at_offset(to), &marks);
        }
    }

    pub fn current_marks(&self) -> Marks {
        if let Some((start, _)) = self.selection_bounds() {
            return Self::marks_of(&start);
        }
        let typing = self.imp().typing.borrow().clone();
        typing.unwrap_or_else(|| self.marks_before(&self.cursor()))
    }

    /// Si todo lo seleccionado cumple algo (para poner o quitar un formato entero).
    pub fn all_marks(&self, f: impl Fn(&Marks) -> bool) -> bool {
        match self.selection_bounds() {
            Some((start, end)) => self.spans(&start, &end).iter().all(|(_, _, m)| f(m)),
            None => f(&self.current_marks()),
        }
    }

    /// Olvida el formato elegido sin escribir (al mover el cursor).
    pub fn forget_typing(&self) {
        self.imp().typing.take();
    }

    /// Enlace bajo un punto: dirección, principio y final.
    pub fn link_at(&self, iter: &TextIter) -> Option<(String, TextIter, TextIter)> {
        let url = Self::marks_of(iter).link?;
        let tag = self.mark_tag(&format!("link:{url}"));
        let (mut a, mut b) = (*iter, *iter);
        if !a.starts_tag(Some(&tag)) {
            a.backward_to_tag_toggle(Some(&tag));
        }
        b.forward_to_tag_toggle(Some(&tag));
        Some((url, a, b))
    }

    // ---- Aspecto ----

    /// Hace algo sin que cuente como un cambio de quien escribe.
    pub fn quietly(&self, f: impl FnOnce()) {
        let before = self.imp().raw.replace(true);
        f();
        self.imp().raw.set(before);
    }

    fn paragraph_tag(&self, line: &Line) -> TextTag {
        let name = format!("p:{:?}:{}:{:?}:{}", line.style, line.indent, line.align, line.quote);
        let table = self.tag_table();
        table.lookup(&name).unwrap_or_else(|| {
            let tag = TextTag::new(Some(&name));
            look::paragraph(&tag, line);
            if let Some(side) = self.imp().side.get() {
                tag.set_left_margin(side);
            }
            table.add(&tag);
            // Por debajo de las del texto.
            tag.set_priority(0);
            self.imp().paragraph_tags.borrow_mut().push(tag.clone());
            tag
        })
    }

    fn object_tag(&self, outside: i32) -> TextTag {
        let name = format!("p:object:{outside}");
        self.tag_table().lookup(&name).unwrap_or_else(|| {
            let tag = TextTag::builder().name(&name).left_margin(look::MARGIN - outside).pixels_above_lines(3).pixels_below_lines(3).build();
            self.tag_table().add(&tag);
            tag.set_priority(0);
            self.imp().paragraph_tags.borrow_mut().push(tag.clone());
            tag
        })
    }

    /// Vuelve a poner las etiquetas de GTK de unas líneas, según su estilo.
    pub fn restyle(&self, first: usize, last: usize) {
        let last = last.min(self.line_count().max(1) as usize - 1);
        for line in first..=last {
            let start = self.line_start(line);
            // Con su salto: es lo que da la altura a una línea vacía.
            let mut end = self.line_end(line);
            let text_end = end;
            end.forward_char();
            let info = self.line_info(line);
            let own = self.object(line).map_or_else(|| self.paragraph_tag(&info), |o| self.object_tag(o.embed.outside()));
            for tag in self.imp().paragraph_tags.borrow().iter().filter(|t| **t != own) {
                self.remove_tag(tag, &start, &end);
            }
            self.apply_tag(&own, &start, &end);
            for name in SHOWN {
                self.remove_tag(&self.mark_tag(name), &start, &end);
            }
            if info.style == Style::Check && info.checked {
                self.apply_tag(&self.mark_tag("done"), &start, &text_end);
            }
            if info.style != Style::Mono {
                let text = self.slice(&start, &text_end, true);
                for range in doc::tag_ranges(&text) {
                    let at = |byte: usize| self.iter_at_offset(start.offset() + text[..byte].chars().count() as i32);
                    self.apply_tag(&self.mark_tag("hash"), &at(range.start), &at(range.end));
                }
            }
        }
    }

    /// Tras cambiar el tamaño del texto o el tema.
    pub fn relook(&self, look: &Look) {
        let lines = self.imp().lines.borrow().clone();
        for line in &lines {
            if let Some(tag) = self.tag_table().lookup(&format!("p:{:?}:{}:{:?}:{}", line.style, line.indent, line.align, line.quote)) {
                look::paragraph_with(&tag, line, look);
                if let Some(side) = self.imp().side.get() {
                    tag.set_left_margin(side);
                }
            }
        }
        // Las que ya no usa ninguna línea se harían con el aspecto de antes.
        self.imp().paragraph_tags.borrow_mut().retain(|tag| {
            let used = tag.name().is_some_and(|n| n.starts_with("p:object")) || lines.iter().any(|l| tag.name().as_deref() == Some(&format!("p:{:?}:{}:{:?}:{}", l.style, l.indent, l.align, l.quote)));
            if !used {
                self.tag_table().remove(tag);
            }
            used
        });
        let mut marks = Vec::new();
        self.tag_table().foreach(|tag| marks.push(tag.clone()));
        for tag in marks {
            if let Some(name) = tag.name().filter(|n| !n.starts_with("p:")) {
                look::mark_with(&tag, &name, look);
            }
        }
    }

    // ---- Secciones ----

    /// Oculta lo que cuelga de los encabezados contraídos.
    pub fn refold(&self) {
        let any = self.with_lines(|l| l.iter().any(|l| l.collapsed));
        if !any && !self.imp().folded.get() {
            return;
        }
        self.imp().folded.set(any);
        let hidden = self.hidden_lines();
        let tag = self.mark_tag("fold");
        self.remove_tag(&tag, &self.start_iter(), &self.end_iter());
        for (line, hide) in hidden.iter().enumerate() {
            if *hide {
                let mut end = self.line_end(line);
                end.forward_char();
                self.apply_tag(&tag, &self.line_start(line), &end);
            }
        }
        for (anchor, object) in self.imp().objects.borrow().iter() {
            let line = self.iter_at_child_anchor(anchor).line() as usize;
            object.widget.set_visible(!hidden.get(line).copied().unwrap_or(false));
        }
    }

    fn level(&self, line: usize) -> Option<u8> {
        if self.has_object(line) { None } else { self.line_info(line).style.level() }
    }

    fn hidden_lines(&self) -> Vec<bool> {
        let collapsed: Vec<bool> = self.with_lines(|l| l.iter().map(|l| l.collapsed).collect());
        hidden((0..self.line_count() as usize).map(|i| (self.level(i), collapsed.get(i).copied().unwrap_or(false))))
    }

    /// Las líneas que cuelgan de un encabezado.
    pub fn section(&self, line: usize) -> std::ops::Range<usize> {
        let count = self.line_count() as usize;
        let Some(level) = self.level(line) else { return line + 1..line + 1 };
        let end = (line + 1..count).find(|l| self.level(*l).is_some_and(|other| other <= level)).unwrap_or(count);
        line + 1..end
    }

    /// El encabezado del que cuelga una línea, o ella misma si lo es.
    pub fn heading_of(&self, line: usize) -> Option<usize> {
        (0..=line).rev().find(|l| self.level(*l).is_some())
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.imp().folded.get() && self.hidden_lines().get(line).copied().unwrap_or(false)
    }

    /// Abre lo que haga falta para que se vea una línea. Dice si ha abierto algo.
    pub fn unfold_to(&self, line: usize) -> bool {
        let mut opened = false;
        while self.is_hidden(line) {
            let Some(at) = (0..line).rev().find(|l| self.line_info(*l).collapsed && self.section(*l).contains(&line)) else { break };
            self.imp().lines.borrow_mut()[at].collapsed = false;
            opened = true;
            self.refold();
        }
        opened
    }

    // ---- Documento ----

    fn read_runs(&self, start: &TextIter, end: &TextIter) -> Vec<Run> {
        let runs = self.spans(start, end).into_iter().map(|(from, to, marks)| Run {
            text: self.slice(&self.iter_at_offset(from), &self.iter_at_offset(to), true).to_string(),
            marks,
        });
        doc::tidy(runs.collect())
    }

    fn read_line(&self, line: usize) -> Block {
        match self.object(line) {
            Some(object) => object.embed.read(),
            None => Block::Paragraph(self.line_info(line).with(self.read_runs(&self.line_start(line), &self.line_end(line)))),
        }
    }

    pub fn blocks(&self) -> Vec<Block> {
        (0..self.line_count() as usize).map(|line| self.read_line(line)).collect()
    }

    /// Lo que hay entre dos puntos, con su estilo.
    pub fn blocks_between(&self, start: &TextIter, end: &TextIter) -> Vec<Block> {
        (start.line() as usize..=end.line() as usize)
            .map(|line| {
                let from = if line == start.line() as usize { *start } else { self.line_start(line) };
                let to = if line == end.line() as usize { *end } else { self.line_end(line) };
                if self.has_object(line) && from.offset() < to.offset() {
                    return self.read_line(line);
                }
                Block::Paragraph(self.line_info(line).with(self.read_runs(&from, &to)))
            })
            .collect()
    }

    fn write_line(&self, at: &mut TextIter, block: &Block) {
        let Block::Paragraph(p) = block else {
            let anchor = self.create_child_anchor(at);
            let made = self.imp().make.borrow().as_ref().and_then(|make| make(block, &anchor));
            let object = made.unwrap_or_else(|| Object { widget: gtk4::Label::new(None).upcast(), embed: Rc::new(Kept(block.clone())) });
            self.imp().objects.borrow_mut().push((anchor, Rc::new(object)));
            return;
        };
        for run in &p.runs {
            let from = at.offset();
            self.insert(at, &run.text.replace(['\n', '\r', '\u{2029}'], " "));
            self.set_marks(&self.iter_at_offset(from), at, &run.marks);
        }
    }

    /// Pone otro contenido tocando solo lo que cambia: no se mueve la vista ni se rehacen las tablas que
    /// siguen igual. `now` es lo que hay ([`Self::blocks`]).
    pub fn change(&self, now: &[Block], new: &[Block]) {
        let blank = [Block::Paragraph(Paragraph::default())];
        let new = if new.is_empty() { &blank[..] } else { new };
        let same = now.iter().zip(new).take_while(|(a, b)| a == b).count();
        let room = now.len().min(new.len()) - same;
        let tail = now.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
        let (old, fresh) = (now.len() - same - tail, &new[same..new.len() - tail]);
        if old == 0 && fresh.is_empty() {
            return;
        }
        self.quietly(|| {
            let mut at = self.line_start(same);
            if old > 0 {
                // Sin nada que poner en su sitio, fuera también un salto: el de detrás o, al final, el de
                // delante.
                let mut end = match (fresh.is_empty(), tail > 0) {
                    (false, _) => self.line_end(same + old - 1),
                    (true, true) => self.line_start(same + old),
                    (true, false) => {
                        at = self.line_end(same - 1);
                        self.end_iter()
                    }
                };
                self.delete(&mut at, &mut end);
            } else if tail == 0 {
                at = self.end_iter();
                self.insert(&mut at, "\n");
            }
            for (i, block) in fresh.iter().enumerate() {
                if i > 0 {
                    self.insert(&mut at, "\n");
                }
                self.write_line(&mut at, block);
            }
            if old == 0 && tail > 0 {
                self.insert(&mut at, "\n");
            }
        });
        self.imp().lines.replace(new.iter().map(Line::of).collect());
        debug_assert_eq!(self.line_count() as usize, new.len());
        if !fresh.is_empty() {
            self.restyle(same, same + fresh.len() - 1);
        }
        self.refold();
    }

    pub fn replace_all(&self, blocks: &[Block]) {
        // Nada en común: cada nota empieza de cero, también con el texto igual al de otra.
        self.quietly(|| {
            let (mut start, mut end) = self.bounds();
            self.delete(&mut start, &mut end);
        });
        self.imp().lines.replace(vec![Line::default()]);
        self.forget_typing();
        self.change(&[Block::Paragraph(Paragraph::default())], blocks);
        self.restyle(0, 0);
    }

    /// Punto del texto como línea y letra, que vale aunque cambie lo de antes.
    pub fn at(&self, line: usize, column: usize) -> TextIter {
        let end = self.line_end(line);
        let mut iter = self.line_start(line);
        iter.set_line_offset((column as i32).min(end.line_offset()));
        iter
    }
}

/// Qué líneas no se ven, con el nivel de encabezado de cada una y si está contraído.
fn hidden(lines: impl Iterator<Item = (Option<u8>, bool)>) -> Vec<bool> {
    let mut inside: Option<u8> = None;
    lines
        .map(|(level, collapsed)| {
            if let Some(from) = inside {
                if level.is_none_or(|l| l > from) {
                    return true;
                }
                inside = None;
            }
            if collapsed {
                inside = level;
            }
            false
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::hidden;

    #[test]
    fn a_collapsed_heading_hides_what_hangs_from_it() {
        let text = (None, false);
        let lines = [(Some(0), false), text, (Some(1), true), text, (Some(2), true), text, (Some(1), false), text];
        assert_eq!(hidden(lines.into_iter()), [false, false, false, true, true, true, false, false]);
        assert_eq!(hidden([(None, true), text].into_iter()), [false, false]);
    }
}

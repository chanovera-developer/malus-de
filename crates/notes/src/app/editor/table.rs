//! Una tabla dentro de la nota: una celda es otro editor, y sus asas abren el menú de la fila o la columna.

use super::buffer::{Embed, Enter, Object};
use super::NoteView;
use crate::app::widgets::Menu;
use gtk4::prelude::*;
use gtk4::{gdk, glib, Button, DrawingArea, Grid, Overlay};
use malus_de_common::i18n::t;
use notes_core::doc::{Block, Cell as Text, Paragraph, Run, Table as Data};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Sitio para las asas, encima y a la izquierda.
const HANDLES: i32 = 15;
const HANDLE: i32 = 13;
const RADIUS: f64 = 10.0;
/// Ancho de una columna vacía, y el menor al que se estrecha.
const COLUMN: i32 = 130;
const NARROW: i32 = 56;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Row(usize),
    Column(usize),
}

struct Table {
    me: Weak<Table>,
    root: Overlay,
    back: DrawingArea,
    grid: Grid,
    row_handle: Button,
    column_handle: Button,
    outer: glib::WeakRef<NoteView>,
    cells: RefCell<Vec<Vec<NoteView>>>,
    width: Cell<i32>,
    /// La celda en la que se escribe, y la fila o columna elegida con un asa.
    active: Cell<Option<(usize, usize)>>,
    chosen: Cell<Option<Line>>,
}

pub fn make(outer: &NoteView, data: &Data) -> Object {
    let handle = |class: &str| {
        let b = Button::builder().child(&crate::app::widgets::image("more", 11)).has_frame(false).visible(false).css_classes(["nt-handle", class]).build();
        b.set_focus_on_click(false);
        b
    };
    let table = Rc::new_cyclic(|me| Table {
        me: me.clone(),
        root: Overlay::builder().halign(gtk4::Align::Start).build(),
        back: DrawingArea::builder().can_target(false).build(),
        grid: Grid::builder().margin_top(HANDLES).margin_start(HANDLES).margin_end(1).margin_bottom(6).build(),
        row_handle: handle("nt-row-handle"),
        column_handle: handle("nt-column-handle"),
        outer: outer.downgrade(),
        cells: RefCell::default(),
        width: Cell::new(0),
        active: Cell::new(None),
        chosen: Cell::new(None),
    });
    table.root.set_child(Some(&table.back));
    table.root.add_overlay(&table.grid);
    table.root.set_measure_overlay(&table.grid, true);
    table.root.add_overlay(&table.row_handle);
    table.root.add_overlay(&table.column_handle);
    table.wire();
    table.build(data);
    Object { widget: table.root.clone().upcast(), embed: table }
}

/// Los párrafos de una celda.
fn paragraphs(cell: &Text) -> Vec<Block> {
    let mut lines = vec![Vec::new()];
    for run in cell {
        for (i, part) in run.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut().filter(|_| !part.is_empty()) {
                line.push(Run { text: part.to_string(), marks: run.marks.clone() });
            }
        }
    }
    lines.into_iter().map(|runs| Block::Paragraph(Paragraph { runs, ..Paragraph::default() })).collect()
}

fn text(blocks: Vec<Block>) -> Text {
    let mut out = Text::new();
    for (i, block) in blocks.into_iter().enumerate() {
        if i > 0 {
            out.push(Run::plain("\n"));
        }
        if let Block::Paragraph(mut p) = block {
            out.append(&mut p.runs);
        }
    }
    notes_core::doc::tidy(out)
}

/// Ancho de cada columna: el que pide, si caben todas; si no, las anchas ceden primero.
fn share(wanted: &[i32], room: i32) -> Vec<i32> {
    let mut out = wanted.to_vec();
    let floor = NARROW.min(room / wanted.len().max(1) as i32).max(24);
    let mut over = out.iter().sum::<i32>() - room;
    while over > 0 {
        let widest = out.iter().copied().max().unwrap_or(0);
        if widest <= floor {
            break;
        }
        let same = out.iter().filter(|w| **w == widest).count() as i32;
        let next = out.iter().copied().filter(|w| *w < widest).max().unwrap_or(0).max(floor);
        let cut = (over / same).clamp(1, widest - next);
        for w in &mut out {
            if *w == widest && over > 0 {
                *w -= cut;
                over -= cut;
            }
        }
    }
    out
}

impl Embed for Table {
    fn read(&self) -> Block {
        Block::Table(self.data())
    }

    fn fit(&self, width: i32) {
        self.width.set(width);
        self.widths();
    }

    fn outside(&self) -> i32 {
        HANDLES
    }

    fn views(&self) -> Vec<NoteView> {
        self.cells.borrow().iter().flatten().cloned().collect()
    }

    fn place(&self) -> Option<(usize, usize)> {
        let cells = self.cells.borrow();
        cells.iter().enumerate().find_map(|(r, row)| row.iter().position(|c| c.has_focus()).map(|c| (r, c)))
    }

    fn enter(&self, from: Enter) -> bool {
        let last = self.size();
        let (row, column, end) = match from {
            Enter::Start => (0, 0, false),
            Enter::End => (last.0 - 1, last.1 - 1, true),
            Enter::Cell(r, c) => (r.min(last.0 - 1), c.min(last.1 - 1), true),
        };
        self.go(row, column, end)
    }
}

impl Table {
    fn data(&self) -> Data {
        Data { rows: self.cells.borrow().iter().map(|row| row.iter().map(|c| text(c.blocks())).collect()).collect() }
    }

    fn size(&self) -> (usize, usize) {
        let cells = self.cells.borrow();
        (cells.len(), cells.first().map_or(0, Vec::len))
    }

    fn cell(&self, row: usize, column: usize) -> Option<NoteView> {
        self.cells.borrow().get(row).and_then(|r| r.get(column)).cloned()
    }

    fn go(&self, row: usize, column: usize, end: bool) -> bool {
        let Some(cell) = self.cell(row, column) else { return false };
        let note = cell.note();
        note.place_cursor(&if end { note.end_iter() } else { note.start_iter() });
        self.hide_outer_cursor();
        cell.grab_focus()
    }

    /// Un solo cursor a la vista. Antes de cambiar el foco: después, GTK ya no hace caso.
    fn hide_outer_cursor(&self) {
        if let Some(outer) = self.outer.upgrade() {
            outer.set_cursor_visible(false);
        }
    }

    fn build(self: &Rc<Self>, data: &Data) {
        let Some(outer) = self.outer.upgrade() else { return };
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        self.active.set(None);
        self.chosen.set(None);
        let mut cells = Vec::new();
        for (r, row) in data.rows.iter().enumerate() {
            let mut line = Vec::new();
            for (c, content) in row.iter().enumerate() {
                let cell = NoteView::cell(&outer);
                cell.set_editable(outer.is_editable());
                cell.load(&paragraphs(content));
                self.wire_cell(&cell, r, c);
                self.grid.attach(&cell, c as i32, r as i32, 1, 1);
                line.push(cell);
            }
            cells.push(line);
        }
        *self.cells.borrow_mut() = cells;
        self.widths();
        self.show_handles();
    }

    fn wire_cell(self: &Rc<Self>, cell: &NoteView, r: usize, c: usize) {
        let me = self.me.clone();
        cell.on_change(move || {
            if let Some(table) = me.upgrade() {
                table.widths();
            }
        });
        let me = self.me.clone();
        cell.on_key(move |key, mods| me.upgrade().is_some_and(|table| table.key(key, mods, r, c)));
        let me = self.me.clone();
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_enter(move |_| {
            if let Some(table) = me.upgrade() {
                table.active.set(Some((r, c)));
                table.chosen.set(None);
                table.show_handles();
            }
        });
        let me = self.me.clone();
        focus.connect_leave(move |_| {
            // Si pasa a otra celda, ella lo pone.
            if let Some(table) = me.upgrade().filter(|t| t.chosen.get().is_none() && t.active.get() == Some((r, c))) {
                table.active.set(None);
                table.show_handles();
            }
        });
        cell.add_controller(focus);
        if let Some(outer) = self.outer.upgrade() {
            let weak = outer.downgrade();
            cell.on_link(move |url| {
                if let Some(outer) = weak.upgrade() {
                    NoteView::call(&gtk4::subclass::prelude::ObjectSubclassIsExt::imp(&outer).on_link, url);
                }
            });
        }
    }

    /// Reparte el ancho entre las columnas según lo que piden sus textos.
    fn widths(&self) {
        let room = self.width.get() - 4;
        if room <= 0 {
            return;
        }
        let cells = self.cells.borrow();
        let columns = cells.first().map_or(0, Vec::len);
        let wanted: Vec<i32> = (0..columns)
            .map(|c| cells.iter().filter_map(|row| row.get(c)).map(natural).max().unwrap_or(0).max(COLUMN))
            .collect();
        for (c, width) in share(&wanted, room).into_iter().enumerate() {
            for cell in cells.iter().filter_map(|row| row.get(c)) {
                if cell.width_request() != width {
                    cell.set_width_request(width);
                }
            }
        }
        self.back.queue_draw();
    }

    // ---- Teclas ----

    fn key(self: &Rc<Self>, key: gdk::Key, mods: gdk::ModifierType, r: usize, c: usize) -> bool {
        let Some((cell, outer)) = self.cell(r, c).zip(self.outer.upgrade()) else { return false };
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        let (rows, columns) = self.size();
        let note = cell.note();
        let cursor = note.cursor();
        let leave = |down: bool| {
            if let Some(line) = outer.note().line_of(&self.root) {
                outer.step_out(line, down);
            }
            true
        };
        let before = || match (r, c) {
            (0, 0) => leave(false),
            (_, 0) => self.go(r - 1, columns - 1, true),
            _ => self.go(r, c - 1, true),
        };
        let edge = |down: bool| {
            let mut to = cursor;
            let moved = if down { cell.forward_display_line(&mut to) } else { cell.backward_display_line(&mut to) };
            !note.has_selection() && (!moved || to.is_end() && !down)
        };
        match key {
            gdk::Key::ISO_Left_Tab => before(),
            gdk::Key::Tab if shift => before(),
            gdk::Key::Tab => {
                if c + 1 < columns {
                    self.go(r, c + 1, true)
                } else {
                    self.below(r, 0, rows)
                }
            }
            gdk::Key::Return | gdk::Key::KP_Enter if !shift => self.below(r, c, rows),
            gdk::Key::Down if !shift && edge(true) => if r + 1 < rows { self.go(r + 1, c, false) } else { leave(true) },
            gdk::Key::Up if !shift && edge(false) => if r > 0 { self.go(r - 1, c, true) } else { leave(false) },
            gdk::Key::Right if !shift && !note.has_selection() && cursor.is_end() => {
                if c + 1 < columns {
                    self.go(r, c + 1, false)
                } else if r + 1 < rows {
                    self.go(r + 1, 0, false)
                } else {
                    leave(true)
                }
            }
            gdk::Key::Left if !shift && !note.has_selection() && cursor.is_start() => before(),
            _ => false,
        }
    }

    /// A la fila de debajo, que se hace si no la hay.
    fn below(self: &Rc<Self>, r: usize, c: usize, rows: usize) -> bool {
        if r + 1 >= rows {
            self.change(|d| add_row(d, r + 1));
        }
        self.go(r + 1, c, true)
    }

    // ---- Filas y columnas ----

    fn change(self: &Rc<Self>, f: impl FnOnce(&mut Data)) {
        let Some(outer) = self.outer.upgrade().filter(|o| o.is_editable()) else { return };
        outer.checkpoint();
        let mut data = self.data();
        f(&mut data);
        self.build(&data);
        outer.changed();
    }

    fn remove(self: &Rc<Self>) {
        if let Some((outer, line)) = self.outer.upgrade().and_then(|o| Some((o.clone(), o.note().line_of(&self.root)?))) {
            outer.rewrite((line, 0), |blocks| blocks[line] = Block::Paragraph(Paragraph::default()));
            outer.grab_focus();
        }
    }

    fn wire(self: &Rc<Self>) {
        let me = self.me.clone();
        self.back.set_draw_func(move |area, cr, w, h| {
            if let Some(table) = me.upgrade() {
                table.draw(area, cr, w, h);
            }
        });
        let me = self.me.clone();
        self.root.connect_get_child_position(move |_, child| {
            let table = me.upgrade()?;
            let (r, c) = table.active.get()?;
            let place = table.cell(r, c)?.compute_bounds(&table.root)?;
            let (x, y, w, h) = (place.x() as i32, place.y() as i32, place.width() as i32, place.height() as i32);
            if *child == table.row_handle {
                Some(gdk::Rectangle::new(0, y, HANDLE, h.max(1)))
            } else if *child == table.column_handle {
                Some(gdk::Rectangle::new(x, 0, w.max(1), HANDLE))
            } else {
                None
            }
        });
        let press = gtk4::GestureClick::builder().button(0).propagation_phase(gtk4::PropagationPhase::Capture).build();
        let me = self.me.clone();
        press.connect_pressed(move |_, _, _, _| {
            if let Some(table) = me.upgrade() {
                table.hide_outer_cursor();
            }
        });
        self.grid.add_controller(press);
        for (handle, row) in [(&self.row_handle, true), (&self.column_handle, false)] {
            let me = self.me.clone();
            handle.connect_clicked(move |b| {
                if let Some(table) = me.upgrade() {
                    table.menu(b, row);
                }
            });
        }
    }

    fn show_handles(&self) {
        let on = self.active.get().is_some() && self.outer.upgrade().is_some_and(|o| o.is_editable());
        for (handle, chosen) in [(&self.row_handle, matches!(self.chosen.get(), Some(Line::Row(_)))), (&self.column_handle, matches!(self.chosen.get(), Some(Line::Column(_))))] {
            handle.set_visible(on);
            if chosen { handle.add_css_class("on") } else { handle.remove_css_class("on") }
        }
        self.root.queue_allocate();
        self.back.queue_draw();
    }

    fn menu(self: &Rc<Self>, anchor: &Button, row: bool) {
        let Some((r, c)) = self.active.get() else { return };
        self.chosen.set(Some(if row { Line::Row(r) } else { Line::Column(c) }));
        self.show_handles();
        let (rows, columns) = self.size();
        let m = Menu::new();
        let run = |f: fn(&mut Data, usize), at: usize, to: (usize, usize)| {
            let me = self.me.clone();
            move || {
                if let Some(table) = me.upgrade() {
                    table.change(|d| f(d, at));
                    table.go(to.0, to.1, true);
                }
            }
        };
        if row {
            m.item(t("notes.row_above"), "", false, run(add_row, r, (r, c)));
            m.item(t("notes.row_below"), "", false, run(add_row, r + 1, (r + 1, c)));
            m.item(t("notes.row_delete"), "", false, run(remove_row, r, (r.min(rows.saturating_sub(2)), c))).set_sensitive(rows > 1);
        } else {
            m.item(t("notes.column_before"), "", false, run(add_column, c, (r, c)));
            m.item(t("notes.column_after"), "", false, run(add_column, c + 1, (r, c + 1)));
            m.item(t("notes.column_delete"), "", false, run(remove_column, c, (r, c.min(columns.saturating_sub(2))))).set_sensitive(columns > 1);
        }
        m.sep();
        let me = self.me.clone();
        m.item(t("notes.table_delete"), "trash", false, move || {
            if let Some(table) = me.upgrade() {
                table.remove();
            }
        });
        let me = self.me.clone();
        m.popover.connect_closed(move |_| {
            if let Some(table) = me.upgrade() {
                table.chosen.set(None);
                table.show_handles();
            }
        });
        m.popup(anchor, None);
    }

    fn draw(&self, area: &DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
        let cells = self.cells.borrow();
        let bounds = |r: usize, c: usize| cells.get(r).and_then(|row| row.get(c)).and_then(|v| v.compute_bounds(area));
        let color = area.color();
        let fg = |a: f64| malus_de_ui::tokens::Rgba::new(color.red().into(), color.green().into(), color.blue().into(), a);
        let (x, y) = (f64::from(HANDLES), f64::from(HANDLES));
        let (w, h) = (f64::from(w) - x - 1.0, f64::from(h) - y - 6.0);
        if w < 4.0 || h < 4.0 {
            return;
        }
        malus_de_ui::shape::squircle(cr, x, y, w, h, RADIUS);
        if cr.save().is_ok() {
            cr.clip();
            cr.set_source_rgba(color.red().into(), color.green().into(), color.blue().into(), 0.17);
            for r in 1..cells.len() {
                if let Some(b) = bounds(r, 0) {
                    cr.rectangle(x, f64::from(b.y()).round(), w, 1.0);
                }
            }
            for c in 1..cells.first().map_or(0, Vec::len) {
                if let Some(b) = bounds(0, c) {
                    cr.rectangle(f64::from(b.x()).round(), y, 1.0, h);
                }
            }
            let _ = cr.fill();
            let _ = cr.restore();
        }
        cr.new_path();
        malus_de_ui::shape::hairline(cr, x, y, w, h, RADIUS, fg(0.20));
        // La fila o la columna elegida, con el borde amarillo.
        let place = match self.chosen.get() {
            Some(Line::Row(r)) => bounds(r, 0).map(|b| (x, f64::from(b.y()), w, f64::from(b.height()))),
            Some(Line::Column(c)) => bounds(0, c).map(|b| (f64::from(b.x()), y, f64::from(b.width()), h)),
            None => None,
        };
        if let Some((x, y, w, h)) = place {
            let accent = malus_de_ui::tokens::accent();
            malus_de_ui::shape::squircle(cr, x + 1.0, y + 1.0, w - 2.0, h - 2.0, RADIUS.min(h / 2.0));
            cr.set_source_rgba(accent.r, accent.g, accent.b, 1.0);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
        }
    }
}

/// Lo que ocupa el texto de una celda en una línea.
fn natural(cell: &NoteView) -> i32 {
    let note = cell.note();
    let size = super::look::points(notes_core::doc::Style::Body, &super::look::now());
    let mut font = gtk4::pango::FontDescription::new();
    font.set_size((size * f64::from(gtk4::pango::SCALE)) as i32);
    let widest = (0..note.line_count() as usize).map(|line| {
        let layout = cell.create_pango_layout(Some(&note.line_text(line)));
        layout.set_font_description(Some(&font));
        let marked = note.line_start(line).forward_to_tag_toggle(None::<&gtk4::TextTag>);
        // Con negrita o letra más grande ocupa algo más.
        f64::from(layout.pixel_size().0) * if marked { 1.08 } else { 1.0 }
    });
    widest.fold(0.0, f64::max).ceil() as i32 + 2 * super::CELL_SIDE + 4
}

fn add_row(data: &mut Data, at: usize) {
    let columns = data.columns();
    data.rows.insert(at.min(data.rows.len()), vec![Text::new(); columns]);
}

fn remove_row(data: &mut Data, at: usize) {
    if data.rows.len() > 1 {
        data.rows.remove(at);
    }
}

fn add_column(data: &mut Data, at: usize) {
    data.rows.iter_mut().for_each(|row| row.insert(at.min(row.len()), Text::new()));
}

fn remove_column(data: &mut Data, at: usize) {
    if data.columns() > 1 {
        data.rows.iter_mut().for_each(|row| {
            row.remove(at);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notes_core::doc::Marks;

    #[test]
    fn cells_keep_their_lines_and_marks() {
        let bold = Marks { bold: true, ..Marks::default() };
        let cell = vec![Run::plain("uno\ndos "), Run { text: "tres\n".into(), marks: bold }];
        assert_eq!(paragraphs(&cell).len(), 3);
        let back = text(paragraphs(&cell));
        assert_eq!(back.iter().map(|r| r.text.as_str()).collect::<String>(), "uno\ndos tres\n");
        assert!(back.iter().any(|r| r.text == "tres" && r.marks.bold));
        assert!(text(paragraphs(&Text::new())).is_empty());
    }

    #[test]
    fn wide_columns_give_way_first() {
        assert_eq!(share(&[130, 130], 600), [130, 130]);
        assert_eq!(share(&[130, 700], 500), [130, 370]);
        let many = share(&[130; 9], 500);
        assert!(many.iter().sum::<i32>() <= 500 && many.iter().all(|w| *w >= 24), "{many:?}");
        assert_eq!(share(&[400, 300, 60], 500).iter().sum::<i32>(), 500);
    }

    #[test]
    fn rows_and_columns_come_and_go() {
        let mut data = Data::new(2, 2);
        add_row(&mut data, 1);
        add_column(&mut data, 0);
        assert_eq!((data.rows.len(), data.columns()), (3, 3));
        remove_row(&mut data, 0);
        remove_column(&mut data, 2);
        assert_eq!((data.rows.len(), data.columns()), (2, 2));
        let mut one = Data::new(1, 1);
        remove_row(&mut one, 0);
        remove_column(&mut one, 0);
        assert_eq!((one.rows.len(), one.columns()), (1, 1));
    }
}

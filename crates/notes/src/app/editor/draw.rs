//! Lo que se dibuja en el margen y encima del texto.

use super::look::{self, MARGIN, MARKER, STEP};
use super::{Line, NoteView};
use gtk4::cairo::{Context, LineCap, LineJoin};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{graphene, pango, Snapshot};
use notes_core::doc::Style;

/// Sitio de la fecha, encima de la nota.
pub const DATE_HEIGHT: i32 = 32;
const BOX: f64 = 16.0;

fn paint(cr: &Context, hex: u32, alpha: f64) {
    let part = |shift: u32| f64::from(hex >> shift & 255) / 255.0;
    cr.set_source_rgba(part(16), part(8), part(0), alpha);
}

pub fn checkbox(cr: &Context, x: f64, y: f64, size: f64, checked: bool, look: &look::Look, fg: (f64, f64, f64)) {
    let r = size / 2.0;
    cr.new_path();
    if checked {
        cr.arc(x, y, r, 0.0, std::f64::consts::TAU);
        paint(cr, look::accent(look.dark), 1.0);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(size * 0.11);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        cr.move_to(x - r * 0.42, y + r * 0.04);
        cr.line_to(x - r * 0.10, y + r * 0.36);
        cr.line_to(x + r * 0.44, y - r * 0.32);
    } else {
        cr.arc(x, y, r - 0.7, 0.0, std::f64::consts::TAU);
        cr.set_source_rgba(fg.0, fg.1, fg.2, 0.32);
        cr.set_line_width(1.4);
    }
    let _ = cr.stroke();
}

impl NoteView {
    fn text_color(&self) -> (f64, f64, f64) {
        let c = self.color();
        (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()))
    }

    /// Las líneas que se ven, con su sitio: principio y alto.
    fn visible_lines(&self) -> Vec<(usize, i32, i32)> {
        let area = self.visible_rect();
        let (mut iter, _) = self.line_at_y(area.y());
        let mut out = Vec::new();
        loop {
            let (y, h) = self.line_yrange(&iter);
            if y > area.y() + area.height() {
                break;
            }
            // Lo de una sección contraída no ocupa nada.
            if h > 0 {
                out.push((iter.line() as usize, y, h));
            }
            if !iter.forward_line() {
                break;
            }
        }
        // `forward_line` no llega a una última línea vacía.
        let last = self.note().line_count() as usize - 1;
        if out.last().is_some_and(|(l, ..)| l + 1 == last) && self.note().is_line_empty(last) {
            let (y, h) = self.line_yrange(&self.note().end_iter());
            out.push((last, y, h));
        }
        out
    }

    /// El encabezado que hay a esa altura, si tiene algo que ocultar.
    pub(super) fn heading_under(&self, y: f64) -> Option<usize> {
        if self.is_cell() {
            return None;
        }
        let (_, by) = self.point(0.0, y);
        let (iter, _) = self.line_at_y(by);
        let line = iter.line() as usize;
        (!self.note().is_line_empty(line) && !self.note().section(line).is_empty()).then_some(line)
    }

    /// La flecha de una sección, a la izquierda de su encabezado.
    pub(super) fn fold_at(&self, x: f64, y: f64) -> Option<usize> {
        let line = self.heading_under(y)?;
        let (bx, by) = self.point(x, y);
        let (cx, cy) = self.fold_place(line);
        ((f64::from(bx) - cx).abs() < 9.0 && (f64::from(by) - cy).abs() < 12.0).then_some(line)
    }

    fn fold_place(&self, line: usize) -> (f64, f64) {
        let first = self.iter_location(&self.note().line_start(line));
        (f64::from(look::left(&self.note().line_info(line))) - 13.0, f64::from(first.y()) + f64::from(first.height()) / 2.0)
    }

    /// Centro de la casilla de una línea, en el texto.
    fn checkbox_place(&self, line: usize, info: &Line) -> (f64, f64) {
        let first = self.iter_location(&self.note().line_start(line));
        (f64::from(look::left(info) - MARKER) + BOX / 2.0 + 2.0, f64::from(first.y()) + f64::from(first.height()) / 2.0)
    }

    pub(super) fn checkbox_at(&self, x: f64, y: f64) -> Option<usize> {
        let (bx, by) = self.point(x, y);
        let (iter, _) = self.line_at_y(by);
        let line = iter.line() as usize;
        let info = self.note().line_info(line);
        if self.is_cell() || info.style != Style::Check || self.note().has_object(line) {
            return None;
        }
        let (cx, cy) = self.checkbox_place(line, &info);
        ((f64::from(bx) - cx).abs() < 12.0 && (f64::from(by) - cy).abs() < 12.0).then_some(line)
    }

    pub(super) fn on_date_text(&self, y: f64) -> bool {
        let (_, by) = self.point(0.0, y);
        !self.is_cell() && y > f64::from(self.imp().header.get()) && (-DATE_HEIGHT + 6..-4).contains(&by)
    }

    pub(super) fn draw_margin(&self, snapshot: &Snapshot) {
        if self.is_cell() {
            return;
        }
        let area = self.visible_rect();
        let bounds = graphene::Rect::new(area.x() as f32, (area.y() - 80) as f32, area.width().max(1) as f32, (area.height() + 160) as f32);
        let cr = snapshot.append_cairo(&bounds);
        let look = look::now();
        let fg = self.text_color();

        let date = self.imp().date.borrow();
        if !date.is_empty() {
            let layout = self.create_pango_layout(Some(&date));
            let mut font = pango::FontDescription::new();
            font.set_size((8.6 * f64::from(pango::SCALE)) as i32);
            font.set_weight(pango::Weight::Normal);
            layout.set_font_description(Some(&font));
            let (w, _) = layout.pixel_size();
            cr.set_source_rgba(fg.0, fg.1, fg.2, 0.45);
            cr.move_to(f64::from((self.width() - w) / 2), f64::from(8 - DATE_HEIGHT));
            pangocairo::functions::show_layout(&cr, &layout);
        }

        let numbers = self.numbers();
        for (line, y, height) in self.visible_lines() {
            let info = self.note().line_info(line);
            if self.note().has_object(line) {
                continue;
            }
            if info.quote {
                cr.rectangle(f64::from(MARGIN + i32::from(info.indent) * STEP) + 1.0, f64::from(y), 3.0, f64::from(height));
                cr.set_source_rgba(fg.0, fg.1, fg.2, 0.22);
                let _ = cr.fill();
            }
            if info.collapsed || self.imp().hovered.get() == Some(line) {
                let (x, y) = self.fold_place(line);
                let (dx, dy) = if info.collapsed { (2.2, 4.4) } else { (4.4, 2.2) };
                cr.new_path();
                if info.collapsed {
                    cr.move_to(x - dx, y - dy);
                    cr.line_to(x + dx, y);
                    cr.line_to(x - dx, y + dy);
                } else {
                    cr.move_to(x - dx, y - dy);
                    cr.line_to(x, y + dy);
                    cr.line_to(x + dx, y - dy);
                }
                cr.set_line_width(1.8);
                cr.set_line_cap(LineCap::Round);
                cr.set_line_join(LineJoin::Round);
                cr.set_source_rgba(fg.0, fg.1, fg.2, 0.5);
                let _ = cr.stroke();
            }
            if !info.style.is_list() {
                continue;
            }
            let first = self.iter_location(&self.note().line_start(line));
            let middle = f64::from(first.y()) + f64::from(first.height()) / 2.0;
            let edge = f64::from(look::left(&info));
            cr.set_source_rgba(fg.0, fg.1, fg.2, 0.85);
            match info.style {
                Style::Bullet => {
                    cr.arc(edge - 13.0, middle + 0.5, 2.6 * look.zoom.sqrt(), 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
                Style::Dash => {
                    cr.rectangle(edge - 18.0, middle, 8.0, 1.4);
                    let _ = cr.fill();
                }
                Style::Number => {
                    let layout = self.create_pango_layout(Some(&format!("{}.", numbers.get(line).copied().unwrap_or(1))));
                    let mut font = pango::FontDescription::new();
                    font.set_size((look::points(Style::Number, &look) * f64::from(pango::SCALE)) as i32);
                    font.set_weight(pango::Weight::Normal);
                    layout.set_font_description(Some(&font));
                    let (w, h) = layout.pixel_size();
                    cr.move_to(edge - 7.0 - f64::from(w), middle - f64::from(h) / 2.0);
                    pangocairo::functions::show_layout(&cr, &layout);
                }
                _ => {
                    let (x, y) = self.checkbox_place(line, &info);
                    checkbox(&cr, x, y, BOX, info.checked, &look, fg);
                }
            }
        }
    }
}

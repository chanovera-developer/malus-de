//! El globo `Aa`: formato del texto y estilo del párrafo.

use super::editor::commands::Mark;
use super::editor::{look, NoteView};
use super::widgets::{self, Menu};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Label};
use malus_de_common::i18n::t;
use notes_core::doc::{Highlight, Style};

pub const STYLES: [(Style, &str); 8] = [
    (Style::Title, "title"),
    (Style::Heading, "heading"),
    (Style::Subheading, "subheading"),
    (Style::Body, "body"),
    (Style::Mono, "mono"),
    (Style::Bullet, "bullet"),
    (Style::Dash, "dash"),
    (Style::Number, "number"),
];

pub const MARKS: [(Mark, &str); 4] = [(Mark::Bold, "bold"), (Mark::Italic, "italic"), (Mark::Underline, "underline"), (Mark::Strike, "strike")];

fn dot(h: Highlight, on: bool) -> DrawingArea {
    let a = DrawingArea::builder().content_width(18).content_height(18).can_target(false).build();
    a.set_draw_func(move |_, cr, w, h2| {
        let (c, ..) = look::highlight(h);
        let part = |s: u32| f64::from(c >> s & 255) / 255.0;
        cr.arc(f64::from(w) / 2.0, f64::from(h2) / 2.0, 7.0, 0.0, std::f64::consts::TAU);
        cr.set_source_rgb(part(16), part(8), part(0));
        let _ = cr.fill();
        if on {
            cr.arc(f64::from(w) / 2.0, f64::from(h2) / 2.0, 2.6, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.fill();
        }
    });
    a
}

pub fn show(view: &NoteView, anchor: &Button) {
    let menu = Menu::new();
    menu.set_width(214);
    let now = view.format();
    let row = GtkBox::builder().spacing(3).css_classes(["nt-marks"]).homogeneous(true).build();
    for (mark, name) in MARKS {
        let b = Button::builder().child(&widgets::image(name, 16)).has_frame(false).tooltip_text(t(&format!("notes.mark_{name}"))).css_classes(["nt-mark"]).build();
        if view.note().all_marks(|m| mark.is_on(m)) {
            b.add_css_class("on");
        }
        let v = view.clone();
        b.connect_clicked(move |b| {
            v.toggle_mark(mark);
            if v.note().all_marks(|m| mark.is_on(m)) {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
        });
        row.append(&b);
    }
    menu.add(&row);
    let colors = GtkBox::builder().spacing(2).css_classes(["nt-colors"]).build();
    colors.append(&widgets::image("highlight", 16));
    for h in Highlight::ALL {
        let on = now.marks.highlight == Some(h);
        let b = Button::builder().child(&dot(h, on)).has_frame(false).hexpand(true).halign(Align::Center).tooltip_text(t(&format!("notes.color_{}", look::highlight_name(h)))).css_classes(["nt-dot"]).build();
        let (v, pop) = (view.clone(), menu.popover.downgrade());
        b.connect_clicked(move |_| {
            v.toggle_highlight(h);
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
        colors.append(&b);
    }
    menu.add(&colors);
    menu.sep();
    if !view.is_cell() {
        for (style, name) in STYLES {
            let row = GtkBox::builder().spacing(7).build();
            let on = !now.object && now.line.style == style;
            row.append(&Label::builder().label(if on { "✓" } else { "" }).width_request(12).build());
            let mark = match style {
                Style::Bullet => "•  ",
                Style::Dash => "–  ",
                Style::Number => "1.  ",
                _ => "",
            };
            let l = widgets::label(&format!("{mark}{}", t(&format!("notes.style_{name}"))), &format!("nt-style-{name}"));
            row.append(&l);
            let v = view.clone();
            let b = menu.row(&row, move || v.set_style(style));
            b.set_sensitive(!now.object);
        }
        menu.sep();
        let v = view.clone();
        let quote = menu.item(t("notes.style_quote"), "", now.line.quote, move || v.toggle_quote());
        quote.set_sensitive(!now.object);
    }
    // Al cerrarse, a seguir escribiendo.
    let v = view.downgrade();
    menu.popover.connect_closed(move |_| {
        if let Some(v) = v.upgrade() {
            v.grab_focus();
        }
    });
    menu.popup(anchor, None);
}

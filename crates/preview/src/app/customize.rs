//! «Personalizar barra de herramientas…»: la barra de ahora arriba, todas las piezas debajo.
//! Se añade pulsando o arrastrando, se ordena arrastrando y se quita sacándola.

use super::dialogs::Sheet;
use super::toolbar::{name, Toolbar, DEFAULT, ITEMS};
use super::widgets;
use super::window::Win;
use gtk4::prelude::*;
use gtk4::{gdk, Align, Box as GtkBox, Button, Orientation};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NEW: &str = "nueva:";
const OLD: &str = "puesta:";

struct Editor {
    list: RefCell<Vec<String>>,
    row: GtkBox,
    win: Rc<Win>,
    /// Lo que se arrastra cayó en la barra.
    kept: Cell<bool>,
}

fn icon_of(id: &str) -> gtk4::Widget {
    match id {
        "space" | "flexible" => {
            let a = gtk4::DrawingArea::builder().content_width(if id == "space" { 22 } else { 34 }).content_height(20).can_target(false).build();
            let flex = id == "flexible";
            a.set_draw_func(move |a, cr, w, h| {
                let c = a.color();
                let (w, h) = (f64::from(w), f64::from(h));
                cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 0.45);
                malus_de_ui::shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, 5.0);
                cr.set_dash(&[3.0, 2.0], 0.0);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
                if flex {
                    cr.set_dash(&[], 0.0);
                    let y = h / 2.0;
                    for (x, d) in [(7.0, 3.0), (w - 7.0, -3.0)] {
                        cr.move_to(x + d, y - 3.0);
                        cr.line_to(x, y);
                        cr.line_to(x + d, y + 3.0);
                    }
                    cr.move_to(7.0, y);
                    cr.line_to(w - 7.0, y);
                    let _ = cr.stroke();
                }
            });
            a.upcast()
        }
        "scale" => gtk4::Label::builder().label("100 %").can_target(false).build().upcast(),
        "page" => gtk4::Label::builder().label("1").can_target(false).build().upcast(),
        "search" => gtk4::Image::builder().icon_name("system-search-symbolic").pixel_size(16).can_target(false).build().upcast(),
        _ => widgets::image(ITEMS.iter().find(|i| i.0 == id).map_or("document", |i| i.1), 16).upcast(),
    }
}

fn drag_source(b: &Button, payload: String) -> gtk4::DragSource {
    let d = gtk4::DragSource::builder().actions(gdk::DragAction::MOVE).build();
    d.set_content(Some(&gdk::ContentProvider::for_value(&payload.to_value())));
    let w = b.downgrade();
    d.connect_drag_begin(move |s, _| {
        if let Some(w) = w.upgrade() {
            s.set_icon(Some(&gtk4::WidgetPaintable::new(Some(&w))), w.width() / 2, w.height() / 2);
        }
    });
    b.add_controller(d.clone());
    d
}

impl Editor {
    fn fill(self: &Rc<Self>) {
        while let Some(c) = self.row.first_child() {
            self.row.remove(&c);
        }
        for (i, id) in self.list.borrow().iter().enumerate() {
            let b = Button::builder().child(&icon_of(id)).has_frame(false).tooltip_text(name(id)).valign(Align::Center).css_classes(["pv-tool", "pv-cust-item"]).build();
            let d = drag_source(&b, format!("{OLD}{i}"));
            let me = self.clone();
            d.connect_drag_begin(move |_, _| me.kept.set(false));
            let me = self.clone();
            d.connect_drag_end(move |_, _, _| {
                // Fuera de la barra: se quita.
                if !me.kept.get() {
                    me.change(|l| {
                        if i < l.len() {
                            l.remove(i);
                        }
                    });
                }
            });
            self.row.append(&b);
        }
    }

    fn change(self: &Rc<Self>, f: impl FnOnce(&mut Vec<String>)) {
        f(&mut self.list.borrow_mut());
        let l = self.list.borrow().clone();
        self.win.app.set(|s| s.toolbar = if l == DEFAULT { Vec::new() } else { l });
        let windows = self.win.app.windows.borrow().clone();
        windows.iter().for_each(|w| w.tools.rebuild(w));
        // Fuera del gesto que lo ha pedido, que vive en uno de los botones.
        let me = self.clone();
        glib::idle_add_local_once(move || me.fill());
    }

    fn drop(self: &Rc<Self>, what: &str, x: f64) {
        self.kept.set(true);
        let mut at = 0;
        let mut c = self.row.first_child();
        while let Some(w) = c {
            if w.compute_bounds(&self.row).is_some_and(|b| f64::from(b.x() + b.width() / 2.0) < x) {
                at += 1;
            }
            c = w.next_sibling();
        }
        if let Some(id) = what.strip_prefix(NEW) {
            let id = id.to_string();
            self.change(|l| {
                let repeats = matches!(id.as_str(), "space" | "flexible");
                if let Some(i) = l.iter().position(|x| *x == id).filter(|_| !repeats) {
                    l.remove(i);
                    if i < at {
                        at -= 1;
                    }
                }
                l.insert(at.min(l.len()), id);
            });
        } else if let Some(i) = what.strip_prefix(OLD).and_then(|i| i.parse::<usize>().ok()) {
            self.change(|l| {
                if i < l.len() {
                    let id = l.remove(i);
                    l.insert(if i < at { at - 1 } else { at }.min(l.len()), id);
                }
            });
        }
    }
}

pub fn show(win: &Rc<Win>) {
    if !win.tools.root.is_visible() {
        win.run("toolbar");
    }
    let s = Sheet::new(Some(win), &win.app, t("preview.customize_title"), t("preview.customize_body"), 640);
    let row = GtkBox::builder().spacing(2).halign(Align::Center).height_request(41).css_classes(["pv-cust-bar"]).build();
    let ed = Rc::new(Editor { list: RefCell::new(Toolbar::chosen(win)), row: row.clone(), win: win.clone(), kept: Cell::new(false) });
    ed.fill();
    let card = malus_de_ui::surface::card(&row, 12.0, 0.05, 0.0);
    let target = gtk4::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
    let me = ed.clone();
    let r = row.downgrade();
    target.connect_drop(move |t, v, x, y| {
        let (Ok(s), Some(r)) = (v.get::<String>(), r.upgrade()) else { return false };
        let at = t.widget().and_then(|w| w.compute_point(&r, &gtk4::graphene::Point::new(x as f32, y as f32))).map_or(x, |p| f64::from(p.x()));
        me.drop(&s, at);
        true
    });
    card.add_controller(target);
    s.body.append(&card);

    let grid = gtk4::FlowBox::builder().selection_mode(gtk4::SelectionMode::None).min_children_per_line(6).max_children_per_line(6).homogeneous(true).row_spacing(4).build();
    for (id, _) in ITEMS {
        let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(4).build();
        let holder = GtkBox::builder().halign(Align::Center).valign(Align::End).height_request(22).build();
        holder.append(&icon_of(id));
        col.append(&holder);
        col.append(&gtk4::Label::builder().label(name(id)).wrap(true).justify(gtk4::Justification::Center).lines(2).ellipsize(gtk4::pango::EllipsizeMode::End).max_width_chars(12).css_classes(["pv-cust-name"]).build());
        let b = Button::builder().child(&col).has_frame(false).css_classes(["pv-cust-cell"]).build();
        malus_de_ui::button::style(&b, malus_de_ui::button::Look::Icon, 4, 6);
        drag_source(&b, format!("{NEW}{id}"));
        let me = ed.clone();
        b.connect_clicked(move |_| {
            me.change(|l| {
                let repeats = matches!(id, "space" | "flexible");
                match l.iter().position(|x| x == id).filter(|_| !repeats) {
                    Some(i) => drop(l.remove(i)),
                    None => l.push(id.into()),
                }
            });
        });
        grid.insert(&b, -1);
    }
    s.body.append(&grid);
    let me = ed;
    s.button(t("preview.toolbar_default"), Pill::Soft, move || {
        me.change(|l| *l = DEFAULT.iter().map(|s| s.to_string()).collect());
        false
    });
    let b = s.button(t("common.ok"), Pill::Accent, || true);
    s.open(Some(win), &b);
}

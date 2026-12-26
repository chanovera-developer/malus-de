//! Escribir dentro del lienzo: texto de una anotación o campo de un formulario.

use super::{Canvas, Event};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, gsk};
use malus_de_common::i18n::t;
use preview_core::annot::{Align, Font, Kind};
use preview_core::document::Source;
use preview_core::geom::Rect;
use preview_core::poppler::{Field, FieldKind, FieldValue};

#[derive(Debug, Clone)]
enum Target {
    Annot(u64, u64),
    Field { page: u64, source: u64, field: Field },
}

pub struct Editor {
    pub widget: gtk4::Widget,
    target: Target,
    css: gtk4::CssProvider,
    /// Lo que había al empezar.
    before: String,
    /// La anotación acaba de nacer: vacía, se quita.
    fresh: bool,
}

impl Editor {
    pub fn annot(&self) -> Option<u64> {
        if let Target::Annot(_, a) = self.target { Some(a) } else { None }
    }

    fn text(&self) -> String {
        if let Some(v) = self.widget.downcast_ref::<gtk4::TextView>() {
            let b = v.buffer();
            return b.text(&b.start_iter(), &b.end_iter(), false).to_string();
        }
        self.widget.downcast_ref::<gtk4::Text>().map(|e| e.text().to_string()).unwrap_or_default()
    }
}

fn text_view(text: &str, align: Align) -> gtk4::TextView {
    let v = gtk4::TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .accepts_tab(false)
        .css_classes(["pv-editor"])
        .justification(match align {
            Align::Left => gtk4::Justification::Left,
            Align::Center => gtk4::Justification::Center,
            Align::Right => gtk4::Justification::Right,
            Align::Justify => gtk4::Justification::Fill,
        })
        .build();
    v.buffer().set_text(text);
    v
}

impl Canvas {
    pub fn is_editing(&self) -> bool {
        self.imp().editor.borrow().is_some()
    }

    /// Escribe en el texto de una anotación. `fresh`: recién creada.
    pub fn edit_annot(&self, id: u64, fresh: bool) {
        self.commit_editor();
        let found = self.with_doc(|d| d.pages.iter().find_map(|p| Some((p.id, p.annot(id)?.clone())))).flatten();
        let Some((page, a)) = found.filter(|(_, a)| a.has_text()) else { return };
        let align = if a.kind == Kind::Text { a.style.font.align } else { Align::Center };
        let v = text_view(&a.text, align);
        let c = self.downgrade();
        v.buffer().connect_changed(move |_| {
            if let Some(c) = c.upgrade() {
                c.typed();
            }
        });
        self.start_editor(v.upcast(), Target::Annot(page, id), a.text, fresh);
        self.typed();
    }

    /// Pone el foco en un campo de texto o cambia una casilla.
    pub(super) fn use_field(&self, page: u64, f: &Field, x: f64, y: f64) {
        let Some(source) = self.page_arc(page).and_then(|p| if let Source::Pdf(s, _) = &p.source { Some(s.id) } else { None }) else { return };
        let now = self.with_doc(|d| d.values.get(&(source, f.id)).cloned()).flatten().unwrap_or_else(|| f.value.clone());
        match (&f.kind, now) {
            (FieldKind::Text { multiline, password, max_len }, FieldValue::Text(text)) => {
                self.commit_editor();
                let w: gtk4::Widget = if *multiline {
                    text_view(&text, Align::Left).upcast()
                } else {
                    let e = gtk4::Text::builder().text(&text).visibility(!password).max_length(*max_len as i32).css_classes(["pv-editor"]).build();
                    let c = self.downgrade();
                    e.connect_activate(move |_| {
                        if let Some(c) = c.upgrade() {
                            c.next_field(true);
                        }
                    });
                    e.upcast()
                };
                self.start_editor(w, Target::Field { page, source, field: f.clone() }, text, false);
            }
            (FieldKind::Check, FieldValue::State(on)) => self.set_field(page, source, f, FieldValue::State(!on)),
            (FieldKind::Radio, FieldValue::State(_)) => self.set_field(page, source, f, FieldValue::State(true)),
            (FieldKind::Choice(items), FieldValue::Selected(sel)) => {
                let pop = malus_de_ui::bubble::Bubble::menu();
                let list = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
                for (i, name) in items.iter().enumerate() {
                    let row = malus_de_ui::button::check_row(name, sel == Some(i));
                    let (c, p, f) = (self.downgrade(), pop.popover.clone(), f.clone());
                    row.connect_clicked(move |_| {
                        p.popdown();
                        if let Some(c) = c.upgrade() {
                            c.set_field(page, source, &f, FieldValue::Selected(Some(i)));
                        }
                    });
                    list.append(&row);
                }
                let scroll = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(320).child(&list).build();
                pop.body.append(&scroll);
                pop.popover.set_parent(self);
                pop.popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                pop.popover.connect_closed(|p| {
                    let p = p.clone();
                    glib::idle_add_local_once(move || p.unparent());
                });
                pop.popover.popup();
            }
            _ => {}
        }
    }

    fn set_field(&self, page: u64, source: u64, f: &Field, v: FieldValue) {
        // Elegir uno de un grupo apaga los demás.
        let rest: Vec<i32> = match (&f.kind, self.info(page)) {
            (FieldKind::Radio, Some(i)) => i.fields.iter().filter(|o| o.kind == FieldKind::Radio && o.name == f.name && o.id != f.id).map(|o| o.id).collect(),
            _ => Vec::new(),
        };
        self.edit(t("preview.undo_form"), |d| {
            for id in rest {
                d.values.insert((source, id), FieldValue::State(false));
            }
            d.values.insert((source, f.id), v);
        });
    }

    /// Campos del documento que se pueden escribir, con lo que llevan ahora. Solo los de las
    /// páginas ya leídas.
    pub fn text_fields(&self) -> Vec<(u64, u64, Field)> {
        let pages = self.with_doc(|d| d.pages.clone()).unwrap_or_default();
        let mut out = Vec::new();
        for p in pages {
            let Source::Pdf(s, _) = &p.source else { continue };
            let Some(info) = self.info(p.id) else { continue };
            out.extend(info.fields.iter().filter(|f| !f.read_only && matches!(f.kind, FieldKind::Text { .. })).map(|f| (p.id, s.id, f.clone())));
        }
        out
    }

    pub fn next_field(&self, forward: bool) {
        let here = match self.imp().editor.borrow().as_ref().map(|e| e.target.clone()) {
            Some(Target::Field { page, field, .. }) => Some((page, field.id)),
            _ => None,
        };
        self.commit_editor();
        let all = self.text_fields();
        let at = here.and_then(|(p, f)| all.iter().position(|x| x.0 == p && x.2.id == f));
        let next = match at {
            Some(i) if forward => i + 1,
            Some(i) => i.wrapping_sub(1),
            None => 0,
        };
        if let Some((page, _, f)) = all.get(next) {
            if let Some(i) = self.with_doc(|d| d.index_of(*page)).flatten() {
                self.reveal(i, f.area);
            }
            self.use_field(*page, f, 0.0, 0.0);
        }
    }

    fn start_editor(&self, widget: gtk4::Widget, target: Target, before: String, fresh: bool) {
        let css = gtk4::CssProvider::new();
        gtk4::style_context_add_provider_for_display(&self.display(), &css, gtk4::STYLE_PROVIDER_PRIORITY_USER + 6);
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let c = self.downgrade();
        let field = matches!(target, Target::Field { .. });
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(c) = c.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Escape => {
                    c.commit_editor();
                    c.grab_focus();
                }
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab if field => c.next_field(key == gdk::Key::Tab),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        widget.add_controller(keys);
        let focus = gtk4::EventControllerFocus::new();
        let c = self.downgrade();
        focus.connect_leave(move |_| {
            let c = c.clone();
            // Al salir de verdad (no por abrir el menú contextual del propio campo).
            glib::idle_add_local_once(move || {
                let Some(c) = c.upgrade() else { return };
                let inside = c.root().and_then(|r| r.focus()).is_some_and(|f| c.imp().editor.borrow().as_ref().is_some_and(|e| f == e.widget || f.is_ancestor(&e.widget)));
                if !inside {
                    c.commit_editor();
                }
            });
        });
        widget.add_controller(focus);
        widget.set_parent(self);
        *self.imp().editor.borrow_mut() = Some(Editor { widget: widget.clone(), target, css, before, fresh });
        self.place_editor();
        widget.grab_focus();
        if let Some(v) = widget.downcast_ref::<gtk4::TextView>() {
            let b = v.buffer();
            b.select_range(&b.start_iter(), &b.end_iter());
        }
        self.queue_draw();
    }

    /// Lo escrito pasa a la anotación en el acto; el cuadro crece con el texto.
    fn typed(&self) {
        let Some((page, id, text)) = self.imp().editor.borrow().as_ref().and_then(|e| if let Target::Annot(p, a) = e.target { Some((p, a, e.text())) } else { None }) else { return };
        self.with_doc_mut(|d| {
            if let Some(a) = d.page_mut(page).and_then(|p| p.annots.iter_mut().find(|a| a.id == id)) {
                a.text = text;
                if a.kind == Kind::Text {
                    a.rect.h = a.text_height().max(a.style.font.size * 1.5);
                }
            }
        });
        self.place_editor();
        self.queue_draw();
    }

    pub(super) fn place_editor(&self) {
        let editor = self.imp().editor.borrow();
        let Some(e) = editor.as_ref() else { return };
        let (page, area, font, center) = match &e.target {
            Target::Annot(page, id) => {
                let Some(a) = self.page_arc(*page).and_then(|p| p.annot(*id).cloned()) else { return };
                (*page, a.text_rect(), a.style.font.clone(), a.kind != Kind::Text)
            }
            Target::Field { page, field, .. } => {
                let single = matches!(field.kind, FieldKind::Text { multiline: false, .. });
                let size = if field.font_size > 1.0 { field.font_size } else if single { (field.area.h * 0.62).clamp(6.0, 14.0) } else { 11.0 };
                (*page, Rect::new(field.area.x + 2.0, field.area.y, field.area.w - 4.0, field.area.h), Font { family: "Helvetica, Nimbus Sans, Inter".into(), size, ..Font::default() }, single)
            }
        };
        let (Some(v), Some(unit)) = (self.to_view(page, area), self.to_view(page, Rect::new(0.0, 0.0, 1.0, 1.0)).map(|r| r.w)) else { return };
        let c = font.color;
        let field_bg = if matches!(e.target, Target::Field { .. }) { "#eef4ff" } else { "transparent" };
        let sel = malus_de_ui::tokens::accent();
        e.css.load_from_string(&format!(
            ".pv-editor, .pv-editor text {{ background: {field_bg}; color: rgba({},{},{},{}); caret-color: {}; font-family: {}; font-size: {}px; font-weight: {}; font-style: {}; {} padding: 0; margin: 0; min-height: 0; min-width: 0; border: none; box-shadow: none; outline: none; }} .pv-editor selection, .pv-editor text selection {{ background: rgba({},{},{},0.35); color: inherit; }}",
            (c.0 * 255.0) as u8,
            (c.1 * 255.0) as u8,
            (c.2 * 255.0) as u8,
            c.3,
            if c.0 + c.1 + c.2 > 2.2 { "#0a84ff" } else { "currentColor" },
            font.family.split(',').map(|f| format!("\"{}\"", f.trim().replace('"', ""))).collect::<Vec<_>>().join(","),
            (font.size * unit).max(1.0),
            if font.bold { 700 } else { 400 },
            if font.italic { "italic" } else { "normal" },
            if font.underline { "text-decoration: underline;" } else { "" },
            (sel.r * 255.0) as u8,
            (sel.g * 255.0) as u8,
            (sel.b * 255.0) as u8,
        ));
        let w = v.w.ceil().max(8.0) as i32;
        let min_w = e.widget.measure(gtk4::Orientation::Horizontal, -1).0;
        let w = w.max(min_w);
        let (min, nat, ..) = e.widget.measure(gtk4::Orientation::Vertical, w);
        let (y, h) = if center {
            let h = nat.max(min);
            (v.y + ((v.h - f64::from(h)) / 2.0).max(0.0), h)
        } else {
            (v.y, (v.h.ceil() as i32).max(nat).max(min))
        };
        let at = gsk::Transform::new().translate(&gtk4::graphene::Point::new(v.x as f32, y as f32));
        e.widget.allocate(w, h, -1, Some(at));
    }

    /// Termina de escribir y guarda.
    pub fn commit_editor(&self) {
        let Some(e) = self.imp().editor.borrow_mut().take() else { return };
        let text = e.text();
        e.widget.unparent();
        gtk4::style_context_remove_provider_for_display(&self.display(), &e.css);
        match e.target {
            Target::Annot(page, id) => {
                let drop_it = e.fresh && text.trim().is_empty() && self.page_arc(page).and_then(|p| p.annot(id).map(|a| a.kind)) == Some(Kind::Text);
                if drop_it {
                    // No llegó a escribirse nada: como si no se hubiera añadido.
                    self.with_doc_mut(|d| d.cancel_checkpoint());
                    self.st().annot_sel.retain(|a| *a != id);
                    self.edited();
                    self.emit(Event::Selection);
                } else if text != e.before {
                    let set = |d: &mut preview_core::document::Document, text: &str| {
                        if let Some(a) = d.page_mut(page).and_then(|p| p.annots.iter_mut().find(|a| a.id == id)) {
                            a.text = text.into();
                            if a.kind == Kind::Text {
                                a.rect.h = a.text_height().max(a.style.font.size * 1.5);
                            }
                            a.modified = preview_core::annot::now();
                        }
                    };
                    self.with_doc_mut(|d| {
                        // El paso atrás vuelve al texto de antes; en uno nuevo, vale el de crearlo.
                        if !e.fresh {
                            set(d, &e.before);
                            d.checkpoint(t("preview.undo_text"));
                        }
                        set(d, &text);
                        d.touch();
                    });
                    self.edited();
                }
            }
            Target::Field { page, source, field } => {
                if text != e.before {
                    self.set_field(page, source, &field, FieldValue::Text(text));
                }
            }
        }
        self.queue_draw();
    }
}

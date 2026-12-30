//! Vista de galería (`⌘2`): tarjetas con vista previa de texto, imagen o dibujo (Fase 6, ADR 0029).

use super::{draw, media, rows, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, DrawingArea, FlowBox, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::i18n::t;
use malus_de_ui::tokens::Rgba;
use notes_core::doc::{Block, Kind};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub struct Gallery {
    ui: Weak<Ui>,
    root: ScrolledWindow,
    body: GtkBox,
}

impl Gallery {
    pub fn new(ui: &Weak<Ui>) -> Rc<Self> {
        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(14)
            .margin_top(62)
            .margin_bottom(20)
            .margin_start(18)
            .margin_end(18)
            .build();
        let root = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).hexpand(true).child(&body).build();
        Rc::new(Self { ui: ui.clone(), root, body })
    }

    pub fn widget(&self) -> &ScrolledWindow {
        &self.root
    }

    pub fn refresh(&self) {
        while let Some(c) = self.body.first_child() {
            self.body.remove(&c);
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let (items, _) = ui.list_data();
        if items.is_empty() {
            let empty = widgets::label(t("notes.none"), "nt-none");
            empty.set_halign(Align::Center);
            empty.set_valign(Align::Center);
            empty.set_vexpand(true);
            self.body.append(&empty);
            return;
        }
        let mut grid: Option<FlowBox> = None;
        for row in items {
            match row {
                rows::ListRow::Heading(name) => {
                    self.body.append(&widgets::label(&name, "nt-group"));
                    let fb = new_grid();
                    self.body.append(&fb);
                    grid = Some(fb);
                }
                rows::ListRow::Note { id, title, time, summary, locked, .. } => {
                    let fb = grid.get_or_insert_with(|| {
                        let fb = new_grid();
                        self.body.append(&fb);
                        fb
                    });
                    fb.insert(&self.card(&ui, &id, &title, &time, &summary, locked), -1);
                }
            }
        }
    }

    fn card(&self, ui: &Ui, id: &str, title: &str, time: &str, summary: &str, locked: bool) -> GtkBox {
        let card = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).width_request(196).css_classes(["nt-gallery-card"]).build();
        let preview = DrawingArea::builder().content_width(196).content_height(132).build();
        let surface: Rc<RefCell<Option<gtk4::cairo::ImageSurface>>> = Rc::default();
        let snippet = if locked { String::new() } else { summary.to_string() };

        if !locked {
            let store = ui.store.borrow();
            if let Some(note) = store.note(id) {
                let first_media = note.blocks().iter().find_map(|b| match b {
                    Block::Attachment(a) if matches!(a.kind(), Kind::Image | Kind::Video) => {
                        Some((store.file(id, &a.file)?, a.kind() == Kind::Video, false))
                    }
                    Block::Drawing(d) => Some((store.file(id, &d.file())?, false, true)),
                    _ => None,
                });
                if let Some((path, video, drawing)) = first_media.filter(|(p, ..)| p.exists()) {
                    let s = surface.clone();
                    let da = preview.downgrade();
                    gtk4::glib::spawn_future_local(async move {
                        let res = gtk4::gio::spawn_blocking(move || {
                            if drawing {
                                notes_core::ink::load(&path).ok().map(ThumbData::Canvas)
                            } else if video {
                                media::Pixels::frame(&path, 380).map(ThumbData::Pixels)
                            } else {
                                media::Pixels::load(&path, 380).map(ThumbData::Pixels)
                            }
                        })
                        .await;
                        if let (Ok(Some(td)), Some(da)) = (res, da.upgrade()) {
                            *s.borrow_mut() = match td {
                                ThumbData::Pixels(p) => p.surface(),
                                ThumbData::Canvas(c) => draw::render_thumb(&c, 392, 264),
                            };
                            da.queue_draw();
                        }
                    });
                }
            }
        }

        let s = surface.clone();
        let t_draw = title.to_string();
        let s_draw = snippet;
        preview.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let c = area.color();
            let fg = |a: f64| Rgba::new(c.red().into(), c.green().into(), c.blue().into(), a);
            if let Some(img) = s.borrow().as_ref() {
                media::cover(cr, img, w, h, 12.0);
            } else {
                malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 12.0);
                malus_de_ui::shape::fill(cr, fg(0.055));
                if !locked {
                    let layout = pangocairo::functions::create_layout(cr);
                    let mut font = gtk4::pango::FontDescription::from_string("Inter 10");
                    layout.set_font_description(Some(&font));
                    layout.set_width(((w - 24.0) * f64::from(gtk4::pango::SCALE)) as i32);
                    layout.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    layout.set_height(-5);
                    layout.set_text(&format!("{t_draw}\n{s_draw}"));
                    cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.72);
                    cr.move_to(12.0, 12.0);
                    pangocairo::functions::show_layout(cr, &layout);
                    let _ = &mut font;
                }
            }
            malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, 12.0, fg(0.14));
        });

        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&preview));
        if locked {
            let ic = widgets::image("locked", 28);
            ic.set_halign(Align::Center);
            ic.set_valign(Align::Center);
            ic.add_css_class("nt-dim");
            overlay.add_overlay(&ic);
        }
        card.append(&overlay);
        let ttl = widgets::line(title, "nt-note-title");
        ttl.set_halign(Align::Center);
        let tm = widgets::line(time, "nt-note-summary");
        tm.set_halign(Align::Center);
        card.append(&ttl);
        card.append(&tm);

        let click = gtk4::GestureClick::builder().button(gtk4::gdk::BUTTON_PRIMARY).build();
        let (u, nid) = (self.ui.clone(), id.to_string());
        click.connect_released(move |_, n, _, _| {
            if let Some(ui) = u.upgrade() {
                ui.open_note(Some(&nid));
                if n == 2 {
                    ui.set_gallery(false);
                    ui.shell.view.grab_focus();
                }
            }
        });
        card.add_controller(click);

        let (u, nid) = (self.ui.clone(), id.to_string());
        widgets::on_context(&card, move |x, y| {
            if let Some(ui) = u.upgrade() {
                ui.row_menu(&nid, &ui.shell.editor, (x, y));
            }
        });

        card
    }
}

enum ThumbData {
    Pixels(media::Pixels),
    Canvas(notes_core::ink::Canvas),
}

fn new_grid() -> FlowBox {
    FlowBox::builder()
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(5)
        .column_spacing(16)
        .row_spacing(16)
        .selection_mode(gtk4::SelectionMode::None)
        .valign(Align::Start)
        .build()
}

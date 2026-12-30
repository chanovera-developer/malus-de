//! Explorador de archivos adjuntos (`⌘3`): imágenes, videos, audio, documentos y dibujos.

use super::{media, rows, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, FlowBox, Orientation, PolicyType, ScrolledWindow};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use malus_de_ui::tokens::Rgba;
use notes_core::doc::{Attachment, Block, Kind};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    All,
    Images,
    Videos,
    Audio,
    Documents,
    Drawings,
}

impl Tab {
    const ALL: [Self; 6] = [Self::All, Self::Images, Self::Videos, Self::Audio, Self::Documents, Self::Drawings];

    fn label(self) -> &'static str {
        match self {
            Self::All => t("notes.attachments_all"),
            Self::Images => t("notes.files_images"),
            Self::Videos => t("notes.files_videos"),
            Self::Audio => t("notes.files_audio"),
            Self::Documents => t("notes.files_documents"),
            Self::Drawings => t("notes.files_drawings"),
        }
    }
}

#[derive(Clone)]
enum Entry {
    File { note_id: String, note_title: String, attachment: Attachment, path: Option<PathBuf> },
    Drawing { note_id: String, note_title: String, path: Option<PathBuf> },
}

impl Entry {
    fn matches(&self, tab: Tab) -> bool {
        match (self, tab) {
            (_, Tab::All) => true,
            (Self::Drawing { .. }, Tab::Drawings) => true,
            (Self::File { attachment, .. }, Tab::Images) => attachment.kind() == Kind::Image,
            (Self::File { attachment, .. }, Tab::Videos) => attachment.kind() == Kind::Video,
            (Self::File { attachment, .. }, Tab::Audio) => attachment.kind() == Kind::Audio,
            (Self::File { attachment, .. }, Tab::Documents) => attachment.kind() == Kind::Document,
            _ => false,
        }
    }
}

pub struct Browser {
    me: Weak<Browser>,
    ui: Weak<Ui>,
    root: GtkBox,
    tabs: Vec<(Tab, Button)>,
    grid: FlowBox,
    empty: gtk4::Label,
    active: Cell<Tab>,
}

impl Browser {
    pub fn new(ui: &Weak<Ui>) -> Rc<Self> {
        let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).margin_top(62).margin_start(18).margin_end(18).margin_bottom(16).build();

        let top = GtkBox::builder().spacing(8).valign(Align::Center).build();
        let (back_pill, back_btn) = malus_de_ui::button::pill(t("notes.attachments_back"), Pill::Soft);
        top.append(&back_pill);

        let bar = GtkBox::builder().spacing(4).hexpand(true).halign(Align::Center).build();
        let mut tabs = Vec::new();
        for tab in Tab::ALL {
            let b = Button::builder().label(tab.label()).has_frame(false).css_classes(["nt-tab"]).build();
            b.set_focus_on_click(false);
            bar.append(&b);
            tabs.push((tab, b));
        }
        top.append(&bar);
        root.append(&top);

        let grid = FlowBox::builder()
            .homogeneous(true)
            .min_children_per_line(2)
            .max_children_per_line(6)
            .column_spacing(14)
            .row_spacing(14)
            .selection_mode(gtk4::SelectionMode::None)
            .valign(Align::Start)
            .build();
        let empty = widgets::label(t("notes.attachments_empty"), "nt-none");
        empty.set_halign(Align::Center);
        empty.set_valign(Align::Center);
        empty.set_vexpand(true);

        let body = GtkBox::builder().orientation(Orientation::Vertical).vexpand(true).build();
        body.append(&grid);
        body.append(&empty);

        let scroll = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).vexpand(true).child(&body).build();
        root.append(&scroll);

        let browser = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ui: ui.clone(),
            root,
            tabs,
            grid,
            empty,
            active: Cell::new(Tab::All),
        });
        let u = ui.clone();
        back_btn.connect_clicked(move |_| {
            if let Some(ui) = u.upgrade() {
                ui.set_browser(false);
            }
        });
        for &(tab, ref btn) in &browser.tabs {
            let me = browser.me.clone();
            btn.connect_clicked(move |_| {
                if let Some(b) = me.upgrade() {
                    b.active.set(tab);
                    b.refresh();
                }
            });
        }
        browser
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn refresh(&self) {
        let active = self.active.get();
        for (tab, btn) in &self.tabs {
            if *tab == active {
                btn.add_css_class("on");
            } else {
                btn.remove_css_class("on");
            }
        }
        while let Some(child) = self.grid.first_child() {
            self.grid.remove(&child);
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let entries = collect(&ui);
        let visible: Vec<Entry> = entries.into_iter().filter(|e| e.matches(active)).collect();
        self.empty.set_visible(visible.is_empty());
        self.grid.set_visible(!visible.is_empty());
        for entry in visible {
            self.grid.insert(&self.card(entry), -1);
        }
    }

    fn card(&self, entry: Entry) -> GtkBox {
        let card = GtkBox::builder().orientation(Orientation::Vertical).spacing(5).width_request(152).css_classes(["nt-attach-card"]).build();
        let preview = DrawingArea::builder().content_width(152).content_height(106).build();
        let surface: Rc<RefCell<Option<gtk4::cairo::ImageSurface>>> = Rc::default();

        let (title, sub, note_id, open_path) = match &entry {
            Entry::File { note_id, note_title, attachment, path } => {
                if let Some(p) = path.clone() {
                    let kind = attachment.kind();
                    if matches!(kind, Kind::Image | Kind::Video) {
                        let s = surface.clone();
                        let area = preview.downgrade();
                        gtk4::glib::spawn_future_local(async move {
                            let res = gtk4::gio::spawn_blocking(move || {
                                if kind == Kind::Video { media::Pixels::frame(&p, 320) } else { media::Pixels::load(&p, 320) }
                            })
                            .await;
                            if let (Ok(Some(px)), Some(area)) = (res, area.upgrade()) {
                                *s.borrow_mut() = px.surface();
                                area.queue_draw();
                            }
                        });
                    }
                }
                (attachment.name.clone(), note_title.clone(), note_id.clone(), path.clone())
            }
            Entry::Drawing { note_id, note_title, path, .. } => {
                if let Some(p) = path.clone() {
                    let s = surface.clone();
                    let area = preview.downgrade();
                    gtk4::glib::spawn_future_local(async move {
                        let res = gtk4::gio::spawn_blocking(move || notes_core::ink::load(&p).ok()).await;
                        if let (Ok(Some(canvas)), Some(area)) = (res, area.upgrade()) {
                            *s.borrow_mut() = super::draw::render_thumb(&canvas, 304, 212);
                            area.queue_draw();
                        }
                    });
                }
                (t("notes.handwritten").to_string(), note_title.clone(), note_id.clone(), None)
            }
        };

        let icon_name = match &entry {
            Entry::Drawing { .. } => "draw",
            Entry::File { attachment, .. } => match attachment.kind() {
                Kind::Image => "image",
                Kind::Video => "play",
                Kind::Audio => "record",
                Kind::Document => "file",
            },
        };
        let s = surface.clone();
        preview.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let c = area.color();
            let fg = |a: f64| Rgba::new(c.red().into(), c.green().into(), c.blue().into(), a);
            if let Some(img) = s.borrow().as_ref() {
                media::cover(cr, img, w, h, 10.0);
            } else {
                malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, 10.0);
                malus_de_ui::shape::fill(cr, fg(0.06));
            }
            malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, 10.0, fg(0.12));
        });

        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&preview));
        if matches!(&entry, Entry::File { attachment, .. } if matches!(attachment.kind(), Kind::Document | Kind::Audio)) {
            let ic = widgets::image(icon_name, 30);
            ic.set_halign(Align::Center);
            ic.set_valign(Align::Center);
            ic.add_css_class("nt-dim");
            overlay.add_overlay(&ic);
        }
        card.append(&overlay);
        card.append(&widgets::line(&title, "nt-note-title"));
        card.append(&widgets::line(&sub, "nt-note-summary"));

        let click = gtk4::GestureClick::builder().button(gtk4::gdk::BUTTON_PRIMARY).build();
        let (u, nid, op) = (self.ui.clone(), note_id.clone(), open_path.clone());
        click.connect_released(move |_, n, _, _| {
            if n == 2 {
                if let Some(path) = &op {
                    let win = u.upgrade().map(|ui| ui.shell.window.clone().upcast::<gtk4::Window>());
                    gtk4::FileLauncher::new(Some(&gtk4::gio::File::for_path(path))).launch(win.as_ref(), gtk4::gio::Cancellable::NONE, |_| {});
                } else if let Some(ui) = u.upgrade() {
                    ui.set_browser(false);
                    ui.reveal(&nid);
                }
            }
        });
        card.add_controller(click);

        let (u, nid, op) = (self.ui.clone(), note_id, open_path);
        widgets::on_context(&card, move |x, y| {
            let Some(ui) = u.upgrade() else { return };
            let m = widgets::Menu::new();
            if let Some(path) = op.clone() {
                let win = ui.shell.window.clone().upcast::<gtk4::Window>();
                m.item(t("notes.file_open"), "", false, move || {
                    gtk4::FileLauncher::new(Some(&gtk4::gio::File::for_path(&path))).launch(Some(&win), gtk4::gio::Cancellable::NONE, |_| {});
                });
            }
            let (u2, nid2) = (u.clone(), nid.clone());
            m.item(t("notes.attachments_show_in_note"), "", false, move || {
                if let Some(ui) = u2.upgrade() {
                    ui.set_browser(false);
                    ui.reveal(&nid2);
                }
            });
            m.popup(&ui.shell.editor, Some((x, y)));
        });

        card
    }
}

fn collect(ui: &Ui) -> Vec<Entry> {
    let store = ui.store.borrow();
    let mut notes: Vec<_> = store.notes().filter(|n| n.deleted.is_none() && !n.locked).collect();
    notes.sort_by_key(|n| std::cmp::Reverse(n.modified));
    let mut out = Vec::new();
    for note in notes {
        let title = rows::title_of(note);
        for block in note.blocks() {
            match block {
                Block::Attachment(a) => {
                    let path = store.file(&note.id, &a.file).filter(|p| p.exists());
                    out.push(Entry::File { note_id: note.id.clone(), note_title: title.clone(), attachment: a.clone(), path });
                }
                Block::Drawing(d) => {
                    let file = d.file();
                    let path = store.file(&note.id, &file).filter(|p| p.exists());
                    out.push(Entry::Drawing { note_id: note.id.clone(), note_title: title.clone(), path });
                }
                _ => {}
            }
        }
    }
    out
}

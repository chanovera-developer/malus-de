//! Buscar y reemplazar dentro de la nota abierta (`⌘F`, `⇧⌘F`, `⌘G`, `⇧⌘G`).

use super::{widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, CheckButton, Entry, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const TAG_ALL: &str = "nt-find-all";
const TAG_CUR: &str = "nt-find-cur";

pub struct FindBar {
    me: Weak<FindBar>,
    ui: Weak<Ui>,
    root: GtkBox,
    find_entry: Entry,
    replace_entry: Entry,
    replace_row: GtkBox,
    replace_check: CheckButton,
    count: Label,
    prev_btn: Button,
    next_btn: Button,
    replace_one_btn: Button,
    replace_all_btn: Button,
    matches: RefCell<Vec<(usize, usize)>>,
    index: Cell<usize>,
    open: Cell<bool>,
}

impl FindBar {
    pub fn new(ui: &Weak<Ui>) -> Rc<Self> {
        let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).visible(false).css_classes(["nt-find-bar"]).build();

        let top = GtkBox::builder().spacing(6).valign(Align::Center).build();
        let find_entry = Entry::builder().placeholder_text(t("notes.find_placeholder")).hexpand(true).css_classes(["nt-entry"]).build();
        let find_shell = malus_de_ui::glass::input_shell(&find_entry, 30, None);
        find_shell.set_hexpand(true);
        top.append(&find_shell);

        let count = widgets::label("", "nt-dim");
        count.set_margin_start(4);
        count.set_margin_end(4);
        top.append(&count);

        let prev_btn = widgets::tool("previous", t("notes.menu_find_previous"), None);
        let next_btn = widgets::tool("next", t("notes.menu_find_next"), None);
        top.append(&widgets::capsule(&[&prev_btn, &next_btn]));

        // Orden exacto de macOS (`notas.mov` 09:47): [Buscar] [< >] [OK] [☐ Reemplazar].
        let (done_pill, done_btn) = malus_de_ui::button::pill(t("notes.find_done"), Pill::Soft);
        top.append(&done_pill);

        let replace_check = CheckButton::with_label(t("notes.find_replace_toggle"));
        replace_check.add_css_class("nt-check");
        replace_check.set_valign(Align::Center);
        top.append(&replace_check);
        root.append(&top);

        let replace_row = GtkBox::builder().spacing(6).valign(Align::Center).visible(false).build();
        let replace_entry = Entry::builder().placeholder_text(t("notes.replace_placeholder")).hexpand(true).css_classes(["nt-entry"]).build();
        let rep_shell = malus_de_ui::glass::input_shell(&replace_entry, 30, None);
        rep_shell.set_hexpand(true);
        replace_row.append(&rep_shell);
        let (r1_pill, replace_one_btn) = malus_de_ui::button::pill(t("notes.find_replace_one"), Pill::Soft);
        let (ra_pill, replace_all_btn) = malus_de_ui::button::pill(t("notes.find_replace_all"), Pill::Soft);
        replace_row.append(&r1_pill);
        replace_row.append(&ra_pill);
        root.append(&replace_row);

        let bar = Rc::new_cyclic(|me| Self {
            me: me.clone(),
            ui: ui.clone(),
            root,
            find_entry,
            replace_entry,
            replace_row,
            replace_check,
            count,
            prev_btn,
            next_btn,
            replace_one_btn,
            replace_all_btn,
            matches: RefCell::default(),
            index: Cell::new(0),
            open: Cell::new(false),
        });
        bar.wire(&done_btn);
        bar
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    fn wire(self: &Rc<Self>, done: &Button) {
        let me = self.me.clone();
        self.find_entry.connect_changed(move |_| {
            if let Some(b) = me.upgrade() {
                b.index.set(0);
                b.refresh();
            }
        });
        let me = self.me.clone();
        self.find_entry.connect_activate(move |_| {
            if let Some(b) = me.upgrade() {
                b.step(true);
            }
        });
        let me = self.me.clone();
        self.replace_entry.connect_activate(move |_| {
            if let Some(b) = me.upgrade() {
                b.replace_one();
            }
        });
        let me = self.me.clone();
        self.prev_btn.connect_clicked(move |_| {
            if let Some(b) = me.upgrade() {
                b.step(false);
            }
        });
        let me = self.me.clone();
        self.next_btn.connect_clicked(move |_| {
            if let Some(b) = me.upgrade() {
                b.step(true);
            }
        });
        let me = self.me.clone();
        self.replace_check.connect_toggled(move |c| {
            if let Some(b) = me.upgrade() {
                b.replace_row.set_visible(c.is_active());
            }
        });
        let me = self.me.clone();
        self.replace_one_btn.connect_clicked(move |_| {
            if let Some(b) = me.upgrade() {
                b.replace_one();
            }
        });
        let me = self.me.clone();
        self.replace_all_btn.connect_clicked(move |_| {
            if let Some(b) = me.upgrade() {
                b.replace_all();
            }
        });
        let me = self.me.clone();
        done.connect_clicked(move |_| {
            if let Some(b) = me.upgrade() {
                b.close();
            }
        });
        let keys = gtk4::EventControllerKey::new();
        let me = self.me.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                if let Some(b) = me.upgrade() {
                    b.close();
                }
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
        self.root.add_controller(keys);
    }

    pub fn open(&self, with_replace: bool) {
        self.open.set(true);
        self.root.set_visible(true);
        let editable = self.ui.upgrade().is_some_and(|ui| ui.shell.view.is_editable());
        self.replace_check.set_sensitive(editable);
        let show_rep = with_replace && editable;
        self.replace_check.set_active(show_rep);
        self.replace_row.set_visible(show_rep);
        if let Some(ui) = self.ui.upgrade() {
            let note = ui.shell.view.note();
            if let Some((a, b)) = note.selection_bounds() {
                let sel = note.text(&a, &b, false).to_string();
                if !sel.is_empty() && !sel.contains('\n') && sel.chars().count() < 80 {
                    self.find_entry.set_text(&sel);
                }
            }
        }
        self.refresh();
        self.find_entry.grab_focus();
        self.find_entry.select_region(0, -1);
    }

    pub fn close(&self) {
        if !self.open.replace(false) {
            return;
        }
        self.root.set_visible(false);
        self.matches.borrow_mut().clear();
        self.clear_tags();
        if let Some(ui) = self.ui.upgrade() {
            ui.shell.view.grab_focus();
        }
    }

    fn ensure_tags(&self, buf: &gtk4::TextBuffer) -> (gtk4::TextTag, gtk4::TextTag) {
        let table = buf.tag_table();
        let all = table.lookup(TAG_ALL).unwrap_or_else(|| {
            let tag = gtk4::TextTag::builder().name(TAG_ALL).background_rgba(&gtk4::gdk::RGBA::new(0.94, 0.68, 0.15, 0.28)).build();
            table.add(&tag);
            tag
        });
        let cur = table.lookup(TAG_CUR).unwrap_or_else(|| {
            let tag = gtk4::TextTag::builder()
                .name(TAG_CUR)
                .background_rgba(&gtk4::gdk::RGBA::new(0.94, 0.68, 0.15, 0.78))
                .foreground("#1d1d1f")
                .build();
            table.add(&tag);
            tag
        });
        (all, cur)
    }

    fn clear_tags(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let buf: &gtk4::TextBuffer = ui.shell.view.note().upcast_ref();
        let (a, b) = (buf.start_iter(), buf.end_iter());
        let table = buf.tag_table();
        if let Some(t) = table.lookup(TAG_ALL) {
            buf.remove_tag(&t, &a, &b);
        }
        if let Some(t) = table.lookup(TAG_CUR) {
            buf.remove_tag(&t, &a, &b);
        }
    }

    pub fn refresh(&self) {
        if !self.open.get() {
            return;
        }
        self.clear_tags();
        let Some(ui) = self.ui.upgrade() else { return };
        let query = self.find_entry.text().to_string();
        let buf: &gtk4::TextBuffer = ui.shell.view.note().upcast_ref();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), true).to_string();
        let found = notes_core::find_all(&text, &query);
        let total = found.len();
        let editable = ui.shell.view.is_editable();
        if total == 0 {
            self.index.set(0);
            self.count.set_label(if query.is_empty() { "" } else { t("notes.find_none") });
        } else {
            let at = self.index.get() % total;
            self.index.set(at);
            let (all_tag, cur_tag) = self.ensure_tags(buf);
            for (i, &(s, e)) in found.iter().enumerate() {
                let is = buf.iter_at_offset(s as i32);
                let ie = buf.iter_at_offset(e as i32);
                buf.apply_tag(if i == at { &cur_tag } else { &all_tag }, &is, &ie);
            }
            let (cs, ce) = found[at];
            let mut is = buf.iter_at_offset(cs as i32);
            let ie = buf.iter_at_offset(ce as i32);
            ui.shell.view.scroll_to_iter(&mut is, 0.15, false, 0.0, 0.35);
            if !self.find_entry.has_focus() && !self.replace_entry.has_focus() {
                buf.select_range(&is, &ie);
            }
            self.count.set_label(&tf("notes.find_count", &[("at", &(at + 1).to_string()), ("total", &total.to_string())]));
        }
        *self.matches.borrow_mut() = found;
        let has = total > 0;
        self.prev_btn.set_sensitive(has);
        self.next_btn.set_sensitive(has);
        self.replace_one_btn.set_sensitive(has && editable);
        self.replace_all_btn.set_sensitive(has && editable);
    }

    pub fn step(&self, forward: bool) {
        if !self.open.get() {
            self.open(false);
            return;
        }
        let total = self.matches.borrow().len();
        if total == 0 {
            return;
        }
        let at = self.index.get();
        self.index.set(if forward { (at + 1) % total } else { (at + total - 1) % total });
        self.refresh();
    }

    fn replace_one(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.shell.view.is_editable() {
            return;
        }
        let range = {
            let list = self.matches.borrow();
            list.get(self.index.get()).copied()
        };
        let Some((s, e)) = range else { return };
        let with = self.replace_entry.text().to_string();
        ui.shell.view.checkpoint();
        let buf: &gtk4::TextBuffer = ui.shell.view.note().upcast_ref();
        let mut is = buf.iter_at_offset(s as i32);
        let mut ie = buf.iter_at_offset(e as i32);
        buf.delete(&mut is, &mut ie);
        buf.insert(&mut is, &with);
        self.refresh();
    }

    fn replace_all(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        if !ui.shell.view.is_editable() {
            return;
        }
        let ranges = self.matches.borrow().clone();
        if ranges.is_empty() {
            return;
        }
        let with = self.replace_entry.text().to_string();
        ui.shell.view.checkpoint();
        let buf: &gtk4::TextBuffer = ui.shell.view.note().upcast_ref();
        for &(s, e) in ranges.iter().rev() {
            let mut is = buf.iter_at_offset(s as i32);
            let mut ie = buf.iter_at_offset(e as i32);
            buf.delete(&mut is, &mut ie);
            buf.insert(&mut is, &with);
        }
        self.index.set(0);
        self.refresh();
    }
}

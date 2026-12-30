//! Hojas de la ventana: avisos, nombre de una carpeta y filtros de una inteligente, enlaces.

use super::widgets;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Label, Orientation, Window};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::modal::Scrim;
use malus_de_ui::select::Select;
use malus_de_ui::surface::Pill;
use notes_core::library::{Checks, Files, Filter, Folder, Smart, TagMode};
use notes_core::when::{self, Rule};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MARGIN: i32 = 20;

/// La ventana sobre la que se abren, con su velo.
#[derive(Clone)]
pub struct Parent {
    pub window: ApplicationWindow,
    pub scrim: Scrim,
}

pub struct Sheet {
    pub window: Window,
    pub body: GtkBox,
    foot: GtkBox,
    root: GtkBox,
    scrim: Scrim,
}

impl Sheet {
    pub fn new(parent: &Parent, title: &str, text: &str, width: i32) -> Self {
        let window = Window::builder()
            .modal(true)
            .decorated(false)
            .resizable(false)
            .default_width(width)
            .title(title)
            .transient_for(&parent.window)
            .css_classes(["nt-dialog"])
            .build();
        let root = GtkBox::builder().orientation(Orientation::Vertical).margin_start(MARGIN).margin_end(MARGIN).margin_top(18).margin_bottom(16).build();
        let chars = ((width - MARGIN * 2) / 7).max(24);
        if !title.is_empty() {
            root.append(&widgets::para(title, "nt-dialog-title", chars));
        }
        if !text.is_empty() {
            let l = widgets::para(text, "nt-dialog-text", chars);
            l.set_margin_top(6);
            root.append(&l);
        }
        let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(9).margin_top(12).build();
        root.append(&body);
        let foot = GtkBox::builder().spacing(8).halign(Align::End).margin_top(16).build();
        window.set_child(Some(&root));
        Self { window, body, foot, root, scrim: parent.scrim.clone() }
    }

    /// Botón del pie. `f` dice si se cierra.
    pub fn button(&self, text: &str, look: Pill, f: impl Fn() -> bool + 'static) -> Button {
        let (pill, b) = malus_de_ui::button::pill(text, look);
        let w = self.window.downgrade();
        b.connect_clicked(move |_| {
            if f() {
                if let Some(w) = w.upgrade() {
                    w.close();
                }
            }
        });
        self.foot.append(&pill);
        b
    }

    pub fn cancel(&self) {
        self.button(t("common.cancel"), Pill::Soft, || true);
    }

    pub fn open(self, default: &Button) {
        if self.body.first_child().is_none() {
            self.body.set_visible(false);
        }
        self.root.append(&self.foot);
        malus_de_ui::modal::keys(&self.window, Some(default));
        self.scrim.present(&self.window);
    }
}

pub fn alert(parent: &Parent, title: &str, text: &str) {
    let s = Sheet::new(parent, title, text, 400);
    let ok = s.button(t("common.ok"), Pill::Accent, || true);
    s.open(&ok);
}

pub fn confirm(parent: &Parent, title: &str, text: &str, yes: &str, look: Pill, f: impl Fn() + 'static) {
    let s = Sheet::new(parent, title, text, 400);
    s.cancel();
    let b = s.button(yes, look, move || {
        f();
        true
    });
    s.open(&b);
}

/// Pide un nombre corto (adjunto, firma, etc.).
pub fn ask_name(parent: &Parent, title: &str, initial: &str, f: impl Fn(&str) + 'static) {
    let s = Sheet::new(parent, title, "", 380);
    let (field, entry) = widgets::entry(initial, 28);
    s.body.append(&field);
    s.cancel();
    let e = entry.clone();
    let b = s.button(t("common.ok"), Pill::Accent, move || {
        let name = e.text().trim().to_string();
        if name.is_empty() {
            return false;
        }
        f(&name);
        true
    });
    let b2 = b.clone();
    entry.connect_activate(move |_| b2.emit_clicked());
    s.open(&b);
    entry.grab_focus();
    entry.select_region(0, -1);
}

fn failure(parent: &GtkBox) -> Label {
    let l = widgets::para("", "nt-error", 50);
    l.set_visible(false);
    parent.append(&l);
    l
}

fn labelled(text: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder().spacing(10).build();
    row.append(&Label::builder().label(text).valign(Align::Center).build());
    control.set_hexpand(true);
    row.append(control);
    row
}

/// Texto y dirección de un enlace. `remove`: ya lo es, y se puede quitar.
pub fn link(parent: &Parent, text: &str, url: &str, f: impl Fn(&str, &str) + 'static) {
    let s = Sheet::new(parent, t(if url.is_empty() { "notes.link_add" } else { "notes.link_edit" }), "", 420);
    let (url_field, url_entry) = widgets::entry(url, 30);
    url_entry.set_placeholder_text(Some("https://"));
    url_entry.set_input_purpose(gtk4::InputPurpose::Url);
    let (text_field, text_entry) = widgets::entry(text, 30);
    let group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    for (name, field) in [(t("notes.link_url"), &url_field), (t("notes.link_text"), &text_field)] {
        let row = labelled(name, field);
        if let Some(l) = row.first_child().and_downcast::<Label>() {
            l.set_xalign(1.0);
            group.add_widget(&l);
        }
        s.body.append(&row);
    }
    let f = Rc::new(f);
    if !url.is_empty() {
        let (f, text) = (f.clone(), text.to_string());
        s.button(t("notes.link_remove"), Pill::Soft, move || {
            f(&text, "");
            true
        });
    }
    s.cancel();
    let (u, x) = (url_entry.clone(), text_entry.clone());
    let b = s.button(t("common.ok"), Pill::Accent, move || {
        let url = u.text().trim().to_string();
        if url.is_empty() {
            return false;
        }
        let scheme = url.split_once(':').is_some_and(|(s, _)| !s.contains('.') && s.chars().all(|c| c.is_ascii_alphanumeric()));
        let url = if scheme { url } else { format!("https://{url}") };
        f(x.text().trim(), &url);
        true
    });
    s.open(&b);
    url_entry.grab_focus();
}

// ---- Carpetas ----

/// Lo que puede elegir un filtro: todas las etiquetas y las carpetas con su nombre.
#[derive(Clone, Default)]
pub struct Choices {
    pub tags: Vec<String>,
    pub folders: Vec<(String, String)>,
}

const KINDS: [&str; 9] = ["tags", "created", "edited", "checklists", "attachments", "folders", "quick", "pinned", "locked"];

fn kind_of(f: &Filter) -> usize {
    match f {
        Filter::Tags { .. } => 0,
        Filter::Created { .. } => 1,
        Filter::Edited { .. } => 2,
        Filter::Checklists { .. } => 3,
        Filter::Attachments { .. } => 4,
        Filter::Folders { .. } => 5,
        Filter::Quick { .. } => 6,
        Filter::Pinned { .. } => 7,
        Filter::Locked { .. } => 8,
    }
}

fn new_filter(kind: usize) -> Filter {
    match kind {
        0 => Filter::Tags { mode: TagMode::All, tags: Vec::new() },
        1 => Filter::Created { rule: Rule::Today },
        2 => Filter::Edited { rule: Rule::Today },
        3 => Filter::Checklists { checks: Checks::Any },
        4 => Filter::Attachments { files: Files::Any },
        5 => Filter::Folders { folders: Vec::new(), exclude: false },
        6 => Filter::Quick { yes: true },
        7 => Filter::Pinned { yes: true },
        _ => Filter::Locked { yes: true },
    }
}

type Filters = Rc<RefCell<Vec<Filter>>>;

/// Botón con un menú de casillas: las etiquetas o las carpetas de un filtro.
fn many(chosen: Vec<String>, all: Vec<(String, String)>, none: &str, changed: impl Fn(Vec<String>) + 'static) -> Button {
    let text = {
        let (all, none) = (all.clone(), none.to_string());
        move |chosen: &[String]| {
            let names: Vec<&str> = all.iter().filter(|(id, _)| chosen.contains(id)).map(|(_, n)| n.as_str()).collect();
            if names.is_empty() { none.clone() } else { names.join(", ") }
        }
    };
    let value = widgets::line(&text(&chosen), "nt-choice");
    value.set_max_width_chars(18);
    let b = Button::builder().child(&value).has_frame(false).valign(Align::Center).build();
    malus_de_ui::button::style(&b, malus_de_ui::button::Look::Soft, 10, 3);
    let chosen = Rc::new(RefCell::new(chosen));
    let changed = Rc::new(changed);
    b.connect_clicked(move |b| {
        let bubble = malus_de_ui::bubble::Bubble::menu();
        let list = GtkBox::new(Orientation::Vertical, 0);
        for (id, name) in &all {
            let row = malus_de_ui::button::check_row(name, chosen.borrow().contains(id));
            let (chosen, changed, id, value, text) = (chosen.clone(), changed.clone(), id.clone(), value.clone(), text.clone());
            row.connect_clicked(move |row| {
                let mut now = chosen.borrow_mut();
                let on = !now.contains(&id);
                if on {
                    now.push(id.clone());
                } else {
                    now.retain(|i| *i != id);
                }
                malus_de_ui::button::set_checked(row, on);
                value.set_label(&text(&now));
                changed(now.clone());
            });
            list.append(&row);
        }
        if all.is_empty() {
            list.append(&widgets::label(t("notes.nothing_to_choose"), "nt-menu-note"));
        }
        let scroll = gtk4::ScrolledWindow::builder().hscrollbar_policy(gtk4::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(260).child(&list).build();
        bubble.body.append(&scroll);
        widgets::popup(&bubble.popover, b, None);
    });
    b
}

/// Día para un filtro: su fecha, que abre un calendario.
fn day_button(time: i64, changed: impl Fn(i64) + 'static) -> Button {
    let b = malus_de_ui::button::soft(&super::dates::day_long(time));
    b.set_valign(Align::Center);
    let now = Rc::new(Cell::new(time));
    let changed = Rc::new(changed);
    b.connect_clicked(move |b| {
        let bubble = malus_de_ui::bubble::Bubble::menu();
        let calendar = gtk4::Calendar::builder().css_classes(["nt-calendar"]).build();
        if let Ok(d) = glib::DateTime::from_unix_local(now.get()) {
            calendar.select_day(&d);
        }
        let (now, changed, button, pop) = (now.clone(), changed.clone(), b.downgrade(), bubble.popover.downgrade());
        calendar.connect_day_selected(move |c| {
            let time = c.date().to_unix();
            if when::day(time) == when::day(now.get()) {
                return;
            }
            now.set(time);
            changed(time);
            if let Some(b) = button.upgrade() {
                malus_de_ui::button::set_text(&b, &super::dates::day_long(time));
            }
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
        });
        bubble.body.append(&calendar);
        widgets::popup(&bubble.popover, b, None);
    });
    b
}

/// Los controles de un filtro, después de elegir de qué es.
fn controls(row: &GtkBox, filters: &Filters, at: usize, choices: &Choices, rebuild: &Rc<dyn Fn()>) {
    let set = {
        let filters = filters.clone();
        move |f: Filter| {
            if let Some(slot) = filters.borrow_mut().get_mut(at) {
                *slot = f;
            }
        }
    };
    let pick = |names: &[&str], now: usize, f: Box<dyn Fn(usize)>| {
        let s = Select::new(names, now as u32);
        s.widget().set_valign(Align::Center);
        s.connect_changed(move |i| f(i as usize));
        row.append(s.widget());
    };
    let filter = filters.borrow()[at].clone();
    match filter {
        Filter::Tags { mode, tags } => {
            let modes = [TagMode::All, TagMode::Any, TagMode::Tagged, TagMode::Untagged];
            let names = [t("notes.tags_all"), t("notes.tags_any"), t("notes.tags_tagged"), t("notes.tags_untagged")];
            let (set2, tags2, rebuild) = (set.clone(), tags.clone(), rebuild.clone());
            let now = modes.iter().position(|m| *m == mode).unwrap_or(0);
            pick(&names, now, Box::new(move |i| {
                set2(Filter::Tags { mode: modes[i], tags: tags2.clone() });
                rebuild();
            }));
            if now < 2 {
                let all = choices.tags.iter().map(|t| (t.clone(), format!("#{t}"))).collect();
                row.append(&many(tags, all, t("notes.tags_none"), move |tags| set(Filter::Tags { mode, tags })));
            }
        }
        Filter::Created { rule } | Filter::Edited { rule } => {
            let edited = matches!(filters.borrow()[at], Filter::Edited { .. });
            let make = move |rule| if edited { Filter::Edited { rule } } else { Filter::Created { rule } };
            let names = [
                t("notes.rule_today"), t("notes.rule_yesterday"), t("notes.rule_7"), t("notes.rule_30"),
                t("notes.rule_on"), t("notes.rule_before"), t("notes.rule_after"), t("notes.rule_between"),
            ];
            let now = match rule {
                Rule::Today => 0,
                Rule::Yesterday => 1,
                Rule::Last(..=7) => 2,
                Rule::Last(_) => 3,
                Rule::On(_) => 4,
                Rule::Before(_) => 5,
                Rule::After(_) => 6,
                Rule::Between(..) => 7,
            };
            let (set2, rebuild) = (set.clone(), rebuild.clone());
            pick(&names, now, Box::new(move |i| {
                let today = when::now();
                set2(make(match i {
                    0 => Rule::Today,
                    1 => Rule::Yesterday,
                    2 => Rule::Last(7),
                    3 => Rule::Last(30),
                    4 => Rule::On(today),
                    5 => Rule::Before(today),
                    6 => Rule::After(today),
                    _ => Rule::Between(today, today),
                }));
                rebuild();
            }));
            match rule {
                Rule::On(d) => row.append(&day_button(d, move |d| set(make(Rule::On(d))))),
                Rule::Before(d) => row.append(&day_button(d, move |d| set(make(Rule::Before(d))))),
                Rule::After(d) => row.append(&day_button(d, move |d| set(make(Rule::After(d))))),
                Rule::Between(a, b) => {
                    let ends = Rc::new(Cell::new((a, b)));
                    let (one, set1) = (ends.clone(), set.clone());
                    row.append(&day_button(a, move |d| {
                        one.set((d, one.get().1));
                        set1(make(Rule::Between(one.get().0, one.get().1)));
                    }));
                    row.append(&day_button(b, move |d| {
                        ends.set((ends.get().0, d));
                        set(make(Rule::Between(ends.get().0, ends.get().1)));
                    }));
                }
                _ => {}
            }
        }
        Filter::Checklists { checks } => {
            let all = [Checks::Any, Checks::Pending, Checks::Done];
            let names = [t("notes.checks_any"), t("notes.checks_pending"), t("notes.checks_done")];
            pick(&names, all.iter().position(|c| *c == checks).unwrap_or(0), Box::new(move |i| set(Filter::Checklists { checks: all[i] })));
        }
        Filter::Attachments { files } => {
            let all = [Files::Any, Files::Images, Files::Videos, Files::Audio, Files::Documents, Files::Drawings];
            let names = [t("notes.files_any"), t("notes.files_images"), t("notes.files_videos"), t("notes.files_audio"), t("notes.files_documents"), t("notes.files_drawings")];
            pick(&names, all.iter().position(|c| *c == files).unwrap_or(0), Box::new(move |i| set(Filter::Attachments { files: all[i] })));
        }
        Filter::Folders { folders, exclude } => {
            let now = Rc::new(RefCell::new((folders.clone(), exclude)));
            let (one, set1) = (now.clone(), set.clone());
            pick(&[t("notes.folders_in"), t("notes.folders_out")], usize::from(exclude), Box::new(move |i| {
                one.borrow_mut().1 = i == 1;
                let (folders, exclude) = one.borrow().clone();
                set1(Filter::Folders { folders, exclude });
            }));
            row.append(&many(folders, choices.folders.clone(), t("notes.folders_none"), move |folders| {
                now.borrow_mut().0 = folders;
                let (folders, exclude) = now.borrow().clone();
                set(Filter::Folders { folders, exclude });
            }));
        }
        Filter::Quick { yes } => pick(&[t("notes.quick_yes"), t("notes.quick_no")], usize::from(!yes), Box::new(move |i| set(Filter::Quick { yes: i == 0 }))),
        Filter::Pinned { yes } => pick(&[t("notes.pinned_yes"), t("notes.pinned_no")], usize::from(!yes), Box::new(move |i| set(Filter::Pinned { yes: i == 0 }))),
        Filter::Locked { yes } => pick(&[t("notes.locked_yes"), t("notes.locked_no")], usize::from(!yes), Box::new(move |i| set(Filter::Locked { yes: i == 0 }))),
    }
}

fn round(icon: &str, tip: &str) -> Button {
    let b = malus_de_ui::button::icon(icon, tip);
    b.set_size_request(24, 24);
    b.set_valign(Align::Center);
    b
}

fn fill(list: &GtkBox, filters: &Filters, choices: &Rc<Choices>) {
    while let Some(c) = list.first_child() {
        list.remove(&c);
    }
    let rebuild: Rc<dyn Fn()> = {
        let (list, filters, choices) = (list.downgrade(), filters.clone(), choices.clone());
        Rc::new(move || {
            // El control que lo pide sigue en uso: se rehace cuando acabe.
            let (list, filters, choices) = (list.clone(), filters.clone(), choices.clone());
            glib::idle_add_local_once(move || {
                if let Some(list) = list.upgrade() {
                    fill(&list, &filters, &choices);
                }
            });
        })
    };
    let count = filters.borrow().len();
    for at in 0..count {
        let row = GtkBox::builder().spacing(8).css_classes(["nt-filter"]).build();
        let names: Vec<&str> = KINDS.iter().map(|k| t(&format!("notes.filter_{k}"))).collect();
        let kind = Select::new(&names, kind_of(&filters.borrow()[at]) as u32);
        kind.widget().set_valign(Align::Center);
        let (f, r) = (filters.clone(), rebuild.clone());
        kind.connect_changed(move |i| {
            f.borrow_mut()[at] = new_filter(i as usize);
            r();
        });
        row.append(kind.widget());
        controls(&row, filters, at, choices, &rebuild);
        row.append(&GtkBox::builder().hexpand(true).build());
        let less = round("list-remove-symbolic", t("notes.filter_remove"));
        less.set_sensitive(count > 1);
        let (f, r) = (filters.clone(), rebuild.clone());
        less.connect_clicked(move |_| {
            f.borrow_mut().remove(at);
            r();
        });
        let more = round("list-add-symbolic", t("notes.filter_add"));
        let (f, r) = (filters.clone(), rebuild.clone());
        more.connect_clicked(move |_| {
            f.borrow_mut().insert(at + 1, new_filter(0));
            r();
        });
        row.append(&less);
        row.append(&more);
        list.append(&row);
    }
}

/// Nueva carpeta (`now` vacía) o cambios en una. `smart`: con los filtros a la vista.
pub fn folder(parent: &Parent, now: Option<&Folder>, smart: bool, choices: Choices, taken: Vec<String>, save: impl Fn(&str, Option<Smart>) + 'static) {
    folder_sheet(parent, now, smart, choices, taken, Rc::new(save));
}

type Save = Rc<dyn Fn(&str, Option<Smart>)>;

fn folder_sheet(parent: &Parent, now: Option<&Folder>, smart: bool, choices: Choices, taken: Vec<String>, save: Save) {
    let title = match (now, smart) {
        (None, false) => "notes.folder_new",
        (None, true) => "notes.smart_new",
        (Some(_), false) => "notes.folder_rename",
        (Some(_), true) => "notes.smart_edit",
    };
    let s = Sheet::new(parent, t(title), "", if smart { 560 } else { 400 });
    let (field, entry) = widgets::entry(now.map_or("", |f| &f.name), 28);
    s.body.append(&labelled(t("notes.name"), &field));

    let start = now.and_then(|f| f.smart.clone()).unwrap_or_else(|| Smart { any: false, filters: vec![new_filter(0)] });
    let any = Rc::new(Cell::new(start.any));
    let filters: Filters = Rc::new(RefCell::new(start.filters));
    if smart {
        let row = GtkBox::builder().spacing(6).margin_top(4).build();
        // El texto lleva el selector en medio, y no en el mismo sitio en cada idioma.
        let text = t("notes.smart_match");
        let (before, after) = text.split_once("{which}").unwrap_or((text, ""));
        let which = Select::new(&[t("notes.smart_all"), t("notes.smart_any")], u32::from(start.any));
        which.widget().set_valign(Align::Center);
        let a = any.clone();
        which.connect_changed(move |i| a.set(i == 1));
        row.append(&Label::new(Some(before.trim())));
        row.append(which.widget());
        row.append(&Label::new(Some(after.trim())));
        s.body.append(&row);
        let list = GtkBox::new(Orientation::Vertical, 6);
        fill(&list, &filters, &Rc::new(choices.clone()));
        s.body.append(&list);
    }
    let turn = (now.is_none() && !smart).then(|| {
        let b = gtk4::CheckButton::builder().active(false).valign(Align::Start).build();
        let texts = GtkBox::new(Orientation::Vertical, 1);
        texts.append(&widgets::label(t("notes.smart_turn"), "nt-check-title"));
        texts.append(&widgets::para(t("notes.smart_turn_body"), "nt-dim", 44));
        b.set_child(Some(&texts));
        s.body.append(&b);
        b
    });
    let error = failure(&s.body);
    s.cancel();
    let own = parent.clone();
    let name = entry.clone();
    let b = s.button(t(if now.is_some() { "common.save" } else { "common.ok" }), Pill::Accent, move || {
        let text = name.text().trim().to_string();
        let fail = |m: String| {
            error.set_label(&m);
            error.set_visible(true);
            false
        };
        if text.is_empty() {
            return fail(t("notes.name_empty").into());
        }
        if taken.iter().any(|n| notes_core::fold(n) == notes_core::fold(&text)) {
            return fail(tf("notes.name_taken", &[("name", &text)]));
        }
        if turn.as_ref().is_some_and(gtk4::prelude::CheckButtonExt::is_active) {
            // Con el nombre ya puesto, a elegir los filtros.
            let (own, choices, taken, save) = (own.clone(), choices.clone(), taken.clone(), save.clone());
            glib::idle_add_local_once(move || {
                let draft = Folder { name: text, ..Folder::default() };
                folder_sheet(&own, Some(&draft), true, choices, taken, save);
            });
            return true;
        }
        if !smart {
            save(&text, None);
            return true;
        }
        let filters = filters.borrow().clone();
        if let Some(bad) = filters.iter().find(|f| f.is_incomplete()) {
            return fail(t(if matches!(bad, Filter::Tags { .. }) { "notes.incomplete_tags" } else { "notes.incomplete_folders" }).into());
        }
        save(&text, Some(Smart { any: any.get(), filters }));
        true
    });
    s.open(&b);
    entry.grab_focus();
    entry.select_region(0, -1);
}

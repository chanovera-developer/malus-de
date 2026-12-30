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
    pub title: Option<Label>,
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
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .width_request((width - MARGIN * 2).max(240))
            .margin_start(MARGIN)
            .margin_end(MARGIN)
            .margin_top(20)
            .margin_bottom(18)
            .build();
        let chars = ((width - MARGIN * 2) / 7).max(24);
        let title_label = (!title.is_empty()).then(|| {
            let l = widgets::para(title, "nt-dialog-title", chars);
            root.append(&l);
            l
        });
        if !text.is_empty() {
            let l = widgets::para(text, "nt-dialog-text", chars);
            l.set_margin_top(6);
            root.append(&l);
        }
        let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(14).build();
        root.append(&body);
        let foot = GtkBox::builder().spacing(10).halign(Align::End).margin_top(14).build();
        window.set_child(Some(&root));
        Self { window, body, title: title_label, foot, root, scrim: parent.scrim.clone() }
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
    let (field, entry) = widgets::sheet_entry(initial, 28);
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
    let (url_field, url_entry) = widgets::sheet_entry(url, 30);
    url_entry.set_placeholder_text(Some("https://"));
    url_entry.set_input_purpose(gtk4::InputPurpose::Url);
    let (text_field, text_entry) = widgets::sheet_entry(text, 30);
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
/// Con fondo limpio y borde squircle como campo de entrada en la fila de filtros.
fn many(chosen: Vec<String>, all: Vec<(String, String)>, none: &str, changed: impl Fn(Vec<String>) + 'static) -> gtk4::Overlay {
    let text = {
        let (all, none) = (all.clone(), none.to_string());
        move |chosen: &[String]| -> (String, bool) {
            let names: Vec<&str> = all.iter().filter(|(id, _)| chosen.contains(id)).map(|(_, n)| n.as_str()).collect();
            if names.is_empty() { (none.clone(), true) } else { (names.join(", "), false) }
        }
    };
    let (initial, empty) = text(&chosen);
    let value = widgets::line(&initial, "nt-choice");
    value.set_hexpand(true);
    value.set_xalign(0.0);
    if empty {
        value.add_css_class("nt-choice-empty");
    }
    let b = Button::builder()
        .child(&value)
        .has_frame(false)
        .hexpand(true)
        .valign(Align::Center)
        .width_request(160)
        .css_classes(["nt-choice-btn"])
        .build();
    let bg = gtk4::DrawingArea::builder().can_target(false).build();
    let weak = b.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let flags = weak.upgrade().map(|b| b.state_flags()).unwrap_or(gtk4::StateFlags::empty());
        let active = flags.intersects(gtk4::StateFlags::PRELIGHT | gtk4::StateFlags::ACTIVE | gtk4::StateFlags::CHECKED);
        let fg = malus_de_ui::paint::foreground(area);
        let fill = malus_de_ui::paint::theme_color(area, "view_bg_color").unwrap_or_else(|| {
            if malus_de_ui::glass::widget_is_dark(area) {
                malus_de_ui::tokens::Rgba::new(0.16, 0.16, 0.17, 1.0)
            } else {
                malus_de_ui::tokens::Rgba::new(1.0, 1.0, 1.0, 1.0)
            }
        });
        let r = 7.0_f64.min(h * 0.5);
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, w, h, r);
        malus_de_ui::shape::fill(cr, fill);
        malus_de_ui::shape::hairline(cr, 0.0, 0.0, w, h, r, fg.with_alpha(if active { 0.26 } else { 0.14 }));
    });
    let bg_ref = bg.clone();
    b.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());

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
                let (label, empty) = text(&now);
                value.set_label(&label);
                if empty {
                    value.add_css_class("nt-choice-empty");
                } else {
                    value.remove_css_class("nt-choice-empty");
                }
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
    let wrap = gtk4::Overlay::builder().child(&bg).hexpand(true).valign(Align::Center).build();
    wrap.add_overlay(&b);
    wrap.set_measure_overlay(&b, true);
    wrap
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

fn soft_select(names: &[&str], now: usize, width: i32, expand: bool) -> Rc<Select> {
    let s = Select::wide(names, now as u32).with_menu_aligned_left();
    s.widget().set_valign(Align::Center);
    s.widget().set_hexpand(expand);
    if width > 0 {
        s.widget().set_width_request(width);
    }
    s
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
    let pick = |names: &[&str], now: usize, width: i32, expand: bool, f: Box<dyn Fn(usize)>| {
        let s = soft_select(names, now, width, expand);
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
            pick(&names, now, 196, now >= 2, Box::new(move |i| {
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
            let has_date = now >= 4;
            pick(&names, now, if has_date { 148 } else { 196 }, !has_date, Box::new(move |i| {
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
            if has_date {
                row.append(&GtkBox::builder().hexpand(true).build());
            }
        }
        Filter::Checklists { checks } => {
            let all = [Checks::Any, Checks::Pending, Checks::Done];
            let names = [t("notes.checks_any"), t("notes.checks_pending"), t("notes.checks_done")];
            pick(&names, all.iter().position(|c| *c == checks).unwrap_or(0), 220, true, Box::new(move |i| set(Filter::Checklists { checks: all[i] })));
        }
        Filter::Attachments { files } => {
            let all = [Files::Any, Files::Images, Files::Videos, Files::Audio, Files::Documents, Files::Drawings];
            let names = [t("notes.files_any"), t("notes.files_images"), t("notes.files_videos"), t("notes.files_audio"), t("notes.files_documents"), t("notes.files_drawings")];
            pick(&names, all.iter().position(|c| *c == files).unwrap_or(0), 220, true, Box::new(move |i| set(Filter::Attachments { files: all[i] })));
        }
        Filter::Folders { folders, exclude } => {
            let now = Rc::new(RefCell::new((folders.clone(), exclude)));
            let (one, set1) = (now.clone(), set.clone());
            pick(&[t("notes.folders_in"), t("notes.folders_out")], usize::from(exclude), 130, false, Box::new(move |i| {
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
        Filter::Quick { yes } => pick(&[t("notes.quick_yes"), t("notes.quick_no")], usize::from(!yes), 220, true, Box::new(move |i| set(Filter::Quick { yes: i == 0 }))),
        Filter::Pinned { yes } => pick(&[t("notes.pinned_yes"), t("notes.pinned_no")], usize::from(!yes), 220, true, Box::new(move |i| set(Filter::Pinned { yes: i == 0 }))),
        Filter::Locked { yes } => pick(&[t("notes.locked_yes"), t("notes.locked_no")], usize::from(!yes), 220, true, Box::new(move |i| set(Filter::Locked { yes: i == 0 }))),
    }
}

fn round(icon: &str, tip: &str) -> (gtk4::Overlay, Button) {
    let img = gtk4::Image::builder().icon_name(icon).pixel_size(11).build();
    let b = Button::builder()
        .child(&img)
        .tooltip_text(tip)
        .has_frame(false)
        .valign(Align::Center)
        .halign(Align::Center)
        .css_classes(["nt-filter-round"])
        .build();
    b.set_focus_on_click(false);
    let wrap = malus_de_ui::surface::round(&b, 22, malus_de_ui::surface::Round::Solid);
    (wrap, b)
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
        let kind = soft_select(&names, kind_of(&filters.borrow()[at]), 152, false);
        let (f, r) = (filters.clone(), rebuild.clone());
        kind.connect_changed(move |i| {
            f.borrow_mut()[at] = new_filter(i as usize);
            r();
        });
        row.append(kind.widget());
        controls(&row, filters, at, choices, &rebuild);
        let (less_wrap, less) = round("list-remove-symbolic", t("notes.filter_remove"));
        less.set_sensitive(count > 1);
        let (f, r) = (filters.clone(), rebuild.clone());
        less.connect_clicked(move |_| {
            f.borrow_mut().remove(at);
            r();
        });
        let (more_wrap, more) = round("list-add-symbolic", t("notes.filter_add"));
        let (f, r) = (filters.clone(), rebuild.clone());
        more.connect_clicked(move |_| {
            f.borrow_mut().insert(at + 1, new_filter(0));
            r();
        });
        let actions = GtkBox::builder().spacing(5).valign(Align::Center).build();
        actions.append(&less_wrap);
        actions.append(&more_wrap);
        row.append(&actions);
        list.append(&row);
    }
}

/// Nueva carpeta (`now` vacía) o cambios en una. `smart`: con los filtros a la vista.
pub fn folder(parent: &Parent, now: Option<&Folder>, smart: bool, choices: Choices, taken: Vec<String>, save: impl Fn(&str, Option<Smart>) + 'static) {
    folder_sheet(parent, now, smart, choices, taken, Rc::new(save));
}

type Save = Rc<dyn Fn(&str, Option<Smart>)>;

fn folder_sheet(parent: &Parent, now: Option<&Folder>, smart: bool, choices: Choices, taken: Vec<String>, save: Save) {
    const PLAIN_W: i32 = 460;
    const SMART_W: i32 = 660;
    let is_new = now.is_none();
    let title_key = |is_smart: bool| match (is_new, is_smart) {
        (true, false) => "notes.folder_new",
        (true, true) => "notes.smart_new",
        (false, false) => "notes.folder_rename",
        (false, true) => "notes.smart_edit",
    };
    let s = Sheet::new(parent, t(title_key(smart)), "", if smart { SMART_W } else { PLAIN_W });
    let initial_name = match now {
        Some(f) => f.name.as_str(),
        None => t(if smart { "notes.smart_new" } else { "notes.folder_new" }),
    };
    let (field, entry) = widgets::sheet_entry(initial_name, 28);
    s.body.append(&labelled(t("notes.name"), &field));

    let start = now.and_then(|f| f.smart.clone()).unwrap_or_else(|| Smart { any: false, filters: vec![new_filter(0)] });
    let is_smart = Rc::new(Cell::new(smart));
    let any = Rc::new(Cell::new(start.any));
    let filters: Filters = Rc::new(RefCell::new(start.filters));

    // Casilla «Convertir en carpeta inteligente» (al crear): transforma el modal en vivo.
    let toggle_box = is_new.then(|| {
        let box_v = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).margin_top(6).build();
        let cb = malus_de_ui::checkbox::new(t("notes.smart_turn"), smart);
        let sub = widgets::para(t("notes.smart_turn_body"), "nt-dim", 54);
        sub.set_margin_start(malus_de_ui::checkbox::LABEL_OFFSET);
        box_v.append(&cb);
        box_v.append(&sub);
        s.body.append(&box_v);
        cb
    });

    // Sección de filtros de carpeta inteligente (visible solo cuando es carpeta inteligente).
    let smart_box = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(8).visible(smart).build();
    {
        let match_row = GtkBox::builder().spacing(8).build();
        let text = t("notes.smart_match");
        let (before, after) = text.split_once("{which}").unwrap_or((text, ""));
        let which = soft_select(&[t("notes.smart_all"), t("notes.smart_any")], usize::from(start.any), 124, false);
        let a = any.clone();
        which.connect_changed(move |i| a.set(i == 1));
        match_row.append(&Label::builder().label(before.trim()).valign(Align::Center).build());
        match_row.append(which.widget());
        match_row.append(&Label::builder().label(after.trim()).valign(Align::Center).build());
        smart_box.append(&match_row);

        let top_sep = gtk4::Separator::builder().css_classes(["mui-separator"]).margin_top(2).build();
        smart_box.append(&top_sep);

        let list = GtkBox::new(Orientation::Vertical, 8);
        fill(&list, &filters, &Rc::new(choices.clone()));
        smart_box.append(&list);

        let bot_sep = gtk4::Separator::builder().css_classes(["mui-separator"]).margin_top(4).build();
        smart_box.append(&bot_sep);
    }
    s.body.append(&smart_box);

    let simple_sep = gtk4::Separator::builder()
        .css_classes(["mui-separator"])
        .margin_top(6)
        .visible(!smart)
        .build();
    s.body.append(&simple_sep);

    if let Some(cb) = toggle_box {
        let is_smart = is_smart.clone();
        let smart_box = smart_box.clone();
        let simple_sep = simple_sep.clone();
        let title_lbl = s.title.clone();
        let root = s.root.clone();
        let win = s.window.downgrade();
        let entry_ref = entry.clone();
        cb.connect_toggled(move |btn| {
            let on = btn.is_active();
            is_smart.set(on);
            smart_box.set_visible(on);
            simple_sep.set_visible(!on);
            let title = t(if on { "notes.smart_new" } else { "notes.folder_new" });
            if let Some(lbl) = &title_lbl {
                lbl.set_label(title);
            }
            if let Some(w) = win.upgrade() {
                w.set_title(Some(title));
                let target_w = if on { SMART_W } else { PLAIN_W };
                root.set_width_request(target_w - MARGIN * 2);
                w.set_default_size(target_w, -1);
            }
            // Si aún lleva el nombre por omisión, cambiarlo junto con el tipo de carpeta.
            let current = entry_ref.text().trim().to_string();
            let old_default = t(if on { "notes.folder_new" } else { "notes.smart_new" });
            if current.is_empty() || current == old_default {
                entry_ref.set_text(title);
                entry_ref.select_region(0, -1);
            }
        });
    }

    let error = failure(&s.body);
    s.cancel();
    let name = entry.clone();
    let b = s.button(t(if is_new { "common.ok" } else { "common.save" }), Pill::Accent, move || {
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
        if !is_smart.get() {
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
    let ok = b.clone();
    entry.connect_activate(move |_| ok.emit_clicked());
    s.open(&b);
    entry.grab_focus();
    entry.select_region(0, -1);
}

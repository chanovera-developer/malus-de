//! Hojas «Sustituciones de texto…» y las del dictado, que todavía no se puede usar.

use crate::gesture_pane::reload_input;
use crate::sharing_sheets::{inert_check, note, title, ListCard, ListOptions, Sheet, TABLE_HEAD};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, Image, Label, SearchEntry};
use malus_de_common::config::{KeyboardPrefsConfig, TextReplacementEntry};
use malus_de_common::i18n::t;
use malus_de_common::keyboard_layouts::sort_key;
use malus_de_ui::{field, glass, surface, tokens};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Ancho de la columna «Reemplazar».
const TRIGGER: i32 = 200;

struct Replacements {
    window: ApplicationWindow,
    table: ListCard,
    arrow: Image,
    descending: Cell<bool>,
    /// Los de la tabla, en su orden.
    shown: RefCell<Vec<TextReplacementEntry>>,
}

pub(crate) fn open_replacements(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_keyboard.text_repl_modal_title"), 486);
    let head = GtkBox::builder().css_classes([TABLE_HEAD]).height_request(26).build();
    let arrow = Image::builder().icon_name("pan-up-symbolic").pixel_size(11).build();
    let sort = GtkBox::builder().spacing(6).build();
    sort.append(&Label::builder().label(t("settings_keyboard.text_repl_trigger")).xalign(0.0).hexpand(true).build());
    sort.append(&arrow);
    let sort = Button::builder().child(&sort).has_frame(false).css_classes(["printer-column"]).width_request(TRIGGER).build();
    // El rótulo se estira dentro del botón, no el botón.
    sort.set_hexpand(false);
    head.append(&sort);
    head.append(&GtkBox::builder().css_classes(["sharing-column-line"]).margin_top(5).margin_bottom(5).build());
    head.append(&Label::builder().label(t("settings_keyboard.text_repl_with")).css_classes(["shortcut-column"]).xalign(0.0).margin_start(10).build());
    let table = ListCard::scrolling(ListOptions { header: Some(&head), min_height: 132, accent: true, selectable: true, bar: Some(false) });
    sheet.body.append(&table.root);
    sheet.body.append(&note(t("settings_keyboard.text_repl_note")));
    let done = sheet.closing_button(t("settings_keyboard.done_btn"), surface::Pill::Accent);
    let me = Rc::new(Replacements { window: window.clone(), table, arrow, descending: Cell::new(false), shown: RefCell::default() });

    let weak = Rc::downgrade(&me);
    sort.connect_clicked(move |_| {
        if let Some(me) = weak.upgrade() {
            me.descending.set(!me.descending.get());
            me.fill(None);
        }
    });
    let weak = Rc::downgrade(&me);
    me.table.add.connect_clicked(move |_| {
        if let Some(me) = weak.upgrade() {
            me.edit(None);
        }
    });
    let weak = Rc::downgrade(&me);
    me.table.remove.connect_clicked(move |_| {
        let Some(me) = weak.upgrade() else { return };
        if let Some(old) = me.table.list.selected_row().and_then(|row| me.shown.borrow().get(row.index() as usize).cloned()) {
            me.replace(Some(&old), None);
        }
    });
    let remove = me.table.remove.clone();
    me.table.list.connect_selected_rows_changed(move |list| remove.set_sensitive(list.selected_row().is_some()));
    // Doble clic o Intro: cambiar la fila.
    me.table.list.set_activate_on_single_click(false);
    let weak = Rc::downgrade(&me);
    me.table.list.connect_row_activated(move |_, row| {
        let Some(me) = weak.upgrade() else { return };
        let entry = me.shown.borrow().get(row.index() as usize).cloned();
        me.edit(entry);
    });
    me.fill(None);
    sheet.present();
    done.grab_focus();
    let keep = RefCell::new(Some(me));
    sheet.dialog.connect_destroy(move |_| {
        keep.borrow_mut().take();
    });
}

/// Cambia `old` por `new` entre los guardados. Una abreviatura solo puede tener un texto.
fn replaced(entries: &mut Vec<TextReplacementEntry>, old: Option<&TextReplacementEntry>, new: Option<TextReplacementEntry>) {
    entries.retain(|entry| Some(entry) != old && new.as_ref().is_none_or(|new| new.trigger != entry.trigger));
    entries.extend(new);
}

impl Replacements {
    fn fill(&self, select: Option<&str>) {
        let mut entries = KeyboardPrefsConfig::load().text_replacements;
        entries.sort_by_key(|entry| sort_key(&entry.trigger));
        if self.descending.get() {
            entries.reverse();
        }
        self.arrow.set_icon_name(Some(if self.descending.get() { "pan-down-symbolic" } else { "pan-up-symbolic" }));
        let rows = entries.iter().map(|entry| {
            let row = GtkBox::builder().height_request(24).build();
            let cell = |text: &str| Label::builder().label(text).css_classes(["mui-row-title"]).xalign(0.0).margin_start(10).ellipsize(gtk4::pango::EllipsizeMode::End).build();
            let trigger = cell(&entry.trigger);
            trigger.set_width_request(TRIGGER - 9);
            trigger.set_max_width_chars(1);
            row.append(&trigger);
            let text = cell(&entry.replacement);
            text.set_hexpand(true);
            text.set_tooltip_text(Some(&entry.replacement));
            row.append(&text);
            row
        });
        self.table.set_rows(rows.collect());
        let at = select.and_then(|trigger| entries.iter().position(|entry| entry.trigger == trigger));
        self.table.list.select_row(at.and_then(|at| self.table.list.row_at_index(at as i32)).as_ref());
        self.shown.replace(entries);
        self.table.remove.set_sensitive(at.is_some());
    }

    fn replace(&self, old: Option<&TextReplacementEntry>, new: Option<TextReplacementEntry>) {
        let mut prefs = KeyboardPrefsConfig::load();
        let trigger = new.as_ref().map(|entry| entry.trigger.clone());
        replaced(&mut prefs.text_replacements, old, new);
        if let Err(err) = prefs.save() {
            tracing::warn!("no se pudo guardar keyboard.toml: {err}");
        }
        reload_input();
        self.fill(trigger.as_deref());
    }

    /// Hoja con los dos campos: vacía para agregar, o con lo que hay para cambiarlo.
    fn edit(self: &Rc<Self>, old: Option<TextReplacementEntry>) {
        let sheet = Sheet::plain(&self.window, t("settings_keyboard.text_repl_modal_title"), 340);
        let field = |text: &str, value: Option<&String>| {
            let entry = Entry::builder().css_classes(["sharing-entry"]).hexpand(true).text(value.map_or("", String::as_str)).build();
            let line = GtkBox::builder().spacing(8).build();
            let label = title(text);
            label.set_width_request(88);
            line.append(&label);
            line.append(&field::wrap(&entry, Some(tokens::radius::BUTTON)));
            sheet.body.append(&line);
            entry
        };
        let trigger = field(t("settings_keyboard.text_repl_trigger"), old.as_ref().map(|o| &o.trigger));
        let text = field(t("settings_keyboard.text_repl_with"), old.as_ref().map(|o| &o.replacement));
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let label = if old.is_some() { "settings_keyboard.done_btn" } else { "settings_keyboard.add_btn" };
        let confirm = sheet.button(t(label), surface::Pill::Accent);
        let read = {
            let (trigger, text) = (trigger.clone(), text.clone());
            move || {
                let trigger = trigger.text().trim().to_string();
                let replacement = text.text().trim().to_string();
                // Una abreviatura es una sola palabra: se cambia al terminarla.
                let valid = !trigger.is_empty() && !replacement.is_empty() && !trigger.contains(char::is_whitespace);
                valid.then_some(TextReplacementEntry { trigger, replacement })
            }
        };
        confirm.set_sensitive(old.is_some());
        for entry in [&trigger, &text] {
            let (read, button) = (read.clone(), confirm.clone());
            let changed = button.clone();
            entry.connect_changed(move |_| changed.set_sensitive(read().is_some()));
            let confirm = button.downgrade();
            entry.connect_activate(move |_| {
                if let Some(confirm) = confirm.upgrade().filter(|c| c.is_sensitive()) {
                    confirm.emit_clicked();
                }
            });
        }
        let (me, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        confirm.connect_clicked(move |_| {
            if let (Some(me), Some(new)) = (me.upgrade(), read()) {
                me.replace(old.as_ref(), Some(new));
                crate::close_attached_modal(&dialog);
            }
        });
        sheet.present();
        trigger.grab_focus();
    }
}

// ---- Dictado ----

pub(crate) fn open_dictation_languages(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_keyboard.dictation_languages"), 360);
    sheet.body.append(&title(t("settings_keyboard.dictation_pick")));
    let search = SearchEntry::builder().placeholder_text(t("settings_keyboard.src_search")).css_classes(["sharing-search"]).build();
    sheet.body.append(&glass::input_shell(&search, 26, None));
    let list = Rc::new(ListCard::scrolling(ListOptions { header: None, min_height: 200, accent: false, selectable: false, bar: None }));
    sheet.body.append(&list.root);
    let chosen = KeyboardPrefsConfig::load().dictation_language;
    let fill = {
        let search = search.clone();
        move || {
            let wanted = sort_key(search.text().trim());
            let found = t("settings_keyboard.dictation_language_list").split('|').filter(|name| sort_key(name).contains(&wanted));
            list.set_rows(
                found
                    .map(|name| {
                        let row = GtkBox::builder().height_request(24).margin_start(10).build();
                        row.append(&inert_check(name, name == chosen));
                        row
                    })
                    .collect(),
            );
        }
    };
    fill();
    search.connect_search_changed(move |_| fill());
    sheet.inert_footer();
    sheet.present();
    search.grab_focus();
}

pub(crate) fn open_dictation_privacy(window: &ApplicationWindow) {
    let sheet = Sheet::plain(window, t("settings_keyboard.dictation_privacy_title"), 420);
    sheet.body.append(&Image::builder().icon_name("audio-input-microphone-symbolic").pixel_size(36).halign(Align::Center).build());
    let heading = title(t("settings_keyboard.dictation_privacy_title"));
    heading.set_halign(Align::Center);
    sheet.body.append(&heading);
    let text = note(t("settings_keyboard.dictation_privacy_body"));
    text.set_justify(gtk4::Justification::Center);
    text.set_xalign(0.5);
    sheet.body.append(&text);
    let done = sheet.closing_button(t("settings_keyboard.ok_btn"), surface::Pill::Accent);
    sheet.present();
    done.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(trigger: &str, replacement: &str) -> TextReplacementEntry {
        TextReplacementEntry { trigger: trigger.into(), replacement: replacement.into() }
    }

    #[test]
    fn an_abbreviation_has_a_single_text() {
        let mut entries = vec![entry("pq", "porque"), entry("omw", "voy")];
        replaced(&mut entries, None, Some(entry("pq", "por qué")));
        assert_eq!(entries, [entry("omw", "voy"), entry("pq", "por qué")]);
        replaced(&mut entries, Some(&entry("omw", "voy")), Some(entry("vc", "voy en camino")));
        assert_eq!(entries, [entry("pq", "por qué"), entry("vc", "voy en camino")]);
        replaced(&mut entries, Some(&entry("pq", "por qué")), None);
        assert_eq!(entries, [entry("vc", "voy en camino")]);
    }
}

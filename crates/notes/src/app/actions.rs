//! Las órdenes de la app: atajos, menú global y botones pasan todos por aquí.

use super::editor::commands::Mark;
use super::editor::{look, NoteView};
use super::io::ExportKind;
use super::settings::MathMode;
use super::{draw, menu, prefs, settings, sheets, write, Ui, UiRc};
use gtk4::prelude::*;
use gtk4::gio;
use malus_de_common::i18n::t;
use malus_de_common::ipc::{send_ipc_message, IpcMessage};
use notes_core::doc::{Align, Baseline, Block, Highlight, Style, View};
use notes_core::library::{By, Order, Place, DEFAULT_FOLDER};
use std::collections::HashSet;
use std::rc::Rc;

/// Qué hace falta para poder usar una orden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    Nothing,
    /// Una nota abierta.
    Note,
    /// Una nota que se pueda cambiar.
    Edit,
    /// Y además un párrafo (no una tabla ni un dibujo).
    Line,
    /// Una lista de control.
    Checks,
    /// Una carpeta que no sea la de siempre.
    Folder,
    /// Un campo de texto con el foco.
    Text,
}

type Run = Box<dyn Fn(&UiRc)>;

fn styles() -> [(&'static str, Style, &'static str); 9] {
    [
        ("style-title", Style::Title, "t"),
        ("style-heading", Style::Heading, "h"),
        ("style-subheading", Style::Subheading, "j"),
        ("style-body", Style::Body, "b"),
        ("style-mono", Style::Mono, "m"),
        ("style-bullet", Style::Bullet, "7"),
        ("style-dash", Style::Dash, "8"),
        ("style-number", Style::Number, "9"),
        ("style-check", Style::Check, "l"),
    ]
}

const MARKS: [(&str, Mark, &str); 4] =
    [("bold", Mark::Bold, "b"), ("italic", Mark::Italic, "i"), ("underline", Mark::Underline, "u"), ("strike", Mark::Strike, "")];
const ALIGNS: [(&str, Align); 4] = [("align-start", Align::Start), ("align-center", Align::Center), ("align-end", Align::End), ("align-fill", Align::Fill)];
const BASELINES: [(&str, Baseline); 3] = [("baseline-normal", Baseline::Normal), ("baseline-super", Baseline::Super), ("baseline-sub", Baseline::Sub)];

fn tell(message: IpcMessage) {
    if let Err(e) = send_ipc_message(&message) {
        tracing::warn!("El compositor no contesta: {e}");
    }
}

/// `⌘` más una tecla: llega como `Ctrl` desde el compositor, y como `Super` si no lo cambia.
fn command(rest: &str) -> Vec<String> {
    if rest.is_empty() { Vec::new() } else { vec![format!("<Control>{rest}"), format!("<Super>{rest}")] }
}

impl Ui {
    pub fn run(&self, action: &str) {
        self.app.activate_action(action, None);
    }

    fn all_actions() -> Vec<(&'static str, Needs, Vec<String>, Run)> {
        use Needs::{Checks, Edit, Folder, Line, Note, Nothing, Text};
        let mut out: Vec<(&'static str, Needs, Vec<String>, Run)> = Vec::new();
        let mut add = |name: &'static str, needs: Needs, keys: Vec<String>, f: Run| out.push((name, needs, keys, f));
        fn open(f: fn(&Ui, &str)) -> Run {
            Box::new(move |ui| {
                let id = ui.note.borrow().clone();
                if let Some(id) = id {
                    f(ui, &id);
                }
            })
        }
        fn view(f: impl Fn(&NoteView) + 'static) -> Run {
            Box::new(move |ui| f(&ui.active_view()))
        }

        add("new", Nothing, command("n"), Box::new(|ui| ui.new_note()));
        add("new-folder", Nothing, command("<Shift>n"), Box::new(|ui| ui.new_folder(false, None)));
        add("new-smart", Nothing, vec![], Box::new(|ui| ui.new_folder(true, None)));
        add("rename-folder", Folder, vec![], Box::new(|ui| {
            if let Place::Folder(id) = ui.place.borrow().clone() {
                ui.edit_folder(&id);
            }
        }));
        add("delete-folder", Folder, vec![], Box::new(|ui| {
            if let Place::Folder(id) = ui.place.borrow().clone() {
                ui.ask_delete_folder(&id);
            }
        }));
        add("pin", Edit, vec![], open(|ui, id| ui.toggle_pin(id)));
        add("lock", Note, vec![], Box::new(|ui| {
            let id = ui.note.borrow().clone();
            if let Some(id) = id {
                ui.toggle_lock_note(&id);
            }
        }));
        add("close-locked", Nothing, vec![], Box::new(|ui| ui.close_all_locked()));
        add("duplicate", Note, command("d"), open(|ui, id| ui.duplicate(id)));
        add("delete", Note, command("BackSpace"), open(|ui, id| ui.trash_note(id)));
        add("settings", Nothing, command("comma"), Box::new(|ui| prefs::show_settings(ui)));
        add("share", Note, vec![], Box::new(|ui| {
            let anchor = ui.quick_tool_anchor(&ui.shell.tools.share);
            ui.share_menu(&anchor);
        }));
        add("import", Nothing, vec![], Box::new(|ui| ui.import_notes(false)));
        add("import-markdown", Nothing, vec![], Box::new(|ui| ui.import_notes(true)));
        add("export-pdf", Note, vec![], Box::new(|ui| ui.export_note(ExportKind::Pdf)));
        add("export-markdown", Note, vec![], Box::new(|ui| ui.export_note(ExportKind::Markdown)));
        add("export-text", Note, vec![], Box::new(|ui| ui.export_note(ExportKind::Text)));
        add("print", Note, command("p"), Box::new(|ui| ui.print_note()));

        add("close", Nothing, command("w"), Box::new(|ui| ui.shell.window.close()));
        add("quit", Nothing, command("q"), Box::new(|ui| ui.app.quit()));
        add("minimize", Nothing, vec!["<Super>m".into()], Box::new(|ui| ui.shell.window.minimize()));
        add("maximize", Nothing, vec![], Box::new(|ui| {
            let w = &ui.shell.window;
            if w.is_maximized() { w.unmaximize() } else { w.maximize() }
        }));
        add("fullscreen", Nothing, vec!["<Control><Super>f".into(), "F11".into()], Box::new(|ui| {
            let w = &ui.shell.window;
            if w.is_fullscreen() { w.unfullscreen() } else { w.fullscreen() }
        }));
        add("bring-front", Nothing, vec![], Box::new(|ui| ui.shell.window.present()));
        add("hide", Nothing, vec!["<Super>h".into()], Box::new(|_| tell(IpcMessage::HideActiveWindow)));
        add("hide-others", Nothing, vec!["<Super><Alt>h".into()], Box::new(|_| tell(IpcMessage::HideOtherWindows)));
        add("about", Nothing, vec![], Box::new(|ui| ui.about()));

        // Edición: va al texto con el foco; Ctrl+C y compañía los atiende él mismo.
        add("edit-undo", Text, vec!["<Super>z".into()], Box::new(|ui| ui.edit("text.undo", NoteView::undo)));
        add("edit-redo", Text, vec!["<Super><Shift>z".into()], Box::new(|ui| ui.edit("text.redo", NoteView::redo)));
        for (name, key, target) in [
            ("edit-cut", "<Super>x", "clipboard.cut"),
            ("edit-copy", "<Super>c", "clipboard.copy"),
            ("edit-paste", "<Super>v", "clipboard.paste"),
            ("edit-select-all", "<Super>a", "selection.select-all"),
            ("edit-emoji", "<Control><Super>space", "misc.insert-emoji"),
        ] {
            add(name, Text, vec![key.into()], Box::new(move |ui| {
                if let Some(w) = ui.text_focus() {
                    let _ = w.activate_action(target, None);
                }
            }));
        }
        add("paste-plain", Edit, command("<Alt><Shift>v"), view(|v| v.paste_text(true)));
        add("copy-markdown", Note, vec![], Box::new(|ui| {
            let view = ui.active_view();
            let note = view.note();
            let blocks = note.selection_bounds().map_or_else(|| view.blocks(), |(a, b)| note.blocks_between(&a, &b));
            view.clipboard().set_text(&notes_core::markdown::write(&blocks, |_| None));
            ui.shell.toast.show(t("notes.copied"));
        }));
        add("paste-markdown", Edit, vec![], Box::new(|ui| {
            let view = ui.active_view();
            gtk4::glib::spawn_future_local(async move {
                if let Ok(Some(text)) = view.clipboard().read_text_future().await {
                    view.insert_blocks(notes_core::markdown::read(&text));
                }
            });
        }));

        // Formato.
        for (name, style, key) in styles() {
            add(name, Line, command(&format!("<Shift>{key}")), view(move |v| v.set_style(style)));
        }
        add("quote", Line, command("apostrophe"), view(NoteView::toggle_quote));
        for (name, mark, key) in MARKS {
            add(name, Edit, command(key), view(move |v| v.toggle_mark(mark)));
        }
        add("highlight", Edit, command("<Shift>e"), view(|v| {
            let last = v.note().current_marks().highlight.unwrap_or(Highlight::Purple);
            v.toggle_highlight(last);
        }));
        let mut bigger = command("plus");
        bigger.extend(command("equal"));
        add("bigger", Edit, bigger, view(|v| v.resize(1)));
        add("smaller", Edit, command("minus"), view(|v| v.resize(-1)));
        for (name, baseline) in BASELINES {
            add(name, Edit, vec![], view(move |v| v.set_baseline(baseline)));
        }
        add("copy-style", Edit, command("<Alt>c"), Box::new(|ui| {
            *ui.copied_style.borrow_mut() = Some(ui.active_view().note().current_marks());
            ui.refresh_state();
        }));
        add("paste-style", Edit, command("<Alt>v"), Box::new(|ui| {
            if let Some(marks) = ui.copied_style.borrow().clone() {
                ui.active_view().paste_marks(&marks);
            }
        }));
        add("clear-style", Edit, vec![], view(NoteView::clear_marks));
        for (name, align) in ALIGNS {
            add(name, Line, vec![], view(move |v| v.set_align(align)));
        }
        add("indent", Line, command("bracketright"), view(|v| v.change_indent(1)));
        add("outdent", Line, command("bracketleft"), view(|v| v.change_indent(-1)));
        add("checked", Checks, command("<Shift>u"), view(NoteView::toggle_checked));
        add("check-all", Checks, vec![], view(|v| v.check_all(true)));
        add("uncheck-all", Checks, vec![], view(|v| v.check_all(false)));
        add("sink-checked", Checks, vec![], view(NoteView::sink_checked));
        add("delete-checked", Checks, vec![], view(NoteView::delete_checked));
        add("item-up", Line, vec!["<Control><Super>Up".into(), "<Alt>Up".into()], view(|v| v.move_item(true)));
        add("item-down", Line, vec!["<Control><Super>Down".into(), "<Alt>Down".into()], view(|v| v.move_item(false)));
        for (name, change) in [("upper", str::to_uppercase as fn(&str) -> String), ("lower", str::to_lowercase), ("capital", capital)] {
            add(name, Edit, vec![], view(move |v| v.transform(change)));
        }
        add("table", Line, command("<Alt>t"), Box::new(|ui| ui.shell.view.insert_table()));
        add("table-text", Edit, vec![], Box::new(|ui| ui.shell.view.table_to_text()));
        add("divider", Line, command("l"), Box::new(|ui| {
            ui.shell.view.insert_objects(vec![notes_core::doc::Block::Divider]);
        }));
        add("attach", Edit, command("<Shift>a"), Box::new(|ui| ui.choose_files(false)));
        add("record", Edit, vec![], Box::new(|ui| ui.toggle_recording()));
        add("draw", Edit, vec![], Box::new(|ui| {
            if draw::is_drawing_mode() {
                ui.toggle_draw_mode(false);
            } else if ui.shell.view.blocks().iter().any(|b| matches!(b, notes_core::doc::Block::Drawing(_))) {
                ui.toggle_draw_mode(true);
            } else {
                ui.insert_drawing();
            }
        }));
        add("write", Edit, vec![], Box::new(|ui| {
            let anchor = ui.quick_tool_anchor(&ui.shell.tools.write);
            write::show(ui, &anchor);
        }));
        add("find", Note, command("f"), Box::new(|ui| ui.find_bar.open(false)));
        add("find-replace", Edit, command("<Shift>f"), Box::new(|ui| ui.find_bar.open(true)));
        add("find-next", Note, command("g"), Box::new(|ui| ui.find_bar.step(true)));
        add("find-previous", Note, command("<Shift>g"), Box::new(|ui| ui.find_bar.step(false)));
        add("browser", Nothing, command("3"), Box::new(|ui| ui.set_browser(!ui.in_browser.get())));
        add("view-list", Nothing, command("1"), Box::new(|ui| ui.set_gallery(false)));
        add("view-gallery", Nothing, command("2"), Box::new(|ui| ui.set_gallery(true)));
        for (name, view_mode) in [("attachments-large", View::Large), ("attachments-small", View::Small)] {
            add(name, Edit, vec![], Box::new(move |ui| {
                ui.shell.view.rewrite((0, 0), |blocks| {
                    for b in blocks.iter_mut() {
                        if let Block::Attachment(a) = b {
                            a.view = view_mode;
                        }
                    }
                });
            }));
        }
        for (name, mode) in [("math-insert", MathMode::Insert), ("math-suggest", MathMode::Suggest), ("math-off", MathMode::Off)] {
            add(name, Nothing, vec![], Box::new(move |ui| {
                settings::change(|s| s.math_mode = mode);
                if mode == MathMode::Off {
                    ui.math_bar.hide();
                }
                ui.refresh_state();
            }));
        }
        for (name, folded) in [("fold", true), ("unfold", false)] {
            add(name, Line, vec![], Box::new(move |ui| ui.shell.view.fold_here(folded)));
        }
        for (name, folded) in [("fold-all", true), ("unfold-all", false)] {
            add(name, Note, vec![], Box::new(move |ui| ui.shell.view.fold_all(folded)));
        }
        add("link", Edit, command("k"), Box::new(|ui| {
            let view = ui.active_view();
            let (text, url) = view.link_here();
            sheets::link(&ui.shell.parent(), &text, &url, move |text, url| {
                view.set_link(text, url);
                view.grab_focus();
            });
        }));

        // Visualización.
        add("find-list", Nothing, command("<Alt>f"), Box::new(|ui| {
            ui.shell.set_search(true);
            ui.shell.search.grab_focus();
        }));
        for (name, by) in [("sort-edited", By::Edited), ("sort-created", By::Created), ("sort-title", By::Title)] {
            add(name, Nothing, vec![], Box::new(move |ui| ui.set_order(|_| Order { by, forward: true })));
        }
        for (name, forward) in [("sort-forward", true), ("sort-backward", false)] {
            add(name, Nothing, vec![], Box::new(move |ui| ui.set_order(|o| Order { forward, ..o })));
        }
        for (name, on) in [("group-on", true), ("group-off", false)] {
            add(name, Nothing, vec![], Box::new(move |ui| {
                match ui.place.borrow().clone() {
                    Place::Folder(id) => ui.store.borrow_mut().edit_folder(&id, |f| f.by_date = Some(on)),
                    _ => settings::change(|s| s.by_date = on),
                }
                ui.rearranged();
            }));
        }
        add("toggle-sidebar", Nothing, vec!["<Control><Super>s".into()], Box::new(|ui| {
            let on = !ui.shell.sidebar.reveals_child();
            ui.shell.set_sidebar(on);
            settings::change(|s| s.sidebar = on);
            ui.refresh_state();
        }));
        add("toggle-counts", Nothing, vec![], Box::new(|ui| {
            settings::change(|s| s.counts = !s.counts);
            ui.refresh_folders();
            ui.refresh_state();
        }));
        for (name, key, step) in [("zoom-in", "period", 1), ("zoom-out", "comma", -1), ("zoom-reset", "0", 0)] {
            add(name, Nothing, command(&format!("<Shift>{key}")), Box::new(move |ui| {
                let now = settings::get().text_size;
                ui.set_text_size(if step == 0 { 1.0 } else { now + 0.1 * f64::from(step) });
            }));
        }
        out
    }

    pub fn install_actions(app: &gtk4::Application, shared: &Rc<std::cell::RefCell<super::SharedApp>>) {
        for (name, _, keys, f) in Self::all_actions() {
            let action = gio::SimpleAction::new(name, None);
            let shared = shared.clone();
            action.connect_activate(move |_, _| {
                if let Some(ui) = super::active_ui(&shared) {
                    f(&ui);
                }
            });
            app.add_action(&action);
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            app.set_accels_for_action(&format!("app.{name}"), &keys);
        }
    }

    fn set_order(&self, f: impl Fn(Order) -> Order) {
        let new = f(self.arrangement().0);
        match self.place.borrow().clone() {
            Place::Folder(id) => self.store.borrow_mut().edit_folder(&id, |f| f.order = Some(new)),
            _ => settings::change(|s| s.order = new),
        }
        self.rearranged();
    }

    pub fn set_text_size(&self, size: f64) {
        let size = (size * 10.0).round().clamp(7.0, 25.0) / 10.0;
        settings::change(|s| s.text_size = size);
        look::set(look::Look { zoom: size, ..look::now() });
        self.shell.view.queue_resize();
    }

    fn text_focus(&self) -> Option<gtk4::Widget> {
        let w = gtk4::prelude::GtkWindowExt::focus(&self.shell.window)?;
        (w.is::<gtk4::Text>() || w.is::<gtk4::TextView>()).then_some(w)
    }

    /// Deshacer y rehacer: en la nota son los suyos (también desde una celda); en un campo, los de GTK.
    fn edit(&self, other: &str, own: fn(&NoteView)) {
        match self.text_focus() {
            Some(w) if !w.is::<NoteView>() => {
                let _ = w.activate_action(other, None);
            }
            _ => own(&self.shell.view),
        }
    }

    fn about(&self) {
        malus_de_ui::about::show(
            self.shell.window.upcast_ref(),
            &malus_de_ui::about::About {
                app_id: super::APP_ID,
                title: &malus_de_common::i18n::tf("notes.menu_about", &[("app", t("notes.app_name"))]),
                name: t("notes.app_name"),
                version: &malus_de_common::i18n::tf("notes.version", &[("version", env!("CARGO_PKG_VERSION"))]),
                copyright: "Malus DE",
                logo: include_str!("../../../../data/icons/notes-logo.svg"),
            },
        );
    }

    /// Enciende y apaga cada orden según lo que haya abierto, y el menú global con ellas.
    pub fn refresh_state(&self) {
        let id = self.note.borrow().clone();
        let (open, pinned, locked, deleted) = {
            let store = self.store.borrow();
            let note = id.as_ref().and_then(|id| store.note(id));
            (note.is_some(), note.is_some_and(|n| n.pinned), note.is_some_and(|n| n.locked), note.is_some_and(|n| n.deleted.is_some()))
        };
        let view = self.active_view();
        let format = view.format();
        let edit = open && !deleted && self.shell.view.is_editable();
        let own_folder = matches!(&*self.place.borrow(), Place::Folder(id) if id != DEFAULT_FOLDER);
        let text = self.text_focus().is_some();
        let mut disabled: HashSet<String> = menu::names().into_iter().filter(|n| self.app.lookup_action(n).is_none()).map(str::to_string).collect();
        for (name, needs, ..) in needs_table() {
            let mut on = match needs {
                Needs::Nothing => true,
                Needs::Note => open,
                Needs::Edit => edit,
                Needs::Line => edit && !format.object && !view.is_cell(),
                Needs::Checks => edit && !format.object && !view.is_cell() && format.line.style == Style::Check,
                Needs::Folder => own_folder,
                Needs::Text => text,
            };
            on &= match *name {
                "edit-undo" => self.shell.view.can_undo() || !self.shell.view.has_focus(),
                "edit-redo" => self.shell.view.can_redo() || !self.shell.view.has_focus(),
                "table-text" => self.shell.view.table_line().is_some(),
                "paste-style" => self.copied_style.borrow().is_some(),
                _ => true,
            };
            if !on {
                disabled.insert((*name).to_string());
            }
            if let Some(a) = self.app.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                if a.is_enabled() != on {
                    a.set_enabled(on);
                }
            }
        }
        for b in [&self.shell.tools.format, &self.shell.tools.write, &self.shell.tools.attach] {
            b.set_sensitive(edit);
        }
        for b in [&self.shell.tools.share, &self.shell.tools.more, &self.shell.tools.overflow] {
            b.set_sensitive(open);
        }

        let mut on: HashSet<String> = HashSet::new();
        let mut mark = |name: &str, is: bool| {
            if is {
                on.insert(name.to_string());
            }
        };
        if open {
            for (name, style, _) in styles() {
                mark(name, !format.object && format.line.style == style);
            }
            mark("quote", format.line.quote);
            for (name, m, _) in MARKS {
                mark(name, m.is_on(&format.marks));
            }
            mark("highlight", format.marks.highlight.is_some());
            for (name, b) in BASELINES {
                mark(name, format.marks.baseline == b);
            }
            for (name, a) in ALIGNS {
                mark(name, format.line.align == a);
            }
        }
        let (order, by_date) = self.arrangement();
        mark("sort-edited", order.by == By::Edited);
        mark("sort-created", order.by == By::Created);
        mark("sort-title", order.by == By::Title);
        mark(if order.forward { "sort-forward" } else { "sort-backward" }, true);
        mark(if by_date { "group-on" } else { "group-off" }, true);
        let s = settings::get();
        mark(if s.gallery { "view-gallery" } else { "view-list" }, true);
        mark("math-insert", s.math_mode == MathMode::Insert);
        mark("math-suggest", s.math_mode == MathMode::Suggest);
        mark("math-off", s.math_mode == MathMode::Off);
        mark("browser", self.in_browser.get());
        // Mientras se dibuja se apagan formato, lista de control y tabla (ADR 0029).
        let drawing = draw::is_drawing_mode();
        if drawing {
            for b in [&self.shell.tools.format, &self.shell.tools.check, &self.shell.tools.table] {
                b.set_sensitive(false);
            }
        }
        self.menu.set_state(menu::MenuState {
            disabled,
            on,
            sidebar: s.sidebar,
            counts: s.counts,
            pinned,
            locked,
            window_title: t("notes.app_name").to_string(),
        });
    }
}

/// Lo que necesita cada orden, sin rehacer sus funciones en cada tecla.
fn needs_table() -> &'static [(&'static str, Needs)] {
    static TABLE: std::sync::OnceLock<Vec<(&'static str, Needs)>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| Ui::all_actions().into_iter().map(|(name, needs, ..)| (name, needs)).collect())
}

/// Primera letra de cada palabra en mayúscula.
fn capital(text: &str) -> String {
    let mut start = true;
    text.chars()
        .flat_map(|c| {
            let up = start && c.is_alphabetic();
            start = !c.is_alphanumeric() && c != '\'' && c != '’';
            if up { c.to_uppercase().collect::<Vec<_>>() } else { c.to_lowercase().collect() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitals() {
        assert_eq!(capital("el NIÑO d'or, ñu-ñu"), "El Niño D'or, Ñu-Ñu");
    }

    #[test]
    fn every_action_is_unique() {
        let names: Vec<_> = Ui::all_actions().into_iter().map(|(n, ..)| n).collect();
        let unique: HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
    }
}

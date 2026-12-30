//! Los menús de la ventana: el «…» de la lista, de una carpeta y de la nota, y el del botón derecho.

use super::widgets::Menu;
use super::{settings, sheets, Ui};
use gtk4::prelude::*;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::surface::Pill;
use notes_core::library::{By, Order, Place, DEFAULT_FOLDER};
use notes_core::when;

const BYS: [(By, &str); 3] = [(By::Edited, "notes.sort_edited"), (By::Created, "notes.sort_created"), (By::Title, "notes.sort_title")];

/// Cómo se llaman los dos sentidos de un orden.
pub fn directions(by: By) -> (&'static str, &'static str) {
    if by == By::Title {
        (t("notes.sort_az"), t("notes.sort_za"))
    } else {
        (t("notes.sort_forward"), t("notes.sort_backward"))
    }
}

impl Ui {
    /// «Ordenar por» y «Agrupar por fecha» de un sitio. Los de una carpeta pueden ser los predeterminados.
    fn arrange_menu(&self, m: &Menu, place: &Place) {
        let s = settings::get();
        let id = match place {
            Place::Folder(id) => Some(id.clone()),
            _ => None,
        };
        let (own_order, own_group) = id.as_ref().and_then(|id| self.store.borrow().folder(id).map(|f| (f.order, f.by_date))).unwrap_or_default();
        let order = own_order.unwrap_or(s.order);
        let set_order = {
            let (me, id) = (self.me.clone(), id.clone());
            move |order: Option<Order>| {
                let Some(ui) = me.upgrade() else { return };
                match &id {
                    Some(id) => ui.store.borrow_mut().edit_folder(id, |f| f.order = order),
                    None => settings::change(|s| s.order = order.unwrap_or_default()),
                }
                ui.rearranged();
            }
        };
        m.sub(t("notes.sort_by"), "", false, |sub| {
            if id.is_some() {
                let name = BYS.iter().find(|(b, _)| *b == s.order.by).map_or("", |(_, k)| t(k));
                let f = set_order.clone();
                sub.item(&tf("notes.default_is", &[("value", name)]), "", own_order.is_none(), move || f(None));
            }
            for (by, key) in BYS {
                let f = set_order.clone();
                let on = order.by == by && (id.is_none() || own_order.is_some());
                sub.item(t(key), "", on, move || f(Some(Order { by, forward: true })));
            }
            sub.sep();
            let (one, two) = directions(order.by);
            for (text, forward) in [(one, true), (two, false)] {
                let f = set_order.clone();
                sub.item(text, "", order.forward == forward, move || f(Some(Order { forward, ..order })));
            }
        });
        let set_group = {
            let (me, id) = (self.me.clone(), id.clone());
            move |on: Option<bool>| {
                let Some(ui) = me.upgrade() else { return };
                match &id {
                    Some(id) => ui.store.borrow_mut().edit_folder(id, |f| f.by_date = on),
                    None => settings::change(|s| s.by_date = on.unwrap_or(true)),
                }
                ui.rearranged();
            }
        };
        m.sub(t("notes.group_by_date"), "", false, |sub| {
            if id.is_some() {
                let f = set_group.clone();
                let value = t(if s.by_date { "notes.on" } else { "notes.off" });
                sub.item(&tf("notes.default_is", &[("value", value)]), "", own_group.is_none(), move || f(None));
            }
            let now = own_group.or((id.is_none()).then_some(s.by_date));
            for (key, on) in [("notes.on", true), ("notes.off", false)] {
                let f = set_group.clone();
                sub.item(t(key), "", now == Some(on), move || f(Some(on)));
            }
        });
    }

    pub fn rearranged(&self) {
        self.flush();
        self.refresh_list();
        self.refresh_state();
    }

    pub fn list_menu(&self, anchor: &gtk4::Button) {
        let m = Menu::new();
        let gallery = settings::get().gallery;
        m.action(&self.app, t(if gallery { "notes.view_list" } else { "notes.view_gallery" }), if gallery { "list" } else { "gallery" }, if gallery { "view-list" } else { "view-gallery" });
        m.sep();
        self.arrange_menu(&m, &self.place.borrow().clone());
        m.sep();
        m.action(&self.app, t("notes.menu_browser"), "attach", "browser");
        m.popup(anchor, None);
    }

    pub fn folder_menu(&self, place: &Place, anchor: &impl IsA<gtk4::Widget>, at: Option<(f64, f64)>) {
        let m = Menu::new();
        match place {
            Place::Trash => {
                let me = self.me.clone();
                m.item(t("notes.empty_trash"), "trash", false, move || {
                    if let Some(ui) = me.upgrade() {
                        ui.ask_empty_trash();
                    }
                });
            }
            Place::All => self.arrange_menu(&m, place),
            Place::Folder(id) => {
                if id != DEFAULT_FOLDER {
                    let smart = self.store.borrow().folder(id).is_some_and(|f| f.smart.is_some());
                    let (me, own) = (self.me.clone(), id.clone());
                    m.item(t(if smart { "notes.smart_edit" } else { "notes.menu_rename_folder" }), "", false, move || {
                        if let Some(ui) = me.upgrade() {
                            ui.edit_folder(&own);
                        }
                    });
                    let (me, own) = (self.me.clone(), id.clone());
                    m.item(t("notes.menu_delete_folder"), "", false, move || {
                        if let Some(ui) = me.upgrade() {
                            ui.ask_delete_folder(&own);
                        }
                    });
                    m.sep();
                }
                self.arrange_menu(&m, place);
                let others = self.store.borrow().folders().iter().filter(|f| f.id != DEFAULT_FOLDER).map(|f| f.id.clone()).collect::<Vec<_>>();
                if let Some(at) = others.iter().position(|o| o == id).filter(|_| others.len() > 1) {
                    m.sep();
                    for (key, to) in [("notes.folder_up", at.checked_sub(1)), ("notes.folder_down", (at + 1 < others.len()).then_some(at + 1))] {
                        let Some(other) = to.and_then(|i| others.get(i)).cloned() else { continue };
                        let (me, own) = (self.me.clone(), id.clone());
                        m.item(t(key), "", false, move || {
                            let Some(ui) = me.upgrade() else { return };
                            let to = ui.store.borrow().folders().iter().position(|f| f.id == other);
                            if let Some(to) = to {
                                ui.store.borrow_mut().move_folder(&own, to);
                            }
                            ui.refresh_folders();
                            ui.flush();
                        });
                    }
                }
            }
        }
        m.popup(anchor, at);
    }

    /// Las órdenes de una nota de la lista.
    pub fn row_menu(&self, id: &str, anchor: &impl IsA<gtk4::Widget>, at: (f64, f64)) {
        let m = Menu::new();
        self.note_items(&m, id);
        m.popup(anchor, Some(at));
    }

    fn note_items(&self, m: &Menu, id: &str) {
        let Some((pinned, deleted, folder)) = self.store.borrow().note(id).map(|n| (n.pinned, n.deleted.is_some(), n.folder.clone())) else { return };
        let run = |f: fn(&Ui, &str)| {
            let (me, id) = (self.me.clone(), id.to_string());
            move || {
                if let Some(ui) = me.upgrade() {
                    f(&ui, &id);
                }
            }
        };
        if deleted {
            m.item(t("notes.restore"), "", false, run(|ui, id| {
                let next = ui.neighbour(id);
                ui.store.borrow_mut().restore(id);
                ui.after_leaving(id, next);
            }));
            self.move_items(m, id, "", "folder");
            m.sep();
            m.item(t("notes.erase"), "trash", false, run(|ui, id| ui.trash_note(id)));
            return;
        }
        m.item(t(if pinned { "notes.unpin" } else { "notes.pin" }), "pinned", false, run(|ui, id| ui.toggle_pin(id)));
        let locked = self.store.borrow().note(id).is_some_and(|n| n.locked);
        m.item(t(if locked { "notes.unlock_note" } else { "notes.lock_note" }), if locked { "unlocked" } else { "locked" }, false, {
            let (me, id) = (self.me.clone(), id.to_string());
            move || {
                if let Some(ui) = me.upgrade() {
                    ui.toggle_lock_note(&id);
                }
            }
        });
        m.item(t("notes.duplicate"), "", false, run(|ui, id| ui.duplicate(id)));
        self.move_items(m, id, &folder, "folder");
        m.sep();
        m.item(t("notes.menu_delete_note"), "trash", false, run(|ui, id| ui.trash_note(id)));
    }

    fn move_items(&self, m: &Menu, id: &str, now: &str, icon: &str) {
        let folders = self.real_folders();
        m.sub(t("notes.move_to"), icon, false, |sub| {
            for (folder, name) in folders {
                let (me, id, to) = (self.me.clone(), id.to_string(), folder.clone());
                let b = sub.item(&name, "folder", folder == now, move || {
                    if let Some(ui) = me.upgrade() {
                        ui.move_note(&id, &to);
                    }
                });
                b.set_sensitive(folder != now);
            }
            sub.sep();
            let (me, id) = (self.me.clone(), id.to_string());
            sub.item(t("notes.menu_new_folder"), "new-folder", false, move || {
                if let Some(ui) = me.upgrade() {
                    ui.new_folder(false, Some(id.clone()));
                }
            });
        });
    }

    /// El «…» de la barra de la nota, con la estructura exacta de macOS 26 Tahoe:
    /// Fijar / Bloquear arriba, separador, y luego Buscar (único con lupa), Mover a ▸,
    /// Notas recientes ▸, Resultados de los cálculos ▸, Visualización de adjuntos ▸ y Eliminar.
    pub fn note_menu(&self, anchor: &gtk4::Button) {
        let Some(id) = self.note.borrow().clone() else { return };
        let m = Menu::new();
        m.set_width(244);
        self.fill_note_actions(&m, &id, false);
        m.popup(anchor, None);
    }

    /// Menú `»` de desbordamiento en Nota rápida cuando la ventana es estrecha:
    /// Herramientas de escritura, Compartir… y Acciones de la nota ▸.
    pub fn quick_overflow_menu(&self, anchor: &gtk4::Button) {
        let Some(id) = self.note.borrow().clone() else { return };
        let edit = self.store.borrow().note(&id).is_some_and(|n| n.deleted.is_none()) && self.shell.view.is_editable();
        let m = Menu::new();
        m.set_width(226);

        let me = self.me.clone();
        let b = m.item(t("notes.write_title"), "write", false, move || {
            if let Some(ui) = me.upgrade() {
                let target = ui.quick_tool_anchor(&ui.shell.tools.write);
                super::write::show(&ui, &target);
            }
        });
        b.set_sensitive(edit);

        let me = self.me.clone();
        m.item(t("notes.menu_share"), "share", false, move || {
            if let Some(ui) = me.upgrade() {
                let target = ui.quick_tool_anchor(&ui.shell.tools.share);
                ui.share_menu(&target);
            }
        });

        m.sub(t("notes.quick_note_actions"), "more", false, |sub| {
            sub.set_width(248);
            self.fill_note_actions(sub, &id, true);
        });
        m.popup(anchor, None);
    }

    fn fill_note_actions(&self, m: &Menu, id: &str, quick: bool) {
        let Some((pinned, locked, deleted, folder, has_attachments)) = self.store.borrow().note(id).map(|n| {
            let has_att = n.blocks().iter().any(|b| matches!(b, notes_core::doc::Block::Attachment(_)));
            (n.pinned, n.locked, n.deleted.is_some(), n.folder.clone(), has_att)
        }) else {
            return;
        };

        if deleted {
            self.note_items(m, id);
            return;
        }

        let run = |f: fn(&Ui, &str)| {
            let (me, id) = (self.me.clone(), id.to_string());
            move || {
                if let Some(ui) = me.upgrade() {
                    f(&ui, &id);
                }
            }
        };

        m.item(
            t(if pinned { "notes.unpin" } else { "notes.pin" }),
            if quick { "pinned" } else { "" },
            false,
            run(|ui, id| ui.toggle_pin(id)),
        );
        m.item(
            t(if locked { "notes.unlock_note" } else { "notes.lock_note" }),
            if quick {
                if locked { "unlocked" } else { "locked" }
            } else {
                ""
            },
            false,
            {
                let (me, id) = (self.me.clone(), id.to_string());
                move || {
                    if let Some(ui) = me.upgrade() {
                        ui.toggle_lock_note(&id);
                    }
                }
            },
        );
        m.sep();

        m.action(&self.app, t("notes.menu_find_note"), "search", "find");

        if !quick {
            let folders = self.real_folders();
            m.sub(t("notes.move_to"), "", false, |sub| {
                for (f_id, name) in folders {
                    let (me, nid, to) = (self.me.clone(), id.to_string(), f_id.clone());
                    let b = sub.item(&name, "", false, move || {
                        if let Some(ui) = me.upgrade() {
                            ui.move_note(&nid, &to);
                        }
                    });
                    b.set_sensitive(f_id != folder);
                }
            });
        }

        let recent = self.recent();
        let can_back = self.can_go_back();
        let can_fwd = self.can_go_forward();
        m.sub(t("notes.recent"), "", false, |sub| {
            let me = self.me.clone();
            let b = sub.item_with_shortcut(t("notes.recent_prev"), "⌥⌘{", move || {
                if let Some(ui) = me.upgrade() {
                    ui.go_history(-1);
                }
            });
            b.set_sensitive(can_back);
            let me = self.me.clone();
            let b = sub.item_with_shortcut(t("notes.recent_next"), "⌥⌘}", move || {
                if let Some(ui) = me.upgrade() {
                    ui.go_history(1);
                }
            });
            b.set_sensitive(can_fwd);
            if !recent.is_empty() {
                sub.sep();
                for (note, title) in recent {
                    let me = self.me.clone();
                    sub.item(&title, "list", false, move || {
                        if let Some(ui) = me.upgrade() {
                            ui.reveal(&note);
                        }
                    });
                }
            }
            sub.sep();
            let me = self.me.clone();
            sub.item(t("notes.recent_clear"), "", false, move || {
                if let Some(ui) = me.upgrade() {
                    ui.clear_history();
                }
            });
        });

        let math_mode = settings::get().math_mode;
        m.sub(t("notes.menu_math"), "", false, |sub| {
            for (key, act, mode) in [
                ("notes.menu_math_insert", "math-insert", settings::MathMode::Insert),
                ("notes.menu_math_suggest", "math-suggest", settings::MathMode::Suggest),
                ("notes.menu_math_off", "math-off", settings::MathMode::Off),
            ] {
                let me = self.me.clone();
                sub.item(t(key), "", math_mode == mode, move || {
                    if let Some(ui) = me.upgrade() {
                        ui.run(act);
                    }
                });
            }
        });

        let att_sub = m.sub(t("notes.file_size"), "", false, |sub| {
            sub.action(&self.app, t("notes.view_attachments_small"), "", "attachments-small");
            sub.action(&self.app, t("notes.view_attachments_large"), "", "attachments-large");
        });
        if quick && !has_attachments {
            att_sub.set_sensitive(false);
        }

        m.item(
            t("notes.menu_delete_note"),
            if quick { "trash" } else { "" },
            false,
            run(|ui, id| ui.trash_note(id)),
        );
    }

    /// Las últimas notas editadas.
    fn recent(&self) -> Vec<(String, String)> {
        let store = self.store.borrow();
        let mut notes: Vec<_> = store.notes().filter(|n| n.deleted.is_none()).collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.modified));
        notes.iter().take(8).map(|n| (n.id.clone(), super::rows::title_of(n))).collect()
    }

    /// Abre una nota esté donde esté.
    pub fn reveal(&self, id: &str) {
        if !self.rows_have(id) {
            let folder = self.store.borrow().note(id).map(|n| n.folder.clone());
            let Some(folder) = folder else { return };
            self.go(Place::Folder(folder));
            while !self.rows_have(id) && self.list_rows.borrow().iter().filter(|(r, _)| r.id().is_some()).count() >= self.limit.get() {
                self.limit.set(self.limit.get() * 2);
                self.refresh_list();
            }
        }
        self.open_note(Some(id));
        self.shell.view.grab_focus();
    }

    pub fn toggle_pin(&self, id: &str) {
        let pinned = self.store.borrow().note(id).is_some_and(|n| n.pinned);
        self.store.borrow_mut().set_pinned(id, !pinned);
        self.refresh_folders();
        self.refresh_list();
        self.refresh_state();
        self.flush();
    }

    fn choices(&self) -> sheets::Choices {
        sheets::Choices { tags: self.store.borrow().all_tags(), folders: self.real_folders() }
    }

    fn taken_names(&self, but: Option<&str>) -> Vec<String> {
        let store = self.store.borrow();
        let others = store.folders().iter().filter(|f| f.id != DEFAULT_FOLDER && Some(f.id.as_str()) != but).map(|f| f.name.clone());
        others.chain([self.folder_name(DEFAULT_FOLDER), t("notes.trash").to_string()]).collect()
    }

    /// Carpeta nueva; `note` se mete en ella.
    pub fn new_folder(&self, smart: bool, note: Option<String>) {
        let me = self.me.clone();
        sheets::folder(&self.shell.parent(), None, smart, self.choices(), self.taken_names(None), move |name, smart| {
            let Some(ui) = me.upgrade() else { return };
            let is_smart = smart.is_some();
            let id = ui.store.borrow_mut().add_folder(name, smart);
            ui.refresh_folders();
            match &note {
                Some(note) if !is_smart => ui.move_note(note, &id),
                _ => {
                    ui.go(Place::Folder(id));
                    ui.focus_folders();
                }
            }
            ui.flush();
        });
    }

    pub fn edit_folder(&self, id: &str) {
        let Some(now) = self.store.borrow().folder(id).cloned() else { return };
        let (me, id) = (self.me.clone(), id.to_string());
        sheets::folder(&self.shell.parent(), Some(&now), now.smart.is_some(), self.choices(), self.taken_names(Some(&id)), move |name, smart| {
            let Some(ui) = me.upgrade() else { return };
            ui.store.borrow_mut().edit_folder(&id, |f| {
                f.name = name.to_string();
                f.smart = smart;
            });
            ui.save();
            ui.refresh_folders();
            ui.refresh_list();
            ui.flush();
        });
    }

    pub fn ask_delete_folder(&self, id: &str) {
        let name = self.folder_name(id);
        let smart = self.store.borrow().folder(id).is_some_and(|f| f.smart.is_some());
        let (me, id) = (self.me.clone(), id.to_string());
        let body = if smart { t("notes.delete_smart_body") } else { t("notes.delete_folder_body") };
        sheets::confirm(&self.shell.parent(), &tf("notes.delete_folder_title", &[("name", &name)]), body, t("notes.menu_delete_folder"), Pill::Destructive, move || {
            let Some(ui) = me.upgrade() else { return };
            ui.save();
            let here = *ui.place.borrow() == Place::Folder(id.clone());
            ui.store.borrow_mut().remove_folder(&id, when::now());
            if here {
                ui.go(Place::Folder(DEFAULT_FOLDER.into()));
            }
            ui.refresh_folders();
            ui.refresh_list();
            ui.flush();
        });
    }

    fn ask_empty_trash(&self) {
        let me = self.me.clone();
        sheets::confirm(&self.shell.parent(), t("notes.empty_trash_title"), t("notes.erase_body"), t("notes.empty_trash"), Pill::Destructive, move || {
            let Some(ui) = me.upgrade() else { return };
            let ids: Vec<String> = ui.store.borrow().notes().filter(|n| n.deleted.is_some()).map(|n| n.id.clone()).collect();
            let open = ui.note.borrow().clone().filter(|n| ids.contains(n));
            ids.iter().for_each(|id| ui.store.borrow_mut().erase(id));
            ui.after_leaving(&open.unwrap_or_default(), None);
        });
    }
}

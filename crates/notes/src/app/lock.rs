//! Notas bloqueadas: pantalla de desbloqueo, contraseña maestra y huella opcional (Fase 5, ADR 0029).

use super::{settings, widgets, Ui};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Label, Orientation, PasswordEntry};
use malus_de_common::i18n::t;
use malus_de_ui::surface::Pill;
use notes_core::crypto::{self, MasterKey};
use notes_core::when;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub struct LockGate {
    root: GtkBox,
    entry: PasswordEntry,
    error: Label,
    bio_btn: Button,
}

impl LockGate {
    pub fn new(ui: &Weak<Ui>) -> Rc<Self> {
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .halign(Align::Center)
            .valign(Align::Center)
            .width_request(320)
            .build();
        let icon = widgets::image("locked", 44);
        icon.add_css_class("nt-dim");
        root.append(&icon);
        root.append(&widgets::label(t("notes.lock_title"), "nt-dialog-title"));
        let prompt = widgets::para(t("notes.lock_prompt"), "nt-dim", 38);
        prompt.set_justify(gtk4::Justification::Center);
        root.append(&prompt);

        let entry = PasswordEntry::builder().placeholder_text(t("notes.lock_password")).show_peek_icon(true).build();
        let shell = malus_de_ui::glass::input_shell(&entry, 34, None);
        root.append(&shell);

        let error = widgets::label("", "nt-error");
        error.set_visible(false);
        root.append(&error);

        let (unlock_pill, unlock_btn) = malus_de_ui::button::pill(t("notes.lock_unlock"), Pill::Accent);
        let (bio_pill, bio_btn) = malus_de_ui::button::pill(t("notes.lock_fingerprint"), Pill::Soft);
        bio_pill.set_visible(false);
        let row = GtkBox::builder().spacing(8).halign(Align::Center).build();
        row.append(&unlock_pill);
        row.append(&bio_pill);
        root.append(&row);

        let gate = Rc::new(Self { root, entry, error, bio_btn });

        let attempt = {
            let (u, g) = (ui.clone(), Rc::downgrade(&gate));
            move || {
                let (Some(ui), Some(gate)) = (u.upgrade(), g.upgrade()) else { return };
                let pwd = gate.entry.text().to_string();
                if pwd.is_empty() {
                    return;
                }
                let dir = ui.store.borrow().dir().to_path_buf();
                match crypto::unlock_password(&dir, &pwd) {
                    Ok(master) => {
                        gate.entry.set_text("");
                        gate.error.set_visible(false);
                        ui.set_unlocked_key(Some(master));
                        ui.load_note();
                    }
                    Err(_) => {
                        gate.error.set_label(t("notes.lock_wrong"));
                        gate.error.set_visible(true);
                        gate.entry.select_region(0, -1);
                    }
                }
            }
        };
        let a = attempt.clone();
        gate.entry.connect_activate(move |_| a());
        unlock_btn.connect_clicked(move |_| attempt());

        let (u, g) = (ui.clone(), Rc::downgrade(&gate));
        gate.bio_btn.connect_clicked(move |_| {
            let (Some(ui), Some(gate)) = (u.upgrade(), g.upgrade()) else { return };
            let (tx, rx) = async_channel::bounded::<malus_de_biometrics::Event>(8);
            let watch = malus_de_biometrics::watch(malus_de_biometrics::Purpose::Passwords, move |ev| {
                let _ = tx.try_send(ev);
            });
            let (u2, g2) = (Rc::downgrade(&ui), Rc::downgrade(&gate));
            gtk4::glib::spawn_future_local(async move {
                let _hold = watch;
                while let Ok(ev) = rx.recv().await {
                    match ev {
                        malus_de_biometrics::Event::Match => {
                            if let Some(ui) = u2.upgrade() {
                                if let Some(key) = ui.cached_bio_key() {
                                    ui.set_unlocked_key(Some(key));
                                    ui.load_note();
                                }
                            }
                            break;
                        }
                        malus_de_biometrics::Event::NoMatch => {
                            if let Some(gate) = g2.upgrade() {
                                gate.error.set_label(t("notes.lock_wrong"));
                                gate.error.set_visible(true);
                            }
                        }
                        malus_de_biometrics::Event::TooMany => break,
                        _ => {}
                    }
                }
            });
        });

        gate
    }

    pub fn widget(&self) -> &GtkBox {
        &self.root
    }

    pub fn prepare(&self, has_bio: bool) {
        self.entry.set_text("");
        self.error.set_visible(false);
        if let Some(p) = self.bio_btn.parent() {
            p.set_visible(has_bio);
        }
        self.entry.grab_focus();
    }
}

/// Pide crear una contraseña para notas bloqueadas, o cambiarla si ya existe.
pub fn ask_password_setup(ui: &Rc<Ui>, on_done: impl Fn(MasterKey) + 'static) {
    let dir = ui.store.borrow().dir().to_path_buf();
    let changing = crypto::has_password(&dir);
    let parent = ui.shell.parent();
    let dialog = gtk4::Window::builder()
        .transient_for(&parent.window)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .default_width(380)
        .css_classes(["nt-dialog", "malus-modal"])
        .build();

    let root = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(18).margin_bottom(18).margin_start(20).margin_end(20).build();
    root.append(&widgets::label(t(if changing { "notes.lock_change" } else { "notes.lock_setup_title" }), "nt-dialog-title"));
    root.append(&widgets::para(t("notes.lock_setup_body"), "nt-dialog-text", 44));

    let cur_entry = PasswordEntry::builder().placeholder_text(t("notes.lock_current")).show_peek_icon(true).build();
    if changing {
        root.append(&malus_de_ui::glass::input_shell(&cur_entry, 32, None));
    }
    let p1 = PasswordEntry::builder().placeholder_text(t(if changing { "notes.lock_new" } else { "notes.lock_password" })).show_peek_icon(true).build();
    let p2 = PasswordEntry::builder().placeholder_text(t("notes.lock_confirm")).show_peek_icon(true).build();
    root.append(&malus_de_ui::glass::input_shell(&p1, 32, None));
    root.append(&malus_de_ui::glass::input_shell(&p2, 32, None));

    let err = widgets::label("", "nt-error");
    err.set_visible(false);
    root.append(&err);

    let (c_pill, c_btn) = malus_de_ui::button::pill(t("common.cancel"), Pill::Soft);
    let (ok_pill, ok_btn) = malus_de_ui::button::pill(t("notes.find_done"), Pill::Accent);
    let row = GtkBox::builder().spacing(8).halign(Align::End).margin_top(6).build();
    row.append(&c_pill);
    row.append(&ok_pill);
    root.append(&row);

    let d = dialog.clone();
    c_btn.connect_clicked(move |_| d.close());

    let on_done = Rc::new(RefCell::new(Some(Box::new(on_done) as Box<dyn Fn(MasterKey)>)));
    let submit = {
        let (d, dir, cur, p1, p2, err, on_done) = (dialog.clone(), dir, cur_entry, p1.clone(), p2.clone(), err, on_done);
        move || {
            let a = p1.text().to_string();
            let b = p2.text().to_string();
            if a.chars().count() < 4 {
                err.set_label(t("notes.lock_short"));
                err.set_visible(true);
                return;
            }
            if a != b {
                err.set_label(t("notes.lock_mismatch"));
                err.set_visible(true);
                return;
            }
            let res = if changing {
                crypto::change_password(&dir, &cur.text(), &a)
            } else {
                crypto::setup_password(&dir, &a)
            };
            match res {
                Ok(key) => {
                    d.close();
                    if let Some(f) = on_done.borrow_mut().take() {
                        f(key);
                    }
                }
                Err(_) => {
                    err.set_label(t("notes.lock_wrong"));
                    err.set_visible(true);
                }
            }
        }
    };
    let s = submit.clone();
    p2.connect_activate(move |_| s());
    ok_btn.connect_clicked(move |_| submit());

    dialog.set_child(Some(&root));
    parent.scrim.present(&dialog);
}

impl Ui {
    pub fn set_unlocked_key(&self, key: Option<MasterKey>) {
        if let Some(k) = &key {
            if settings::get().lock_biometrics {
                *self.bio_key.borrow_mut() = Some(k.clone());
            }
        }
        *self.master_key.borrow_mut() = key;
    }

    pub fn cached_bio_key(&self) -> Option<MasterKey> {
        self.bio_key.borrow().clone()
    }

    pub fn toggle_lock_note(self: &Rc<Self>, id: &str) {
        self.save();
        let locked = self.store.borrow().note(id).is_some_and(|n| n.locked);
        let have_key = self.master_key.borrow().clone();
        if let Some(key) = have_key {
            let res = if locked {
                self.store.borrow_mut().unlock_note(id, &key, when::now())
            } else {
                self.store.borrow_mut().lock_note(id, &key, when::now())
            };
            if let Err(e) = res {
                self.shell.toast.show(&e.to_string());
                return;
            }
            self.refresh_folders();
            self.refresh_list();
            self.load_note();
            self.flush();
            return;
        }
        let dir = self.store.borrow().dir().to_path_buf();
        if !crypto::has_password(&dir) {
            let (me, nid) = (self.me.clone(), id.to_string());
            ask_password_setup(self, move |key| {
                if let Some(ui) = me.upgrade() {
                    ui.set_unlocked_key(Some(key));
                    ui.toggle_lock_note(&nid);
                }
            });
        } else {
            // Ya hay contraseña: abrir la pantalla de desbloqueo si está bloqueada, o pedirla.
            self.shell.editor.set_visible_child_name("locked");
            self.lock_gate.prepare(self.cached_bio_key().is_some());
        }
    }

    pub fn close_all_locked(&self) {
        self.save();
        self.set_unlocked_key(None);
        self.load_note();
        self.flush();
        self.shell.toast.show(t("notes.lock_closed_all"));
    }
}

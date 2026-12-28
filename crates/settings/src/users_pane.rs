//! Usuarios y grupos: la lista de cuentas, quién entra sin contraseña y los servidores de cuentas. Lo que hay y cómo
//! se cambia, en [`crate::users`]; las hojas, en [`crate::users_sheets`].

use crate::sharing_pane::in_background;
use crate::sharing_sheets::{help, note, rows, select_row};
use crate::users::{self, Snapshot, User};
use crate::users_sheets::{self as sheets, Done};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Label, Orientation, PolicyType, ScrolledWindow, Widget};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::{button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const USERS_PANEL_ID: &str = "users";

const PICTURE: i32 = 32;

struct Pane {
    window: ApplicationWindow,
    /// Donde va la tarjeta de las cuentas, que se rehace si cambian.
    accounts: GtkBox,
    autologin: Rc<Select>,
    autologin_note: Label,
    /// Las cuentas del selector, después de «Desactivado».
    choices: RefCell<Vec<String>>,
    shown: RefCell<Option<Snapshot>>,
    busy: Cell<bool>,
}

pub fn create_users_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let content = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    let accounts = GtkBox::builder().orientation(Orientation::Vertical).build();
    content.append(&accounts);

    let actions = GtkBox::builder().spacing(8).halign(Align::End).margin_end(10).margin_bottom(20).build();
    let (wrap, add_group) = button::pill(t("settings_users.add_group_btn"), surface::Pill::Soft);
    actions.append(&wrap);
    let (wrap, add_user) = button::pill(t("settings_users.add_user_btn"), surface::Pill::Soft);
    actions.append(&wrap);
    content.append(&actions);

    let autologin = Select::new(&[t("settings_users.status_off")], 0);
    let autologin_row = select_row(t("settings_users.autologin_label"), &autologin);
    let autologin_note = note("");
    autologin_note.set_visible(false);
    autologin_note.set_max_width_chars(60);
    if let Some(text) = autologin_row.first_child().and_downcast::<GtkBox>() {
        text.append(&autologin_note);
    }
    let (wrap, edit_servers) = button::pill(t("settings_users.edit_btn"), surface::Pill::Soft);
    content.append(&rows(&[autologin_row, list::row(t("settings_users.network_account_server"), None, &wrap)]));
    let footer = help(t("settings_users.help_body"));
    footer.set_halign(Align::End);
    footer.set_margin_top(8);
    content.append(&footer);

    let pane = Rc::new(Pane {
        window: window.clone(),
        accounts,
        autologin,
        autologin_note,
        choices: RefCell::default(),
        shown: RefCell::default(),
        busy: Cell::new(false),
    });
    let me = Rc::downgrade(&pane);
    add_group.connect_clicked(move |_| {
        if let Some(pane) = me.upgrade() {
            sheets::show_add_group(&pane.window, pane.done());
        }
    });
    let me = Rc::downgrade(&pane);
    add_user.connect_clicked(move |_| {
        if let Some(pane) = me.upgrade() {
            sheets::show_add_user(&pane.window, &pane.snapshot(), pane.done());
        }
    });
    let me = Rc::downgrade(&pane);
    edit_servers.connect_clicked(move |_| {
        if let Some(pane) = me.upgrade() {
            sheets::show_servers(&pane.window);
        }
    });
    let me = Rc::downgrade(&pane);
    pane.autologin.connect_changed(move |index| {
        if let Some(pane) = me.upgrade() {
            pane.set_autologin(index as usize);
        }
    });
    pane.refresh();
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&content).build();
    // El panel vive lo que su función de refresco.
    (scrolled, Rc::new(move || pane.refresh()))
}

impl Pane {
    fn snapshot(&self) -> Snapshot {
        self.shown.borrow().clone().unwrap_or_default()
    }

    fn done(self: &Rc<Self>) -> Done {
        let me = Rc::downgrade(self);
        Rc::new(move || {
            if let Some(pane) = me.upgrade() {
                // La imagen puede haber cambiado aunque lo demás siga igual.
                pane.shown.replace(None);
                pane.refresh();
                crate::refresh_profile_card();
            }
        })
    }

    fn refresh(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        in_background(users::load, move |snapshot| {
            if let Some(pane) = me.upgrade() {
                pane.fill(snapshot);
            }
        });
    }

    fn fill(self: &Rc<Self>, snapshot: Snapshot) {
        if self.shown.borrow().as_ref() == Some(&snapshot) {
            return;
        }
        // Si no, el foco de una fila que desaparece salta a «Buscar».
        if gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|focus| focus.is_ancestor(&self.accounts)) {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&Widget>);
        }
        while let Some(child) = self.accounts.first_child() {
            self.accounts.remove(&child);
        }
        let mut lines: Vec<GtkBox> = snapshot.users.iter().map(|user| self.user_row(user)).collect();
        lines.extend(snapshot.groups.iter().map(|group| {
            let count = match group.members.len() {
                0 => t("settings_users.group_no_members").to_string(),
                1 => t("settings_users.group_one_member").to_string(),
                n => tf("settings_users.group_many_members", &[("n", &n.to_string())]),
            };
            let icon = sheets::picture_of("sharing-group-symbolic", PICTURE);
            let group = group.clone();
            self.row(&icon, &group.name.clone(), &count, "settings_users.group_details_tooltip", move |pane| {
                sheets::show_group(&pane.window, &group, &pane.snapshot(), pane.done());
            })
        }));
        let state = t(if snapshot.guest { "settings_users.status_on" } else { "settings_users.status_off" });
        let icon = sheets::guest_picture(PICTURE);
        lines.push(self.row(&icon, t("settings_users.guest_user"), state, "settings_users.guest_details_tooltip", |pane| {
            sheets::show_guest(&pane.window, &pane.snapshot(), pane.done());
        }));
        self.accounts.append(&rows(&lines));
        self.fill_autologin(&snapshot);
        self.shown.replace(Some(snapshot));
    }

    fn user_row(self: &Rc<Self>, user: &User) -> GtkBox {
        let picture = sheets::picture_button(&self.window, user, PICTURE, &self.done());
        let user = user.clone();
        self.row(&picture, &user.full_name.clone(), user.role.text(), "settings_users.user_details_tooltip", move |pane| {
            sheets::show_user(&pane.window, &user, &pane.snapshot(), pane.done());
        })
    }

    fn row(self: &Rc<Self>, picture: &impl IsA<Widget>, name: &str, about: &str, tooltip: &str, open: impl Fn(&Rc<Self>) + 'static) -> GtkBox {
        let info = button::info(t(tooltip));
        info.update_property(&[gtk4::accessible::Property::Label(&format!("{}: {name}", t(tooltip)))]);
        let row = list::row(name, Some(about), &info);
        row.set_spacing(8);
        row.prepend(picture);
        info.set_valign(Align::Center);
        let me = Rc::downgrade(self);
        info.connect_clicked(move |_| {
            if let Some(pane) = me.upgrade() {
                open(&pane);
            }
        });
        row
    }

    // ---- Entrar sin contraseña ----

    fn fill_autologin(&self, snapshot: &Snapshot) {
        // Quien solo comparte carpetas no puede entrar.
        let people: Vec<&User> = snapshot.users.iter().filter(|user| user.role != users::Role::Sharing).collect();
        let current = snapshot.autologin.as_ref().and_then(|name| people.iter().position(|user| user.name == *name));
        let names = std::iter::once(t("settings_users.status_off").to_string()).chain(people.iter().map(|user| user.full_name.clone()));
        self.autologin.set_items(names.collect(), current.map_or(0, |index| index as u32 + 1));
        self.autologin.set_sensitive(snapshot.can_autologin && !self.busy.get());
        self.choices.replace(people.iter().map(|user| user.name.clone()).collect());
        let about = match (snapshot.can_autologin, current, snapshot.encrypted) {
            (false, ..) => Some("settings_users.autologin_unsupported"),
            (true, Some(_), _) => Some("settings_users.autologin_keyring"),
            (true, None, true) => Some("settings_users.autologin_encrypted"),
            _ => None,
        };
        self.autologin_note.set_label(about.map(t).unwrap_or_default());
        self.autologin_note.set_visible(about.is_some());
    }

    fn set_autologin(self: &Rc<Self>, index: usize) {
        if self.busy.replace(true) {
            return;
        }
        self.autologin.set_sensitive(false);
        let user = index.checked_sub(1).and_then(|index| self.choices.borrow().get(index).cloned());
        let me = Rc::downgrade(self);
        in_background(
            move || users::set_autologin(user.as_deref()),
            move |outcome| {
                let Some(pane) = me.upgrade() else { return };
                pane.busy.set(false);
                // Vuelve a leerse: si se canceló, el selector tiene que volver a lo que había.
                (pane.done())();
                if let Err(failure) = outcome {
                    sheets::show_failure(&pane.window, t("settings_users.err_autologin_title"), failure);
                }
            },
        );
    }
}

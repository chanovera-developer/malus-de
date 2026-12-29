//! Las hojas de Usuarios y grupos: la ficha de una cuenta, su contraseña, agregarla y eliminarla, el grupo, el
//! invitado y los servidores de cuentas. Con las medidas de macOS Tahoe.

use crate::avatar_editor;
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::sharing::{self, Failure, Outcome};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{heading, inert_row, list_row, note, rows, select_row, title, ListCard, ListOptions, Sheet, INSET};
use crate::users::{self, Group, Home, Role, Snapshot, User};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, DrawingArea, Entry, Image, Label, Orientation, SizeGroup, SizeGroupMode};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{avatar, button, list, paint, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WIDTH: i32 = 549;
const PICTURE: i32 = 64;
/// Lo menos que mide un botón del pie.
const BUTTON: i32 = 78;

/// Lo que hay que hacer cuando cambian las cuentas.
pub(crate) type Done = Rc<dyn Fn()>;

/// Enseña por qué falló algo. Cerrar la petición de contraseña no es un fallo.
pub(crate) fn show_failure(window: &ApplicationWindow, title: &str, failure: Failure) {
    let text = match failure {
        Failure::Cancelled => return,
        Failure::Message(text) => text,
        Failure::NeedsPassword | Failure::NotAnnounced => String::new(),
    };
    show_mac_alert(window, title, &text);
}

/// Hace el trabajo de una hoja: mientras tanto no se puede repetir y, si sale bien, se cierra.
fn finish(window: &ApplicationWindow, sheet: &gtk4::Window, go: &Button, error: &'static str, done: &Done, work: impl FnOnce() -> Outcome + Send + 'static) {
    go.set_sensitive(false);
    let (window, sheet, go, done) = (window.clone(), sheet.clone(), go.clone(), done.clone());
    in_background(work, move |outcome| {
        go.set_sensitive(true);
        // También si falla: puede haberse hecho una parte.
        done();
        match outcome {
            Ok(()) => crate::close_attached_modal(&sheet),
            Err(failure) => show_failure(&window, t(error), failure),
        }
    });
}

/// Fila «título — campo». El campo no se resalta al elegirlo: como en macOS, solo aparece el cursor.
pub(crate) fn field_row(name: &str, placeholder: &str, text: &str, secret: bool) -> (GtkBox, Entry) {
    let (row, entry) = crate::vpn_l2tp::field_row(name, placeholder, text, secret);
    // El estilo de los campos del sistema deja fuera los que llevan «flat».
    entry.remove_css_class("malus-field-quiet");
    entry.add_css_class("flat");
    entry.add_css_class("users-field");
    (row, entry)
}

/// Lleva a un campo que falta por rellenar, en rojo hasta que se escribe en él.
fn point_out(entry: &Entry) {
    entry.add_css_class("error");
    entry.error_bell();
    entry.grab_focus();
}

/// Cancelar y el botón principal, los dos del ancho del mayor.
fn footer(sheet: &Sheet, action: &str) -> (Button, Button) {
    let (cancel, go) = (sheet.closing_button(t("common.cancel"), surface::Pill::Soft), sheet.button(action, surface::Pill::Accent));
    let same = SizeGroup::new(SizeGroupMode::Horizontal);
    for button in [&cancel, &go] {
        button.set_width_request(BUTTON);
        same.add_widget(button);
    }
    (cancel, go)
}

fn pill_row(text: &str, action: &str) -> (GtkBox, Button) {
    let (wrap, button) = button::pill(action, surface::Pill::Soft);
    button.add_css_class("sharing-button");
    (list::row(text, None, &wrap), button)
}

fn switch_row(text: &str, about: Option<&str>, on: bool) -> (GtkBox, MacSwitch) {
    let switch = MacSwitch::new(on);
    (list::row(text, about, switch.widget()), switch)
}

/// La imagen de una cuenta, que al pulsarla se cambia.
pub(crate) fn picture_button(window: &ApplicationWindow, user: &User, size: i32, done: &Done) -> Button {
    let button = Button::builder()
        .child(&avatar::new(&user.name, &user.full_name, &user.home, size))
        .has_frame(false)
        .css_classes(["avatar-circle"])
        .tooltip_text(t("settings_users.picture_title"))
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let (window, user, done) = (window.clone(), user.clone(), done.clone());
    button.connect_clicked(move |button| {
        let (button, shown, done) = (button.downgrade(), user.clone(), done.clone());
        avatar_editor::show(&window, &user, move || {
            if let Some(button) = button.upgrade() {
                button.set_child(Some(&avatar::new(&shown.name, &shown.full_name, &shown.home, size)));
            }
            done();
        });
    });
    button
}

/// El círculo gris con un icono de quien no tiene imagen propia.
pub(crate) fn picture_of(icon: &str, size: i32) -> Image {
    Image::builder()
        .icon_name(icon)
        .pixel_size(size * 6 / 10)
        .width_request(size)
        .height_request(size)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["avatar-guest"])
        .build()
}

/// La silueta de la cuenta de invitado.
pub(crate) fn guest_picture(size: i32) -> DrawingArea {
    let area = DrawingArea::builder().content_width(size).content_height(size).halign(Align::Center).valign(Align::Center).build();
    area.set_draw_func(|area, cr, w, _| {
        let side = f64::from(w);
        let ink = paint::foreground(area);
        let oval = |x: f64, y: f64, rx: f64, ry: f64, alpha: f64| {
            let _ = cr.save();
            cr.translate(x * side, y * side);
            cr.scale(rx * side, ry * side);
            cr.new_sub_path();
            cr.arc(0.0, 0.0, 1.0, 0.0, std::f64::consts::TAU);
            let _ = cr.restore();
            cr.set_source_rgba(ink.r, ink.g, ink.b, alpha);
            let _ = cr.fill();
        };
        oval(0.5, 0.5, 0.5, 0.5, 0.2);
        oval(0.5, 0.375, 0.165, 0.195, 0.55);
        oval(0.5, 0.81, 0.3, 0.155, 0.55);
    });
    area
}

// ---- Ficha -------------------------------------------------------------------------------

pub(crate) fn show_user(window: &ApplicationWindow, user: &User, snapshot: &Snapshot, done: Done) {
    let sheet = Sheet::new(window, &user.full_name, WIDTH);
    sheet.body.append(&picture_button(window, user, PICTURE, &done));

    let (name_row, name) = field_row(t("settings_users.full_name"), t("settings_users.full_name"), &user.full_name, false);
    let (account_row, _) = list::value_row(t("settings_users.account_name"), &user.name);
    let (password_row, password) =
        pill_row(t("settings_users.password"), t(if user.is_me() { "settings_users.change_btn" } else { "settings_users.reset_btn" }));
    sheet.body.append(&rows(&[name_row, account_row, password_row]));
    let (parent, target, refresh) = (window.clone(), user.clone(), done.clone());
    password.connect_clicked(move |_| {
        if target.is_me() {
            show_own_password(&parent, refresh.clone());
        } else {
            show_reset_password(&parent, &target);
        }
    });

    // Siempre tiene que quedar alguien que administre.
    let admins = snapshot.users.iter().filter(|u| u.role == Role::Admin).count();
    let locked = match user.role {
        Role::Admin if user.is_me() => Some("settings_users.admin_self"),
        Role::Admin if admins < 2 => Some("settings_users.err_last_admin"),
        _ => None,
    };
    let (admin_row, admin) = switch_row(t("settings_users.allow_admin"), locked.map(t), user.role == Role::Admin);
    admin.set_sensitive(locked.is_none());
    if user.role != Role::Sharing {
        sheet.body.append(&rows(&[admin_row]));
    }

    sheet.help(t("settings_users.help_user"));
    if !user.is_me() {
        let delete = sheet.left_button(t("settings_users.delete_user_btn"));
        // Quitar al último que administra dejaría el equipo sin nadie que lo haga.
        delete.set_sensitive(locked.is_none());
        let (parent, dialog, target, refresh) = (window.clone(), sheet.dialog.clone(), user.clone(), done.clone());
        delete.connect_clicked(move |_| show_delete(&parent, &dialog, &target, refresh.clone()));
    }
    let (cancel, ok) = footer(&sheet, t("settings_wifi.ok_short"));
    submit_with(&[&name], &ok);
    let (parent, dialog, before) = (window.clone(), sheet.dialog.clone(), user.clone());
    ok.connect_clicked(move |ok| {
        if users::clean_full_name(&name.text()).is_empty() {
            return point_out(&name);
        }
        let full = Some(users::clean_full_name(&name.text())).filter(|full| *full != before.full_name);
        let role = Some(admin.is_active()).filter(|on| *on != (before.role == Role::Admin));
        if full.is_none() && role.is_none() {
            return crate::close_attached_modal(&dialog);
        }
        let account = before.name.clone();
        finish(&parent, &dialog, ok, "settings_users.err_change_title", &done, move || users::edit(&account, full.as_deref(), role));
    });
    sheet.present();
    cancel.grab_focus();
}

// ---- Contraseñas --------------------------------------------------------------------------

/// Los campos para poner una contraseña: la nueva, sus requisitos, repetirla y la pista.
struct PasswordFields {
    new: Entry,
    verify: Entry,
    hint: Entry,
    shortest: usize,
}

impl PasswordFields {
    fn new(label: &str, placeholder: &str, shortest: usize) -> (Rc<Self>, Vec<GtkBox>) {
        let (new_row, new) = field_row(label, placeholder, "", true);
        let (verify_row, verify) = field_row(t("settings_users.verify"), t("settings_users.verify"), "", true);
        let (hint_row, hint) = field_row(t("settings_users.hint"), t("settings_users.hint"), "", false);
        add_note(&hint_row, t("settings_users.recommended"));

        let needs = list::empty_row();
        let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();
        column.append(&note(t("settings_users.requirements")));
        let line = GtkBox::builder().spacing(4).build();
        let mark = Image::builder().icon_name("window-close-symbolic").pixel_size(10).css_classes(["users-mark"]).build();
        line.append(&mark);
        line.append(&note(&tf("settings_users.requirement_length", &[("n", &shortest.to_string())])));
        column.append(&line);
        needs.append(&column);
        new.connect_changed(move |entry| {
            let enough = entry.text().chars().count() >= shortest;
            mark.set_icon_name(Some(if enough { "object-select-symbolic" } else { "window-close-symbolic" }));
        });
        (Rc::new(Self { new, verify, hint, shortest }), vec![new_row, needs, verify_row, hint_row])
    }

    /// La contraseña, si está completa y las dos coinciden; si no, lo marca y lo dice.
    fn password(&self, window: &ApplicationWindow) -> Option<String> {
        if self.new.text().chars().count() < self.shortest {
            point_out(&self.new);
            return None;
        }
        if self.verify.text().is_empty() {
            point_out(&self.verify);
            return None;
        }
        if self.new.text() == self.verify.text() {
            return Some(self.new.text().to_string());
        }
        self.verify.add_css_class("error");
        show_mac_alert(window, t("settings_users.err_mismatch_title"), t("settings_users.err_mismatch"));
        None
    }
}

/// Una explicación debajo del título de una fila con campo.
fn add_note(row: &GtkBox, text: &str) {
    let Some(name) = row.first_child() else { return };
    row.remove(&name);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
    column.append(&name);
    let about = note(text);
    about.set_wrap(false);
    column.append(&about);
    row.prepend(&column);
    if let Some(entry) = row.last_child() {
        entry.set_valign(Align::Start);
    }
}

/// Que «Intro» en un campo haga lo mismo que el botón.
fn submit_with(entries: &[&Entry], go: &Button) {
    for entry in entries {
        let go = go.downgrade();
        entry.connect_activate(move |_| {
            if let Some(go) = go.upgrade().filter(|go| go.is_sensitive()) {
                go.emit_clicked();
            }
        });
    }
}

/// Cambia la contraseña propia: pide la anterior y no hace falta administrar el equipo.
pub(crate) fn show_own_password(window: &ApplicationWindow, done: Done) {
    let sheet = Sheet::new(window, t("settings_users.change_password"), WIDTH);
    let (old_row, old) = field_row(t("settings_users.old_password"), t("settings_users.old_password"), "", true);
    let (fields, new_rows) = PasswordFields::new(t("settings_users.new_password"), t("settings_users.new_password"), users::own_shortest());
    let all: Vec<GtkBox> = std::iter::once(old_row).chain(new_rows).collect();
    sheet.body.append(&rows(&all));
    fields.hint.set_text(&users::own_hint());
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft).set_width_request(BUTTON);
    let go = sheet.button(t("settings_users.change_password"), surface::Pill::Accent);
    submit_with(&[&old, &fields.new, &fields.verify, &fields.hint], &go);
    let (parent, dialog, first) = (window.clone(), sheet.dialog.clone(), old.clone());
    go.connect_clicked(move |go| {
        if first.text().is_empty() {
            return point_out(&first);
        }
        let Some(new) = fields.password(&parent) else { return };
        let (old, hint) = (first.text().to_string(), fields.hint.text().to_string());
        go.set_sensitive(false);
        let (parent, dialog, go, done) = (parent.clone(), dialog.clone(), go.clone(), done.clone());
        in_background(
            move || users::change_own_password(&old, &new, &hint),
            move |outcome| {
                go.set_sensitive(true);
                match outcome {
                    Ok(()) => {
                        done();
                        crate::close_attached_modal(&dialog);
                    }
                    Err(text) => show_mac_alert(&parent, t("settings_users.err_password_title"), &text),
                }
            },
        );
    });
    sheet.present();
    old.grab_focus();
}

/// Pone otra contraseña a la cuenta de otra persona.
fn show_reset_password(window: &ApplicationWindow, user: &User) {
    let sheet = Sheet::new(window, t("settings_users.reset_password"), WIDTH);
    let (fields, new_rows) = PasswordFields::new(t("settings_users.new_password"), t("settings_users.new_password"), users::SHORTEST);
    sheet.body.append(&rows(&new_rows));
    if user.role != Role::Sharing {
        let about = note(&tf("settings_users.reset_keyring", &[("name", &user.full_name)]));
        about.set_margin_start(INSET);
        about.set_margin_end(INSET);
        sheet.body.append(&about);
    }
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft).set_width_request(BUTTON);
    let go = sheet.button(t("settings_users.reset_password"), surface::Pill::Accent);
    submit_with(&[&fields.new, &fields.verify, &fields.hint], &go);
    let first = fields.new.clone();
    let (parent, dialog, name) = (window.clone(), sheet.dialog.clone(), user.name.clone());
    go.connect_clicked(move |go| {
        let Some(new) = fields.password(&parent) else { return };
        let (name, hint) = (name.clone(), fields.hint.text().to_string());
        let nothing: Done = Rc::new(|| {});
        finish(&parent, &dialog, go, "settings_users.err_password_title", &nothing, move || users::reset_password(&name, &new, &hint));
    });
    sheet.present();
    first.grab_focus();
}

// ---- Agregar ------------------------------------------------------------------------------

pub(crate) fn show_add_user(window: &ApplicationWindow, snapshot: &Snapshot, done: Done) {
    let sheet = Sheet::new(window, t("settings_users.add_user_title"), WIDTH);
    let role = Rc::new(Cell::new(Role::Standard));
    let kinds = ["settings_users.kind_admin", "settings_users.kind_standard", "settings_users.kind_sharing"].map(t);
    let (fields, password_rows) = PasswordFields::new(t("settings_users.password"), t("settings_users.required"), users::SHORTEST);
    let hint_row = password_rows.last().cloned();
    let (account_row, account) = field_row(t("settings_users.account_name"), t("settings_users.account_name"), "", false);
    add_note(&account_row, t("settings_users.account_name_note"));
    let account_note = account_row.first_child().and_then(|column| column.last_child());
    let (chosen, account_row_kind) = (role.clone(), account_note);
    let kind = Select::new(&kinds, 1);
    kind.connect_changed(move |index| {
        let kind = Role::ALL[index as usize];
        chosen.set(kind);
        // Quien solo comparte no tiene carpeta de inicio ni pantalla donde ver la pista.
        for widget in [account_row_kind.as_ref(), hint_row.as_ref().map(|row| row.upcast_ref())].into_iter().flatten() {
            widget.set_visible(kind != Role::Sharing);
        }
    });
    let kind_row = select_row(t("settings_users.new_account"), &kind);
    let (full_row, full) = field_row(t("settings_users.full_name"), t("settings_users.full_name"), "", false);
    let all: Vec<GtkBox> = [kind_row, full_row, account_row].into_iter().chain(password_rows).collect();
    sheet.body.append(&rows(&all));

    // El nombre de la cuenta sale del completo hasta que se escribe otro.
    let own = Rc::new(Cell::new(false));
    let writing = Rc::new(Cell::new(false));
    let (target, by_hand, busy) = (account.downgrade(), own.clone(), writing.clone());
    full.connect_changed(move |full| {
        let Some(account) = target.upgrade().filter(|_| !by_hand.get()) else { return };
        busy.set(true);
        account.set_text(&users::suggest_name(&full.text()));
        busy.set(false);
    });
    account.connect_changed(move |account| {
        if !writing.get() {
            own.set(!account.text().is_empty());
        }
        if account.text().is_empty() || users::valid_name(&account.text()) {
            account.remove_css_class("error");
        } else {
            account.add_css_class("error");
        }
    });

    sheet.help(t("settings_users.help_add_user"));
    let (_, go) = footer(&sheet, t("settings_users.create_user"));
    submit_with(&[&full, &account, &fields.new, &fields.verify, &fields.hint], &go);
    let taken: Vec<String> = snapshot.users.iter().map(|u| u.name.clone()).chain(snapshot.groups.iter().map(|g| g.name.clone())).collect();
    let (parent, dialog, whole) = (window.clone(), sheet.dialog.clone(), full.clone());
    go.connect_clicked(move |go| {
        let name = account.text().to_string();
        if users::clean_full_name(&whole.text()).is_empty() {
            return point_out(&whole);
        }
        if !users::valid_name(&name) {
            return point_out(&account);
        }
        if taken.contains(&name) {
            account.add_css_class("error");
            return show_mac_alert(&parent, t("settings_users.err_create_title"), t("settings_users.err_exists"));
        }
        let Some(password) = fields.password(&parent) else { return };
        let (role, full, hint) = (role.get(), whole.text().to_string(), fields.hint.text().to_string());
        finish(&parent, &dialog, go, "settings_users.err_create_title", &done, move || users::create(role, &name, &full, &password, &hint));
    });
    sheet.present();
    full.grab_focus();
}

// ---- Eliminar -----------------------------------------------------------------------------

/// Antes de eliminar una cuenta pregunta qué hacer con su carpeta de inicio.
fn show_delete(window: &ApplicationWindow, parent: &gtk4::Window, user: &User, done: Done) {
    let sheet = Sheet::plain(window, t("settings_users.delete_user"), 420);
    let ask = title(&tf("settings_users.delete_ask", &[("name", &user.full_name)]));
    ask.add_css_class("users-ask");
    sheet.body.append(&ask);
    let about = note(t(if user.role == Role::Sharing { "settings_users.delete_sharing_body" } else { "settings_users.delete_body" }));
    sheet.body.append(&about);
    let home = Rc::new(Cell::new(Home::Archive));
    if user.role != Role::Sharing {
        let options = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).margin_top(4).build();
        let mut first: Option<CheckButton> = None;
        for (kind, text, about) in [
            (Home::Archive, "settings_users.home_archive", "settings_users.home_archive_desc"),
            (Home::Keep, "settings_users.home_keep", "settings_users.home_keep_desc"),
            (Home::Erase, "settings_users.home_erase", "settings_users.home_erase_desc"),
        ] {
            let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
            texts.append(&title(t(text)));
            texts.append(&note(&tf(about, &[("home", &user.home)])));
            let option = CheckButton::builder().child(&texts).css_classes(["menubar-check", "sharing-check"]).active(first.is_none()).build();
            option.set_group(first.as_ref());
            let chosen = home.clone();
            option.connect_toggled(move |option| {
                if option.is_active() {
                    chosen.set(kind);
                }
            });
            options.append(&option);
            first.get_or_insert(option);
        }
        sheet.body.append(&options);
    }
    let cancel = sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let go = sheet.button(t("settings_users.delete_user"), surface::Pill::Destructive);
    let (window, dialog, parent, name) = (window.clone(), sheet.dialog.clone(), parent.clone(), user.name.clone());
    go.connect_clicked(move |go| {
        go.set_sensitive(false);
        let (name, home) = (name.clone(), home.get());
        let (window, dialog, parent, go, done) = (window.clone(), dialog.clone(), parent.clone(), go.clone(), done.clone());
        in_background(
            move || users::delete(&name, home),
            move |outcome| {
                go.set_sensitive(true);
                match outcome {
                    Ok(()) => {
                        crate::close_attached_modal(&dialog);
                        crate::close_attached_modal(&parent);
                        done();
                    }
                    Err(failure) => show_failure(&window, t("settings_users.err_delete_title"), failure),
                }
            },
        );
    });
    sheet.present();
    cancel.grab_focus();
}

// ---- Grupos -------------------------------------------------------------------------------

pub(crate) fn show_add_group(window: &ApplicationWindow, done: Done) {
    let sheet = Sheet::new(window, t("settings_users.add_group_title"), WIDTH);
    let (row, name) = field_row(t("settings_users.full_name"), t("settings_users.full_name"), "", false);
    sheet.body.append(&rows(&[row]));
    // Linux no admite cualquier nombre: se enseña el que va a tener.
    let about = note(t("settings_users.group_name_note"));
    about.set_margin_start(INSET);
    sheet.body.append(&about);
    sheet.help(t("settings_users.help_group"));
    let (_, go) = footer(&sheet, t("settings_users.create_group"));
    name.connect_changed(move |entry| {
        let system = users::suggest_name(&entry.text());
        about.set_label(&match system.as_str() {
            "" => t("settings_users.group_name_note").to_string(),
            name => tf("settings_users.group_name_preview", &[("name", name)]),
        });
    });
    submit_with(&[&name], &go);
    let (parent, dialog, entry) = (window.clone(), sheet.dialog.clone(), name.clone());
    go.connect_clicked(move |go| {
        let group = users::suggest_name(&entry.text());
        if group.is_empty() {
            return point_out(&entry);
        }
        finish(&parent, &dialog, go, "settings_users.err_group_title", &done, move || users::add_group(&group));
    });
    sheet.present();
    name.grab_focus();
}

pub(crate) fn show_group(window: &ApplicationWindow, group: &Group, snapshot: &Snapshot, done: Done) {
    let sheet = Sheet::new(window, &group.name, WIDTH);
    let (name_row, _) = list::value_row(t("settings_users.group_name"), &group.name);
    sheet.body.append(&rows(&[name_row]));
    let members = heading(t("settings_users.group_members"));
    members.set_margin_top(6);
    sheet.body.append(&members);
    let mut switches = Vec::new();
    let mut lines = Vec::new();
    for user in &snapshot.users {
        let (row, switch) = switch_row(&user.full_name, None, group.members.contains(&user.name));
        let picture = avatar::new(&user.name, &user.full_name, &user.home, 24);
        row.set_spacing(10);
        row.prepend(&picture);
        lines.push(row);
        switches.push((user.name.clone(), switch));
    }
    sheet.body.append(&rows(&lines));
    sheet.help(t("settings_users.help_group"));
    let delete = sheet.left_button(t("settings_users.delete_group_btn"));
    let (parent, dialog, name, refresh) = (window.clone(), sheet.dialog.clone(), group.name.clone(), done.clone());
    delete.connect_clicked(move |delete| {
        let (parent, dialog, name, refresh, delete) = (parent.clone(), dialog.clone(), name.clone(), refresh.clone(), delete.clone());
        let window = parent.clone();
        show_mac_confirm(
            &window,
            &tf("settings_users.delete_group_ask", &[("name", &name)]),
            t("settings_users.delete_group_body"),
            t("settings_users.delete_short"),
            surface::Pill::Destructive,
            move || {
                let name = name.clone();
                finish(&parent, &dialog, &delete, "settings_users.err_group_title", &refresh, move || users::delete_group(&name));
            },
        );
    });
    let (cancel, ok) = footer(&sheet, t("settings_wifi.ok_short"));
    let (parent, dialog, before) = (window.clone(), sheet.dialog.clone(), group.clone());
    ok.connect_clicked(move |ok| {
        // Los que no salen en la lista (cuentas de un servidor, por ejemplo) se quedan.
        let shown = |name: &String| switches.iter().any(|(user, _)| user == name);
        let mut now: Vec<String> = before.members.iter().filter(|name| !shown(name)).cloned().collect();
        now.extend(switches.iter().filter(|(_, switch)| switch.is_active()).map(|(name, _)| name.clone()));
        let same = now.len() == before.members.len() && now.iter().all(|name| before.members.contains(name));
        if same {
            return crate::close_attached_modal(&dialog);
        }
        let group = before.name.clone();
        finish(&parent, &dialog, ok, "settings_users.err_group_title", &done, move || users::set_members(&group, &now));
    });
    sheet.present();
    cancel.grab_focus();
}

// ---- Invitado -----------------------------------------------------------------------------

pub(crate) fn show_guest(window: &ApplicationWindow, snapshot: &Snapshot, done: Done) {
    let sheet = Sheet::new(window, t("settings_users.guest_user"), WIDTH);
    sheet.body.append(&guest_picture(PICTURE));
    let (name_row, _) = list::value_row(t("settings_users.user_name"), t("settings_users.guest_user"));
    sheet.body.append(&rows(&[name_row]));
    let (enter_row, enter) = switch_row(t("settings_users.guest_allow"), Some(t("settings_users.guest_allow_desc")), snapshot.guest);
    let web_row = inert_row(t("settings_users.guest_web"), None, false, true);
    let about = (!snapshot.shares).then(|| t("settings_users.guest_shares_off"));
    let (shares_row, shares) = switch_row(t("settings_users.guest_shares"), about, snapshot.guest_shares);
    shares.set_sensitive(snapshot.shares);
    sheet.body.append(&rows(&[enter_row]));
    sheet.body.append(&rows(&[web_row, shares_row]));
    sheet.help(t("settings_users.help_guest"));
    let (cancel, ok) = footer(&sheet, t("settings_wifi.ok_short"));
    let (parent, dialog) = (window.clone(), sheet.dialog.clone());
    let before = (snapshot.guest, snapshot.guest_shares);
    ok.connect_clicked(move |ok| {
        let now = (enter.is_active(), shares.is_active());
        if now == before {
            return crate::close_attached_modal(&dialog);
        }
        finish(&parent, &dialog, ok, "settings_users.err_guest_title", &done, move || {
            if now.0 != before.0 {
                users::set_guest(now.0)?;
            }
            if now.1 != before.1 {
                sharing::set_guest_access(now.1)?;
            }
            Ok(())
        });
    });
    sheet.present();
    cancel.grab_focus();
}

// ---- Servidores de cuentas ----------------------------------------------------------------

pub(crate) fn show_servers(window: &ApplicationWindow) {
    let sheet = Sheet::new(window, t("settings_users.servers_title"), WIDTH);
    sheet.body.append(&heading(t("settings_users.servers_title")));
    let table = Rc::new(ListCard::new(ListOptions { header: None, min_height: 58, accent: true, selectable: true, bar: Some(false) }));
    let empty = Label::builder().label(t("settings_users.servers_none")).css_classes(["mui-row-subtitle"]).height_request(34).build();
    table.list.set_placeholder(Some(&empty));
    sheet.body.append(&table.root);
    sheet.help(t("settings_users.help_servers"));
    let finished = sheet.closing_button(t("settings_general.sharing_done"), surface::Pill::Accent);

    let found: Rc<RefCell<Vec<String>>> = Rc::default();
    let refresh: Done = {
        let (table, found) = (Rc::downgrade(&table), found.clone());
        Rc::new(move || {
            let (table, found) = (table.clone(), found.clone());
            in_background(users::servers, move |servers| {
                let Some(table) = table.upgrade() else { return };
                table.set_rows(servers.iter().map(|name| list_row(None, name, 28)).collect());
                table.remove.set_sensitive(false);
                found.replace(servers);
            });
        })
    };
    let remove = table.remove.downgrade();
    table.list.connect_row_selected(move |_, row| {
        if let Some(remove) = remove.upgrade() {
            remove.set_sensitive(row.is_some());
        }
    });
    let (parent, again) = (window.clone(), refresh.clone());
    table.add.connect_clicked(move |_| show_join(&parent, again.clone()));
    let (parent, again, listed) = (window.clone(), refresh.clone(), table.list.downgrade());
    table.remove.connect_clicked(move |_| {
        let row = listed.upgrade().and_then(|list| list.selected_row()).map(|row| row.index() as usize);
        let Some(domain) = row.and_then(|index| found.borrow().get(index).cloned()) else { return };
        let (inside, again) = (parent.clone(), again.clone());
        let ask = tf("settings_users.server_leave_ask", &[("name", &domain)]);
        let body = t("settings_users.server_leave_body");
        show_mac_confirm(&parent, &ask, body, t("settings_users.server_leave"), surface::Pill::Destructive, move || {
            let (domain, window, again) = (domain.clone(), inside.clone(), again.clone());
            in_background(
                move || users::leave_server(&domain),
                move |outcome| {
                    again();
                    if let Err(failure) = outcome {
                        show_failure(&window, t("settings_users.err_server_title"), failure);
                    }
                },
            );
        });
    });
    refresh();
    sheet.present();
    finished.grab_focus();
    // La lista vive mientras la hoja esté abierta.
    let keep = RefCell::new(Some(table));
    sheet.dialog.connect_unmap(move |_| drop(keep.take()));
}

fn show_join(window: &ApplicationWindow, done: Done) {
    let sheet = Sheet::new(window, t("settings_users.server_add"), WIDTH - 60);
    let (server_row, server) = field_row(t("settings_users.server_address"), "ad.example.com", "", false);
    let (user_row, user) = field_row(t("settings_users.server_user"), "Administrator", "", false);
    let (password_row, password) = field_row(t("settings_users.password"), t("settings_users.required"), "", true);
    sheet.body.append(&rows(&[server_row, user_row, password_row]));
    let about = note(t(if sharing::installed("realm") { "settings_users.server_note" } else { "settings_users.server_install_note" }));
    about.set_margin_start(INSET);
    about.set_margin_end(INSET);
    sheet.body.append(&about);
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft).set_width_request(BUTTON);
    let go = sheet.button(t("settings_users.server_join"), surface::Pill::Accent);
    submit_with(&[&server, &user, &password], &go);
    let (parent, dialog, first) = (window.clone(), sheet.dialog.clone(), server.clone());
    go.connect_clicked(move |go| {
        if let Some(empty) = [&first, &user, &password].into_iter().find(|entry| entry.text().trim().is_empty()) {
            return point_out(empty);
        }
        let (domain, account, secret) = (first.text().trim().to_string(), user.text().trim().to_string(), password.text().to_string());
        finish(&parent, &dialog, go, "settings_users.err_server_title", &done, move || users::join_server(&domain, &account, &secret));
    });
    sheet.present();
    server.grab_focus();
}

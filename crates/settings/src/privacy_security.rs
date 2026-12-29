//! La parte de Seguridad de Privacidad y seguridad: el cifrado del disco, los accesorios con cable, las
//! actualizaciones de seguridad, el modo hermético y «Avanzado…».

use crate::mac_dialogs::show_mac_confirm;
use crate::privacy_pane::{banner, change, on_off, page, Navigate, Refresh};
use crate::privacy_permissions::{BLUE, GRAY};
use crate::privacy_system::{self as system, Disk, Switch};
use crate::sharing::Failure;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{note, rows, select_row, title, Sheet, INSET};
use crate::users_sheets::{field_row, show_failure};
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Label, Orientation, ScrolledWindow};
use malus_de_common::config::{AccessoryPolicy, PrivacyConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) const DISK: &str = "privacy-disk";
pub(crate) const ACCESSORIES: &str = "privacy-accessories";
pub(crate) const UPDATES: &str = "privacy-updates";
pub(crate) const LOCKDOWN: &str = "privacy-lockdown";

fn column(spacing: i32) -> GtkBox {
    GtkBox::builder().orientation(Orientation::Vertical).spacing(spacing).build()
}

fn margins(label: &Label) {
    label.set_margin_start(INSET);
    label.set_margin_end(INSET);
}

fn clear(holder: &GtkBox) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
}

// ---- Cifrado del disco -------------------------------------------------------------------

pub(crate) fn build_disk(window: &ApplicationWindow) -> (ScrolledWindow, Refresh) {
    let (scrolled, content) = page();
    let state = Label::builder().css_classes(["mui-row-value"]).build();
    let icon = ("system-lock-screen-symbolic", GRAY);
    let (card, about) = banner(icon, t("settings_privacy.disk"), "", None, Some(state.upcast_ref()));
    content.append(&card);
    let body = column(12);
    content.append(&body);

    let shown: Rc<RefCell<Option<Vec<Disk>>>> = Rc::default();
    let again: Rc<RefCell<Option<Refresh>>> = Rc::default();
    let (parent, slot) = (window.clone(), Rc::downgrade(&again));
    let show = Rc::new(move |disks: Vec<Disk>| {
        if shown.borrow().as_ref() == Some(&disks) {
            return;
        }
        let own = disks.iter().find(|disk| disk.is_system());
        state.set_label(on_off(own.is_some()));
        about.set_label(t(if own.is_some() { "settings_privacy.disk_on_about" } else { "settings_privacy.disk_off_about" }));
        clear(&body);
        if let Some(disk) = own {
            let texts = column(2);
            texts.set_margin_start(INSET);
            texts.set_margin_end(INSET);
            texts.set_margin_top(10);
            texts.append(&title(t("settings_privacy.recovery_section")));
            texts.append(&note(t("settings_privacy.recovery_about")));
            body.append(&texts);
            let key = if disk.recovery { "settings_privacy.recovery_change" } else { "settings_privacy.recovery_create" };
            let (wrap, create) = button::pill(t(key), surface::Pill::Soft);
            create.set_sensitive(disk.modern);
            let status = list::empty_row();
            status.append(&note(t(match (disk.modern, disk.recovery) {
                (false, _) => "settings_privacy.err_not_luks2",
                (true, true) => "settings_privacy.recovery_set",
                (true, false) => "settings_privacy.recovery_unset",
            })));
            body.append(&rows(&[list::row(t("settings_privacy.recovery_key"), None, &wrap), status]));
            let (parent, disk, slot) = (parent.clone(), disk.clone(), slot.clone());
            create.connect_clicked(move |_| {
                let again = slot.upgrade().and_then(|slot| slot.borrow().clone());
                ask_disk_password(&parent, &disk, again.unwrap_or_else(|| Rc::new(|| {})));
            });
        }
        let others: Vec<GtkBox> = disks
            .iter()
            .filter(|disk| !disk.is_system())
            .map(|disk| {
                let place = if disk.mounted.is_empty() { t("settings_privacy.disk_locked").to_string() } else { disk.mounted.join(", ") };
                let size = Label::builder().label(&disk.size).css_classes(["mui-row-value"]).build();
                list::row(&disk.device, Some(&place), &size)
            })
            .collect();
        if !others.is_empty() {
            let heading = crate::sharing_sheets::heading(t("settings_privacy.disk_others"));
            heading.set_margin_top(10);
            body.append(&heading);
            body.append(&rows(&others));
        }
        shown.replace(Some(disks));
    });
    let refresh: Refresh = Rc::new(move || {
        let show = show.clone();
        in_background(system::disks, move |disks| show(disks));
    });
    again.replace(Some(refresh.clone()));
    // La página solo se sujeta desde su función de refresco.
    let keep = again.clone();
    (scrolled, Rc::new(move || {
        if let Some(refresh) = keep.borrow().as_ref() {
            refresh();
        }
    }))
}

fn ask_disk_password(window: &ApplicationWindow, disk: &Disk, done: Refresh) {
    let sheet = Sheet::new(window, t("settings_privacy.recovery_key"), 460);
    sheet.body.append(&title(t(if disk.recovery { "settings_privacy.recovery_ask_change" } else { "settings_privacy.recovery_ask" })));
    let (row, password) = field_row(t("settings_privacy.recovery_password"), t("settings_privacy.recovery_password"), "", true);
    sheet.body.append(&rows(&[row]));
    let about = note(t("settings_privacy.recovery_ask_about"));
    margins(&about);
    sheet.body.append(&about);
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let go = sheet.button(t("settings_privacy.recovery_go"), surface::Pill::Accent);
    go.set_sensitive(false);
    let ready = go.clone();
    password.connect_changed(move |entry| ready.set_sensitive(!entry.text().is_empty()));
    let ready = go.clone();
    password.connect_activate(move |_| ready.emit_clicked());
    let (parent, dialog, entry, device) = (window.clone(), sheet.dialog.clone(), password.clone(), disk.device.clone());
    go.connect_clicked(move |go| {
        if !go.is_sensitive() {
            return;
        }
        go.set_sensitive(false);
        let (parent, dialog, entry, go, done) = (parent.clone(), dialog.clone(), entry.clone(), go.clone(), done.clone());
        let (device, password) = (device.clone(), entry.text().to_string());
        in_background(
            move || system::new_recovery_key(&device, &password),
            move |outcome| {
                go.set_sensitive(true);
                match outcome {
                    Ok(key) => {
                        entry.set_text("");
                        crate::close_attached_modal(&dialog);
                        done();
                        show_recovery_key(&parent, &key);
                    }
                    Err(failure) => show_failure(&parent, t("settings_privacy.recovery_error"), failure),
                }
            },
        );
    });
    sheet.present();
    password.grab_focus();
}

/// La clave se ve una vez: Malus no la guarda.
fn show_recovery_key(window: &ApplicationWindow, key: &str) {
    let sheet = Sheet::new(window, t("settings_privacy.recovery_key"), 460);
    sheet.body.append(&title(t("settings_privacy.recovery_ready")));
    // Ocho grupos: cuatro por línea.
    let groups: Vec<&str> = key.split('-').collect();
    let lines: Vec<String> = groups.chunks(4).map(|line| line.join("-")).collect();
    let text = Label::builder().label(lines.join("-\n")).css_classes(["privacy-recovery-key"]).selectable(true).hexpand(true).build();
    let row = list::empty_row();
    row.append(&text);
    sheet.body.append(&rows(&[row]));
    let about = note(t("settings_privacy.recovery_ready_about"));
    margins(&about);
    sheet.body.append(&about);
    let copy = sheet.left_button(t("settings_privacy.recovery_copy"));
    let key = key.to_string();
    copy.connect_clicked(move |copy| {
        // Marcada como secreto: el historial del portapapeles no la guarda.
        crate::wifi_pane::copy_secret(&key);
        button::set_text(copy, t("settings_privacy.recovery_copied"));
    });
    sheet.closing_button(t("settings_privacy.done"), surface::Pill::Accent);
    sheet.present();
    // Si no, la clave aparece seleccionada.
    text.select_region(0, 0);
    copy.grab_focus();
}

// ---- Accesorios con cable ----------------------------------------------------------------

const POLICIES: [(AccessoryPolicy, &str); 4] = [
    (AccessoryPolicy::AskAlways, "settings_privacy.accessories_ask"),
    (AccessoryPolicy::AskNew, "settings_privacy.accessories_ask_new"),
    (AccessoryPolicy::WhenUnlocked, "settings_privacy.accessories_unlocked"),
    (AccessoryPolicy::Always, "settings_privacy.accessories_always"),
];

/// Lo que se cumple ahora mismo: sin USBGuard se conecta cualquiera.
fn policy_now(config: &PrivacyConfig, guarded: bool) -> AccessoryPolicy {
    match (guarded, config.lockdown_mode) {
        (false, _) => AccessoryPolicy::Always,
        (true, true) => AccessoryPolicy::AskAlways,
        (true, false) => config.accessories,
    }
}

/// En la página principal, en una palabra.
pub(crate) fn accessories_text(config: &PrivacyConfig, guarded: bool) -> &'static str {
    match policy_now(config, guarded) {
        AccessoryPolicy::AskAlways | AccessoryPolicy::AskNew => t("settings_privacy.accessories_short_ask"),
        AccessoryPolicy::WhenUnlocked => t("settings_privacy.accessories_short_unlocked"),
        AccessoryPolicy::Always => t("settings_privacy.accessories_always"),
    }
}

pub(crate) fn build_accessories(window: &ApplicationWindow) -> (ScrolledWindow, Refresh) {
    let (scrolled, content) = page();
    let select = Select::new(&POLICIES.map(|(_, key)| t(key)), 3);
    content.append(&rows(&[select_row(t("settings_privacy.accessories_row"), &select)]));
    let about = note("");
    margins(&about);
    content.append(&about);

    let guarded = Rc::new(Cell::new(false));
    let refresh: Refresh = {
        let (select, about, guarded) = (select.clone(), about.clone(), guarded.clone());
        Rc::new(move || {
            let (select, about, guarded) = (select.clone(), about.clone(), guarded.clone());
            in_background(
                || (PrivacyConfig::load(), system::usb_guarded()),
                move |(config, on)| {
                    guarded.set(on);
                    let now = policy_now(&config, on);
                    select.set_selected_silent(POLICIES.iter().position(|(p, _)| *p == now).unwrap_or(3) as u32);
                    select.set_sensitive(!(config.lockdown_mode && on));
                    about.set_label(t(match (on, config.lockdown_mode) {
                        (true, true) => "settings_privacy.accessories_lockdown",
                        (true, false) => "settings_privacy.accessories_about",
                        (false, _) => "settings_privacy.accessories_off_about",
                    }));
                },
            );
        })
    };
    let (parent, again, weak) = (window.clone(), refresh.clone(), Rc::downgrade(&select));
    select.connect_changed(move |index| {
        let (policy, _) = POLICIES[(index as usize).min(3)];
        let wanted = policy != AccessoryPolicy::Always;
        if wanted == guarded.get() {
            change(&parent, |config| config.accessories = policy);
            return again();
        }
        let start = {
            let (parent, again, about, weak) = (parent.clone(), again.clone(), about.clone(), weak.clone());
            move || {
                if let Some(select) = weak.upgrade() {
                    select.set_sensitive(false);
                }
                about.set_label(t(if wanted { "settings_privacy.accessories_starting" } else { "settings_privacy.accessories_stopping" }));
                let (parent, again) = (parent.clone(), again.clone());
                in_background(
                    move || system::set(Switch::Usb, wanted),
                    move |outcome| {
                        match outcome {
                            Ok(()) => change(&parent, |config| config.accessories = policy),
                            Err(failure) => show_failure(&parent, t("settings_privacy.accessories_error"), failure),
                        }
                        again();
                    },
                );
            }
        };
        if wanted {
            // Hasta que se acepte, el selector vuelve a lo que hay.
            again();
            let confirm = t("settings_privacy.accessories_confirm");
            show_mac_confirm(&parent, t("settings_privacy.accessories_ask_title"), t("settings_privacy.accessories_ask_body"), confirm, surface::Pill::Accent, start);
        } else {
            start();
        }
    });
    (scrolled, refresh)
}

// ---- Mejoras de seguridad en segundo plano -----------------------------------------------

pub(crate) fn build_updates(window: &ApplicationWindow, navigate: &Navigate) -> (ScrolledWindow, Refresh) {
    let (scrolled, content) = page();
    let switch = MacSwitch::new(false);
    let row = list::row(t("settings_privacy.updates_auto"), Some(t("settings_privacy.updates_auto_about")), switch.widget());
    content.append(&rows(&[row]));
    let unsupported = note(t("settings_privacy.updates_unsupported"));
    margins(&unsupported);
    unsupported.set_visible(false);
    content.append(&unsupported);

    let (wrap, open) = button::pill(t("settings_privacy.updates_open"), surface::Pill::Soft);
    let pending = list::row(t("settings_privacy.updates_needed"), Some(" "), &wrap);
    wrap.set_valign(Align::Center);
    let pending_text = pending.first_child().and_then(|texts| texts.last_child()).and_downcast::<Label>();
    let pending = rows(&[pending]);
    pending.set_visible(false);
    content.append(&pending);
    let navigate = navigate.clone();
    open.connect_clicked(move |_| navigate("general-update"));

    let refresh: Refresh = {
        let switch = switch.clone();
        Rc::new(move || {
            let (switch, unsupported, pending, text) = (switch.clone(), unsupported.clone(), pending.clone(), pending_text.clone());
            in_background(system::updates, move |now| {
                switch.set_active(now.on);
                switch.set_sensitive(now.supported);
                unsupported.set_visible(!now.supported);
                let fixes = now.pending.filter(|count| *count > 0);
                pending.set_visible(fixes.is_some());
                if let (Some(text), Some(fixes)) = (&text, fixes) {
                    text.set_label(&system::fixes_text(fixes));
                }
            });
        })
    };
    let (parent, again) = (window.clone(), refresh.clone());
    switch.connect_state_set(move |switch, on| {
        switch.set_sensitive(false);
        let (parent, again) = (parent.clone(), again.clone());
        in_background(move || system::set(Switch::Updates, on), move |outcome| after(&parent, outcome, &again));
        Propagation::Proceed
    });
    (scrolled, refresh)
}

/// Tras un cambio de administrador: se vuelve a leer lo que hay y, si falló, se dice por qué.
fn after(window: &ApplicationWindow, outcome: Result<(), Failure>, refresh: &Refresh) {
    refresh();
    if let Err(failure) = outcome {
        show_failure(window, t("settings_privacy.err_title"), failure);
    }
}

// ---- Modo hermético ----------------------------------------------------------------------

/// Lo que cambia, con lo que dice de cada cosa.
const LIMITS: [&str; 5] = ["apps", "clipboard", "microphone", "devices", "accessories"];

pub(crate) fn build_lockdown(window: &ApplicationWindow, navigate: &Navigate) -> (ScrolledWindow, Refresh) {
    let (scrolled, content) = page();
    let (wrap, toggle) = button::pill(t("settings_privacy.lockdown_on"), surface::Pill::Soft);
    let icon = ("preferences-system-privacy-symbolic", BLUE);
    content.append(&banner(icon, t("settings_privacy.lockdown"), t("settings_privacy.lockdown_about"), None, Some(wrap.upcast_ref())).0);
    let (wrap, protect) = button::pill(t("settings_privacy.lockdown_usb_btn"), surface::Pill::Soft);
    let missing = rows(&[list::row(t("settings_privacy.accessories_title"), Some(t("settings_privacy.lockdown_usb_missing")), &wrap)]);
    wrap.set_valign(Align::Center);
    missing.set_visible(false);
    content.append(&missing);
    let navigate = navigate.clone();
    protect.connect_clicked(move |_| navigate(ACCESSORIES));

    let on = Rc::new(Cell::new(false));
    let refresh: Refresh = {
        let (on, toggle) = (on.clone(), toggle.clone());
        Rc::new(move || {
            let (on, toggle, missing) = (on.clone(), toggle.clone(), missing.clone());
            in_background(
                || (PrivacyConfig::load().lockdown_mode, system::usb_guarded()),
                move |(lockdown, guarded)| {
                    on.set(lockdown);
                    button::set_text(&toggle, t(if lockdown { "settings_privacy.lockdown_off" } else { "settings_privacy.lockdown_on" }));
                    missing.set_visible(lockdown && !guarded);
                },
            );
        })
    };
    let (parent, again) = (window.clone(), refresh.clone());
    toggle.connect_clicked(move |_| {
        if on.get() {
            let (window, again) = (parent.clone(), again.clone());
            let body = t("settings_privacy.lockdown_off_body");
            show_mac_confirm(&parent, t("settings_privacy.lockdown_off_title"), body, t("settings_privacy.lockdown_off_confirm"), surface::Pill::Accent, move || {
                change(&window, |config| config.lockdown_mode = false);
                again();
            });
        } else {
            show_lockdown(&parent, again.clone());
        }
    });
    (scrolled, refresh)
}

fn show_lockdown(window: &ApplicationWindow, done: Refresh) {
    let sheet = Sheet::new(window, t("settings_privacy.lockdown"), 460);
    let centered = |text: &str, class: &str| {
        Label::builder().label(text).css_classes([class]).wrap(true).justify(gtk4::Justification::Center).max_width_chars(52).halign(Align::Center).build()
    };
    let intro = column(12);
    intro.set_margin_top(6);
    intro.set_margin_bottom(12);
    intro.append(&centered(t("settings_privacy.lockdown"), "privacy-sheet-title"));
    intro.append(&centered(t("settings_privacy.lockdown_intro"), "mui-row-title"));
    sheet.body.append(&intro);
    for limit in LIMITS {
        let texts = column(1);
        texts.set_margin_start(6);
        texts.set_margin_end(6);
        texts.append(&title(t(&format!("settings_privacy.limit_{limit}"))));
        texts.append(&note(t(&format!("settings_privacy.limit_{limit}_about"))));
        sheet.body.append(&texts);
    }
    sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
    let go = sheet.button(t("settings_privacy.lockdown_confirm"), surface::Pill::Accent);
    let (parent, dialog) = (window.clone(), sheet.dialog.clone());
    go.connect_clicked(move |_| {
        change(&parent, |config| config.lockdown_mode = true);
        done();
        crate::close_attached_modal(&dialog);
    });
    sheet.present();
}

// ---- Avanzado… ---------------------------------------------------------------------------

/// Minutos sin usar el equipo hasta cerrar la sesión; 0 es nunca.
const LOGOUT_AFTER: [u32; 7] = [0, 15, 30, 60, 120, 240, 480];

fn minutes_text(minutes: u32) -> String {
    match minutes {
        0 => t("settings_privacy.never").to_string(),
        60 => t("settings_privacy.one_hour").to_string(),
        m if m % 60 == 0 => tf("settings_privacy.hours", &[("n", &(m / 60).to_string())]),
        m => tf("settings_privacy.minutes", &[("n", &m.to_string())]),
    }
}

pub(crate) fn show_advanced(window: &ApplicationWindow) {
    let sheet = Sheet::new(window, t("settings_privacy.advanced_title"), 460);
    let admin = MacSwitch::new(system::admin_required());
    let admin_row = list::row(t("settings_privacy.advanced_admin"), Some(t("settings_privacy.advanced_admin_about")), admin.widget());
    let current = PrivacyConfig::load().logout_after_idle_mins;
    let mut minutes = LOGOUT_AFTER.to_vec();
    if !minutes.contains(&current) {
        minutes.push(current);
        minutes.sort_unstable();
    }
    let names: Vec<String> = minutes.iter().map(|m| minutes_text(*m)).collect();
    let at = minutes.iter().position(|m| *m == current).unwrap_or(0);
    let select = Select::new(&names.iter().map(String::as_str).collect::<Vec<_>>(), at as u32);
    let logout_row = select_row(t("settings_privacy.advanced_logout"), &select);
    if let Some(texts) = logout_row.first_child().and_downcast::<GtkBox>() {
        let about = note(t("settings_privacy.advanced_logout_about"));
        about.set_max_width_chars(46);
        texts.append(&about);
    }
    sheet.body.append(&rows(&[admin_row, logout_row]));
    let parent = window.clone();
    select.connect_changed(move |index| {
        let chosen = minutes.get(index as usize).copied().unwrap_or(0);
        change(&parent, |config| config.logout_after_idle_mins = chosen);
    });
    let parent = window.clone();
    admin.connect_state_set(move |switch, on| {
        switch.set_sensitive(false);
        let (parent, switch) = (parent.clone(), switch.clone());
        in_background(
            move || system::set(Switch::Admin, on),
            move |outcome| {
                switch.set_sensitive(true);
                switch.set_active(system::admin_required());
                if let Err(failure) = outcome {
                    show_failure(&parent, t("settings_privacy.err_title"), failure);
                }
            },
        );
        Propagation::Proceed
    });
    sheet.help(t("settings_privacy.advanced_help"));
    sheet.closing_button(t("settings_privacy.done"), surface::Pill::Accent);
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_usbguard_everything_connects() {
        let mut config = PrivacyConfig { accessories: AccessoryPolicy::WhenUnlocked, ..Default::default() };
        assert_eq!(policy_now(&config, false), AccessoryPolicy::Always);
        assert_eq!(policy_now(&config, true), AccessoryPolicy::WhenUnlocked);
        config.lockdown_mode = true;
        assert_eq!(policy_now(&config, true), AccessoryPolicy::AskAlways);
        assert_eq!(policy_now(&config, false), AccessoryPolicy::Always);
    }

    #[test]
    fn every_limit_is_explained() {
        for limit in LIMITS {
            for key in [format!("settings_privacy.limit_{limit}"), format!("settings_privacy.limit_{limit}_about")] {
                assert_ne!(t(&key), key);
            }
        }
        for (_, key) in POLICIES {
            assert_ne!(t(key), key);
        }
    }
}

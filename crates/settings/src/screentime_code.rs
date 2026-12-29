//! El código de Tiempo en pantalla: pedirlo, elegirlo y la página que sale en lugar de una sección bloqueada.

use crate::mac_dialogs::show_mac_alert;
use crate::privacy_pane::Navigate;
use crate::screentime_pane::{self as pane, Page};
use crate::sharing::{pkexec, Failure};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{note, title, Sheet};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Entry, Image, InputPurpose, Label, Orientation};
use malus_de_common::i18n::t;
use malus_de_common::screen_time::ScreenTimeConfig;
use malus_de_ui::surface::{self, Pill};
use malus_de_ui::tokens::radius;
use malus_de_ui::{button, paint};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const DIGITS: usize = 4;
/// Lo que vale haberlo escrito.
const OPEN_FOR: Duration = Duration::from_secs(5 * 60);

/// Secciones de Ajustes que se pueden bloquear, y a cuál se llama con otro nombre.
pub(crate) const PANELS: [&str; 9] = ["network", "bluetooth", "accounts", "users", "biometrics", "privacy", "lockscreen", "notifications", "sound"];

thread_local!(static OPENED: Cell<Option<Instant>> = const { Cell::new(None) });

fn is_open() -> bool {
    OPENED.get().is_some_and(|at| at.elapsed() < OPEN_FOR)
}

/// El grupo al que pertenece un panel.
fn group(target: &str) -> &str {
    match target {
        "wifi" | "vpn" => "network",
        _ => crate::section_group(target),
    }
}

/// Por qué no se puede abrir ahora la sección `target`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lock {
    /// Hay que escribir el código.
    Code,
    /// Está bloqueada y no hay código: se quita en Contenido y privacidad.
    Restricted,
}

fn lock_of(config: &ScreenTimeConfig, target: &str) -> Option<Lock> {
    let own = [pane::APPS, pane::ALWAYS, pane::SCHEDULE, pane::LIMITS, pane::CONTENT, pane::PASSCODE].contains(&target);
    if own {
        return config.has_passcode().then_some(Lock::Code);
    }
    let restrictions = &config.restrictions;
    let locked = restrictions.on && restrictions.locked_panels.iter().any(|p| p == group(target));
    locked.then_some(if config.has_passcode() { Lock::Code } else { Lock::Restricted })
}

/// La página que va en lugar de `target`, si ahora no se puede abrir.
pub(crate) fn locked_page(window: &ApplicationWindow, target: &str, navigate: &Navigate) -> Option<gtk4::Widget> {
    let lock = lock_of(&ScreenTimeConfig::load(), target).filter(|_| !is_open())?;
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).halign(Align::Center).valign(Align::Center).vexpand(true).hexpand(true).build();
    column.append(&Image::builder().icon_name("screentime-passcode-symbolic").pixel_size(40).css_classes(["screentime-lock"]).margin_bottom(6).build());
    column.append(&Label::builder().label(t("settings_screentime.locked_title")).css_classes(["screentime-lock-title"]).build());
    let about = |text: &str| Label::builder().label(text).css_classes(["mui-row-subtitle"]).build();
    match lock {
        Lock::Code => {
            column.append(&about(t("settings_screentime.locked_code")));
            let (navigate, id, parent) = (navigate.clone(), target.to_string(), window.downgrade());
            let field = ask(window, move || {
                navigate(&id);
                // Sin esto queda marcada la primera fila, como si se hubiera llegado con el tabulador.
                if let Some(window) = parent.upgrade() {
                    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
                }
            });
            field.set_margin_top(10);
            column.append(&field);
        }
        Lock::Restricted => {
            column.append(&about(t("settings_screentime.locked_no_code")));
            let (wrap, open) = button::pill(t("settings_screentime.locked_open"), Pill::Soft);
            wrap.set_halign(Align::Center);
            wrap.set_margin_top(10);
            let navigate = navigate.clone();
            open.connect_clicked(move |_| navigate(pane::CONTENT));
            column.append(&wrap);
        }
    }
    let scrolled = gtk4::ScrolledWindow::builder().hexpand(true).vexpand(true).child(&column).build();
    crate::configure_right_pane_widget(scrolled.upcast_ref());
    Some(scrolled.upcast())
}

/// El campo del código. Llama a `full` con las cuatro cifras.
fn code_entry(full: impl Fn(&Entry, String) + 'static) -> gtk4::Overlay {
    let entry = Entry::builder()
        .visibility(false)
        .max_length(DIGITS as i32)
        .max_width_chars(6)
        .width_chars(6)
        .xalign(0.5)
        .input_purpose(InputPurpose::Pin)
        .has_frame(false)
        .css_classes(["screentime-code", "flat"])
        .build();
    entry.connect_changed(move |entry| {
        let typed = entry.text();
        let digits: String = typed.chars().filter(char::is_ascii_digit).collect();
        if digits.len() != typed.len() {
            let entry = entry.clone();
            glib::idle_add_local_once(move || {
                entry.set_text(&digits);
                entry.set_position(-1);
            });
        } else if digits.len() == DIGITS {
            full(entry, digits);
        }
    });
    // Sin el resalte del foco: basta con el cursor.
    entry.set_height_request(30);
    let shell = surface::backdrop(&entry, radius::BUTTON, |area| paint::foreground(area).with_alpha(0.08)).0;
    shell.set_width_request(110);
    shell.set_halign(Align::Center);
    // Con la página o la hoja ya a la vista, se puede escribir sin pulsar antes.
    entry.connect_map(|entry| {
        let entry = entry.clone();
        glib::idle_add_local_once(move || {
            entry.grab_focus();
        });
    });
    shell
}

/// Vacía el campo y dice por qué, debajo.
fn retry(entry: &Entry, error: &Label, text: &str) {
    error.set_label(text);
    error.set_opacity(1.0);
    entry.error_bell();
    let entry = entry.clone();
    glib::idle_add_local_once(move || entry.set_text(""));
}

fn error_label() -> Label {
    Label::builder().css_classes(["screentime-error"]).opacity(0.0).label(" ").build()
}

/// Pide el código, con «¿Olvidaste el código?» debajo. Llama a `opened` cuando es el bueno.
fn ask(window: &ApplicationWindow, opened: impl Fn() + 'static) -> GtkBox {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).halign(Align::Center).build();
    let error = error_label();
    let opened: Rc<dyn Fn()> = Rc::new(opened);
    let (wrong, open) = (error.clone(), opened.clone());
    column.append(&code_entry(move |entry, code| {
        if ScreenTimeConfig::load().verify_passcode(&code) {
            OPENED.set(Some(Instant::now()));
            open();
        } else {
            retry(entry, &wrong, t("settings_screentime.code_wrong"));
        }
    }));
    column.append(&error);
    let forgot = Button::builder().label(t("settings_screentime.code_forgot")).has_frame(false).css_classes(["screentime-link"]).halign(Align::Center).build();
    let parent = window.clone();
    forgot.connect_clicked(move |button| {
        button.set_sensitive(false);
        let (window, button, opened) = (parent.clone(), button.clone(), opened.clone());
        // Quien administra el equipo puede quitarlo: solo hace falta que confirme quién es.
        in_background(|| pkexec(&["sh", "-c", "exit 0", "malus-de-screen-time", "forget"], ""), move |outcome| {
            button.set_sensitive(true);
            let failed = match outcome {
                Ok(()) => {
                    let mut config = ScreenTimeConfig::load();
                    config.passcode_hash = None;
                    config.save().err().map(|err| err.to_string())
                }
                Err(Failure::Message(text)) => Some(text),
                Err(_) => return,
            };
            match failed {
                Some(text) => show_mac_alert(&window, t("settings_screentime.code_forgot_error"), &text),
                None => {
                    OPENED.set(Some(Instant::now()));
                    opened();
                }
            }
        });
    });
    column.append(&forgot);
    column
}

/// Hace `then`, pidiendo antes el código si lo hay y no se acaba de escribir.
pub(crate) fn unlocked(window: &ApplicationWindow, then: impl FnOnce() + 'static) {
    if !ScreenTimeConfig::load().has_passcode() || is_open() {
        return then();
    }
    let sheet = Sheet::plain(window, t("settings_screentime.code_ask"), 320);
    let heading = title(t("settings_screentime.code_ask"));
    heading.set_halign(Align::Center);
    sheet.body.append(&heading);
    let (dialog, then) = (sheet.dialog.clone(), RefCell::new(Some(then)));
    sheet.body.append(&ask(window, move || {
        crate::close_attached_modal(&dialog);
        if let Some(then) = then.take() {
            then();
        }
    }));
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

/// Elige un código nuevo, escrito dos veces.
fn choose(page: &Page) {
    let sheet = Sheet::plain(&page.window, t("settings_screentime.code_new"), 340);
    let heading = title(t("settings_screentime.code_new"));
    let about = note(t("settings_screentime.code_new_body"));
    for label in [&heading, &about] {
        label.set_halign(Align::Center);
        label.set_justify(gtk4::Justification::Center);
        label.set_xalign(0.5);
        sheet.body.append(label);
    }
    let error = error_label();
    let first: RefCell<Option<String>> = RefCell::default();
    let (page, dialog, wrong) = (page.clone(), sheet.dialog.clone(), error.clone());
    sheet.body.append(&code_entry(move |entry, code| {
        let again = |entry: &Entry| {
            let entry = entry.clone();
            glib::idle_add_local_once(move || entry.set_text(""));
        };
        match first.take() {
            None => {
                first.replace(Some(code));
                wrong.set_opacity(0.0);
                heading.set_label(t("settings_screentime.code_again"));
                again(entry);
            }
            Some(known) if known == code => {
                page.update(|config| {
                    config.set_passcode(&code);
                });
                OPENED.set(Some(Instant::now()));
                crate::close_attached_modal(&dialog);
            }
            Some(_) => {
                heading.set_label(t("settings_screentime.code_new"));
                retry(entry, &wrong, t("settings_screentime.code_differs"));
            }
        }
    }));
    sheet.body.append(&error);
    sheet.closing_button(t("common.cancel"), Pill::Soft);
    sheet.present();
}

/// «Bloquear configuración…»: pone el código o, si ya hay, deja cambiarlo o quitarlo.
pub(crate) fn show_options(page: &Page) {
    if !ScreenTimeConfig::load().has_passcode() {
        return choose(page);
    }
    let sheet = Sheet::plain(&page.window, t("settings_screentime.lock"), 380);
    sheet.body.append(&title(t("settings_screentime.lock")));
    sheet.body.append(&note(t("settings_screentime.lock_note")));
    let off = sheet.left_button(t("settings_screentime.code_off"));
    let change = sheet.left_button(t("settings_screentime.code_change"));
    let (dialog, here) = (sheet.dialog.clone(), page.clone());
    off.connect_clicked(move |_| {
        here.update(|config| config.passcode_hash = None);
        crate::close_attached_modal(&dialog);
    });
    let (dialog, here) = (sheet.dialog.clone(), page.clone());
    change.connect_clicked(move |_| {
        crate::close_attached_modal(&dialog);
        choose(&here);
    });
    sheet.closing_button(t("settings_wifi.ok_short"), Pill::Accent);
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_code_guards_what_changes_the_rules() {
        let mut config = ScreenTimeConfig::default();
        assert_eq!(lock_of(&config, pane::LIMITS), None);
        config.restrictions.locked_panels = vec!["network".into(), "privacy".into()];
        assert_eq!(lock_of(&config, "wifi"), None, "las restricciones están apagadas");
        config.restrictions.on = true;
        for target in ["wifi", "vpn", "network-firewall", "privacy-camera"] {
            assert_eq!(lock_of(&config, target), Some(Lock::Restricted), "{target}");
        }
        assert_eq!(lock_of(&config, "sound"), None);
        config.set_passcode("1234");
        assert_eq!(lock_of(&config, "wifi"), Some(Lock::Code));
        assert_eq!(lock_of(&config, pane::PASSCODE), Some(Lock::Code));
        assert_eq!(lock_of(&config, pane::REPORT), None, "el informe se ve siempre");
        assert_eq!(lock_of(&config, pane::SCREENTIME_PANEL_ID), None);
    }
}

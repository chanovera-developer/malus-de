//! Pantalla bloqueada: cuándo se apaga y se bloquea la pantalla, lo que se ve en ella y lo que enseña la ventana
//! de inicio de sesión.
//!
//! El mensaje y los botones de apagado salen en las dos. La pantalla bloqueada es de cada cuenta; la ventana de
//! inicio de sesión, de todo el equipo ([`login_window`]), así que cambiarla pide permiso de administrador. Si no
//! se da, no cambia ninguna de las dos.

use crate::mac_dialogs::show_mac_alert;
use crate::privacy_pane::page;
use crate::sharing::{pkexec, Outcome};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{help, note, rows, select_row, title, Sheet, INSET};
use crate::users_sheets::show_failure;
use glib::Propagation;
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, CheckButton, Entry, Label, Orientation, ScrolledWindow};
use malus_de_common::accounts::one_line;
use malus_de_common::config::{LockScreenConfig, LoginWindowMode};
use malus_de_common::i18n::{t, tf};
use malus_de_common::login_window::{self, Aid, LoginWindow};
use malus_de_ui::select::Select;
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const LOCKSCREEN_PANEL_ID: &str = "lockscreen";

const SCRIPT: &str = include_str!("../../../scripts/malus-de-login-window.sh");
/// Lo que cabe en la pantalla sin taparla.
const LONGEST_MESSAGE: i32 = 300;

const DISPLAY_OFF_OPTIONS: &[(&str, u32)] = &[
    ("settings_lockscreen.display_off_1m", 60),
    ("settings_lockscreen.display_off_2m", 120),
    ("settings_lockscreen.display_off_3m", 180),
    ("settings_lockscreen.display_off_5m", 300),
    ("settings_lockscreen.display_off_10m", 600),
    ("settings_lockscreen.display_off_20m", 1200),
    ("settings_lockscreen.display_off_30m", 1800),
    ("settings_lockscreen.display_off_1h", 3600),
    ("settings_lockscreen.display_off_90m", 5400),
    ("settings_lockscreen.display_off_2h", 7200),
    ("settings_lockscreen.display_off_150m", 9000),
    ("settings_lockscreen.display_off_3h", 10800),
    ("settings_lockscreen.never", 0),
];

const REQUIRE_PASSWORD_OPTIONS: &[(&str, i32)] = &[
    ("settings_lockscreen.req_pwd_immediately", 0),
    ("settings_lockscreen.req_pwd_5s", 5),
    ("settings_lockscreen.req_pwd_1m", 60),
    ("settings_lockscreen.req_pwd_5m", 300),
    ("settings_lockscreen.req_pwd_15m", 900),
    ("settings_lockscreen.req_pwd_1h", 3600),
    ("settings_lockscreen.req_pwd_4h", 14400),
    ("settings_lockscreen.req_pwd_8h", 28800),
    ("settings_lockscreen.never", -1),
];

/// La opción que vale `value` o, si alguien puso otra cosa en el archivo, la más parecida.
fn option_for<T: Copy + Into<i64>>(options: &[(&str, T)], value: T) -> u32 {
    let value: i64 = value.into();
    let exact = options.iter().position(|(_, v)| (*v).into() == value);
    let nearest = || {
        let far = |v: i64| if v <= 0 { i64::MAX } else { (v - value).abs() };
        (0..options.len()).min_by_key(|i| far(options[*i].1.into())).unwrap_or(0)
    };
    exact.unwrap_or_else(nearest) as u32
}

fn change_login_window(args: &[&str], stdin: &str) -> Outcome {
    let mut all = vec!["sh", "-c", SCRIPT, "malus-de-login-window"];
    all.extend(args);
    pkexec(&all, stdin)
}

struct Pane {
    window: ApplicationWindow,
    cfg: RefCell<LockScreenConfig>,
    login: RefCell<LoginWindow>,
    /// El equipo arranca en la ventana de inicio de sesión de Malus.
    ours: Cell<bool>,
    /// Se están poniendo los controles como dicen los archivos.
    showing: Cell<bool>,
    battery: Rc<Select>,
    adapter: Rc<Select>,
    suspend_battery: Rc<Select>,
    suspend_ac: Rc<Select>,
    password: Rc<Select>,
    hints: MacSwitch,
    hint_note: Label,
    message: MacSwitch,
    message_note: Label,
    set_message: gtk4::Button,
    activities: MacSwitch,
    modes: [(CheckButton, LoginWindowMode); 2],
    power: MacSwitch,
    aids: gtk4::Button,
    foreign_note: Label,
}

/// Fila con el título (y lo que haya que explicar debajo) a la izquierda y `end` a la derecha.
fn noted_row(text: &str, about: &Label, end: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = list::row(text, None, end);
    if let Some(texts) = row.first_child().and_downcast::<GtkBox>() {
        texts.append(about);
    }
    row
}

/// Construye el panel y devuelve con qué volver a leerlo.
pub fn create_lockscreen_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let (scrolled, column) = page();
    let labels = |keys: Vec<&'static str>| keys.into_iter().map(t).collect::<Vec<_>>();
    let display = labels(DISPLAY_OFF_OPTIONS.iter().map(|(k, _)| *k).collect());
    let password = labels(REQUIRE_PASSWORD_OPTIONS.iter().map(|(k, _)| *k).collect());
    let radio = |key: &str| CheckButton::builder().label(t(key)).css_classes(["macos-radio"]).build();
    let (by_list, by_name) = (radio("settings_lockscreen.login_mode_user_list"), radio("settings_lockscreen.login_mode_name_password"));
    by_name.set_group(Some(&by_list));
    let small = || {
        let label = note("");
        label.set_visible(false);
        label
    };
    let (set_wrap, set_message) = button::pill(t("settings_lockscreen.set_btn"), surface::Pill::Soft);
    let (aids_wrap, aids) = button::pill(t("settings_lockscreen.a11y_options_btn"), surface::Pill::Soft);
    let pane = Rc::new(Pane {
        window: window.clone(),
        cfg: RefCell::default(),
        login: RefCell::default(),
        ours: Cell::new(false),
        showing: Cell::new(false),
        battery: Select::new(&display, 0),
        adapter: Select::new(&display, 0),
        suspend_battery: Select::new(&display, 0),
        suspend_ac: Select::new(&display, 0),
        password: Select::new(&password, 0),
        hints: MacSwitch::new(false),
        hint_note: small(),
        message: MacSwitch::new(false),
        message_note: small(),
        set_message,
        activities: MacSwitch::new(false),
        modes: [(by_list, LoginWindowMode::UserList), (by_name, LoginWindowMode::NameAndPassword)],
        power: MacSwitch::new(true),
        aids,
        foreign_note: small(),
    });
    pane.message_note.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    pane.message_note.set_wrap(false);
    pane.foreign_note.set_margin_start(INSET);

    column.append(&rows(&[
        select_row(t("settings_lockscreen.display_off_battery"), &pane.battery),
        select_row(t("settings_lockscreen.display_off_ac"), &pane.adapter),
        select_row(t("settings_lockscreen.require_password"), &pane.password),
    ]));

    column.append(&rows(&[
        select_row(t("settings_lockscreen.suspend_battery"), &pane.suspend_battery),
        select_row(t("settings_lockscreen.suspend_ac"), &pane.suspend_ac),
    ]));
    let sleep_note = note(t("settings_lockscreen.suspend_note"));
    sleep_note.set_margin_start(INSET);
    column.append(&sleep_note);

    let message_end = GtkBox::builder().spacing(10).valign(Align::Center).build();
    message_end.append(pane.message.widget());
    message_end.append(&set_wrap);
    column.append(&rows(&[
        noted_row(t("settings_lockscreen.show_password_hints"), &pane.hint_note, pane.hints.widget()),
        noted_row(t("settings_lockscreen.show_lock_message"), &pane.message_note, &message_end),
    ]));
    column.append(&rows(&[list::row(t("settings_lockscreen.show_live_activities"), None, pane.activities.widget())]));

    let heading = crate::sharing_sheets::heading(t("settings_lockscreen.section_switching_user"));
    heading.set_margin_top(6);
    column.append(&heading);
    let modes = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .margin_start(INSET)
        .margin_end(INSET)
        .margin_top(9)
        .margin_bottom(9)
        .build();
    modes.append(&title(t("settings_lockscreen.login_window_shows")));
    for (radio, _) in &pane.modes {
        modes.append(radio);
    }
    column.append(&rows(&[modes, list::row(t("settings_lockscreen.show_power_buttons"), None, pane.power.widget())]));
    column.append(&pane.foreign_note);

    let footer = GtkBox::builder().spacing(8).halign(Align::End).margin_top(2).build();
    footer.append(&aids_wrap);
    footer.append(&help(t("settings_lockscreen.help_body")));
    column.append(&footer);

    pane.connect();
    pane.refresh();
    (scrolled, Rc::new(move || pane.refresh()))
}

impl Pane {
    fn connect(self: &Rc<Self>) {
        let pick = |select: &Rc<Select>, set: fn(&mut LockScreenConfig, usize)| {
            let pane = self.clone();
            select.connect_changed(move |i| pane.edit(|cfg| set(cfg, i as usize)));
        };
        pick(&self.battery, |cfg, i| cfg.battery_display_off_secs = DISPLAY_OFF_OPTIONS[i].1);
        pick(&self.adapter, |cfg, i| cfg.ac_display_off_secs = DISPLAY_OFF_OPTIONS[i].1);
        pick(&self.suspend_battery, |cfg, i| cfg.battery_suspend_secs = DISPLAY_OFF_OPTIONS[i].1);
        pick(&self.suspend_ac, |cfg, i| cfg.ac_suspend_secs = DISPLAY_OFF_OPTIONS[i].1);
        pick(&self.password, |cfg, i| cfg.require_password_after_secs = REQUIRE_PASSWORD_OPTIONS[i].1);
        let flip = |switch: &MacSwitch, act: fn(&Rc<Self>, bool)| {
            let pane = self.clone();
            switch.connect_state_set(move |_, on| {
                act(&pane, on);
                Propagation::Proceed
            });
        };
        flip(&self.hints, |pane, on| {
            pane.edit(|cfg| cfg.show_password_hints = on);
            pane.show();
        });
        flip(&self.activities, |pane, on| pane.edit(|cfg| cfg.show_live_activities = on));
        flip(&self.message, |pane, on| {
            let text = pane.cfg.borrow().lock_message.trim().to_string();
            if on && text.is_empty() {
                // Hasta que haya un mensaje no hay nada que enseñar.
                pane.ask_message();
            } else {
                pane.put_message(on, &text);
            }
        });
        flip(&self.power, |pane, on| {
            let args = ["power", if on { "on" } else { "off" }];
            pane.change_both(args, String::new(), move |cfg| cfg.show_power_buttons = on);
        });
        let pane = self.clone();
        self.set_message.connect_clicked(move |_| pane.ask_message());
        for (radio, mode) in &self.modes {
            let (pane, mode) = (self.clone(), *mode);
            radio.connect_toggled(move |radio| {
                if radio.is_active() && !pane.showing.get() {
                    let args = ["mode", if mode == LoginWindowMode::UserList { "list" } else { "name" }];
                    pane.change_login(args.map(String::from).to_vec(), String::new(), |_| {});
                }
            });
        }
        let pane = self.clone();
        self.aids.connect_clicked(move |_| pane.show_aids());
    }

    fn refresh(&self) {
        self.cfg.replace(LockScreenConfig::load());
        self.login.replace(LoginWindow::load());
        self.ours.set(login_window::is_ours());
        self.show();
    }

    fn show(&self) {
        let (cfg, login) = (self.cfg.borrow(), self.login.borrow());
        self.showing.set(true);
        self.battery.set_selected_silent(option_for(DISPLAY_OFF_OPTIONS, cfg.battery_display_off_secs));
        self.adapter.set_selected_silent(option_for(DISPLAY_OFF_OPTIONS, cfg.ac_display_off_secs));
        self.suspend_battery.set_selected_silent(option_for(DISPLAY_OFF_OPTIONS, cfg.battery_suspend_secs));
        self.suspend_ac.set_selected_silent(option_for(DISPLAY_OFF_OPTIONS, cfg.ac_suspend_secs));
        self.password.set_selected_silent(option_for(REQUIRE_PASSWORD_OPTIONS, cfg.require_password_after_secs));
        self.hints.set_active(cfg.show_password_hints);
        self.hint_note.set_text(t("settings_lockscreen.no_hint"));
        self.hint_note.set_visible(cfg.show_password_hints && cfg.password_hint.trim().is_empty());
        self.message.set_active(cfg.show_lock_message);
        self.set_message.set_sensitive(cfg.show_lock_message);
        let message = cfg.effective_lock_message();
        self.message_note.set_text(&message.map(|m| tf("settings_lockscreen.quoted_message", &[("msg", m)])).unwrap_or_default());
        self.message_note.set_visible(message.is_some());
        self.activities.set_active(cfg.show_live_activities);
        self.power.set_active(cfg.show_power_buttons);
        let ours = self.ours.get();
        for (radio, mode) in &self.modes {
            radio.set_active(login.mode == *mode);
            radio.set_sensitive(ours);
        }
        self.aids.set_sensitive(ours);
        self.foreign_note.set_text(t("settings_lockscreen.foreign_login"));
        self.foreign_note.set_visible(!ours);
        self.showing.set(false);
    }

    /// Cambia algo que solo es de esta cuenta.
    fn edit(&self, change: impl FnOnce(&mut LockScreenConfig)) {
        // Otra ventana puede haber guardado mientras tanto.
        let mut cfg = LockScreenConfig::load();
        change(&mut cfg);
        if let Err(err) = cfg.save() {
            show_mac_alert(&self.window, t("settings_lockscreen.err_save"), &err.to_string());
            cfg = LockScreenConfig::load();
        }
        self.cfg.replace(cfg);
    }

    /// Cambia algo de la ventana de inicio de sesión y llama a `done` con si ha salido bien.
    fn change_login(self: &Rc<Self>, args: Vec<String>, stdin: String, done: impl FnOnce(&Rc<Self>) + 'static) {
        let pane = self.clone();
        let work = move || change_login_window(&args.iter().map(String::as_str).collect::<Vec<_>>(), &stdin);
        in_background(work, move |outcome| {
            match outcome {
                Ok(()) => done(&pane),
                Err(failure) => show_failure(&pane.window, t("settings_lockscreen.err_login"), failure),
            }
            pane.refresh();
        });
    }

    /// Cambia algo de la pantalla bloqueada y, si es la de Malus, de la ventana de inicio de sesión. Quien no
    /// administra el equipo solo cambia lo suyo, sin que se le pida la contraseña de otra persona.
    fn change_both(self: &Rc<Self>, args: [&str; 2], stdin: String, change: impl FnOnce(&mut LockScreenConfig) + 'static) {
        if self.ours.get() && crate::users::administers() {
            self.change_login(args.map(String::from).to_vec(), stdin, |pane| pane.edit(change));
        } else {
            self.edit(change);
            self.show();
        }
    }

    fn put_message(self: &Rc<Self>, on: bool, text: &str) {
        let (args, stdin) = if on { (["message", "on"], text.to_string()) } else { (["message", "off"], String::new()) };
        let text = text.to_string();
        self.change_both(args, stdin, move |cfg| {
            cfg.show_lock_message = on;
            cfg.lock_message = text;
        });
    }

    fn ask_message(self: &Rc<Self>) {
        let sheet = Sheet::new(&self.window, t("settings_lockscreen.show_lock_message"), 550);
        let ask = title(t("settings_lockscreen.lock_message_ask"));
        ask.add_css_class("heading");
        ask.set_margin_start(INSET);
        sheet.body.append(&ask);
        let entry = Entry::builder()
            .text(&self.cfg.borrow().lock_message)
            .has_frame(false)
            .hexpand(true)
            .max_length(LONGEST_MESSAGE)
            .margin_start(4)
            .margin_end(4)
            .css_classes(["flat", "users-field", "lock-message-field"])
            .build();
        let field = GtkBox::builder().height_request(36).build();
        entry.set_valign(Align::Center);
        field.append(&entry);
        sheet.body.append(&crate::sharing_sheets::card(&field));
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let accept = sheet.button(t("settings_wifi.ok_short"), surface::Pill::Accent);
        let (pane, dialog, typed) = (self.clone(), sheet.dialog.clone(), entry.clone());
        accept.connect_clicked(move |_| {
            let text = one_line(&typed.text());
            crate::close_attached_modal(&dialog);
            pane.put_message(!text.is_empty(), &text);
        });
        entry.connect_activate(move |_| accept.emit_clicked());
        // Al cancelar sin mensaje, el interruptor vuelve a apagarse.
        let pane = self.clone();
        sheet.body.connect_unrealize(move |_| pane.show());
        sheet.present();
        entry.grab_focus();
    }

    fn show_aids(self: &Rc<Self>) {
        let sheet = Sheet::new(&self.window, t("settings_lockscreen.a11y_title"), 480);
        let name = title(t("settings_lockscreen.a11y_title"));
        name.add_css_class("heading");
        name.set_margin_start(INSET);
        sheet.body.append(&name);
        let before = self.login.borrow().aids.clone();
        let mut lines = Vec::new();
        let mut switches = Vec::new();
        for aid in Aid::ALL {
            let switch = MacSwitch::new(before.contains(&aid));
            let missing = aid == Aid::ScreenReader && !["orca", "spd-say"].iter().any(|p| crate::sharing::installed(p));
            switch.set_sensitive(!missing || before.contains(&aid));
            let about = match aid {
                Aid::ScreenReader if missing => Some(t("settings_lockscreen.a11y_no_reader")),
                Aid::Zoom => Some(t("settings_lockscreen.a11y_zoom_about")),
                Aid::MouseKeys => Some(t("settings_lockscreen.a11y_mouse_about")),
                _ => None,
            };
            lines.push(list::row(t(aid.title_key()), about, switch.widget()));
            switches.push((aid, switch));
        }
        sheet.body.append(&rows(&lines));
        let about = note(t("settings_lockscreen.a11y_about"));
        about.set_margin_start(INSET);
        about.set_margin_end(INSET);
        sheet.body.append(&about);
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let done = sheet.button(t("settings_privacy.done"), surface::Pill::Accent);
        let (pane, dialog) = (self.clone(), sheet.dialog.clone());
        done.connect_clicked(move |_| {
            crate::close_attached_modal(&dialog);
            let on: Vec<Aid> = switches.iter().filter(|(_, s)| s.is_active()).map(|(aid, _)| *aid).collect();
            if on != before {
                let names = on.iter().map(|aid| aid.name()).collect::<Vec<_>>().join(",");
                let names = if names.is_empty() { "none".to_string() } else { names };
                pane.change_login(vec!["aids".into(), names], String::new(), |_| {});
            }
        });
        sheet.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_value_finds_its_option_and_an_odd_one_the_nearest() {
        for (i, (_, secs)) in DISPLAY_OFF_OPTIONS.iter().enumerate() {
            assert_eq!(option_for(DISPLAY_OFF_OPTIONS, *secs), i as u32);
        }
        for (i, (_, secs)) in REQUIRE_PASSWORD_OPTIONS.iter().enumerate() {
            assert_eq!(option_for(REQUIRE_PASSWORD_OPTIONS, *secs), i as u32);
        }
        assert_eq!(DISPLAY_OFF_OPTIONS[option_for(DISPLAY_OFF_OPTIONS, 240) as usize].1, 180);
        assert_eq!(DISPLAY_OFF_OPTIONS[option_for(DISPLAY_OFF_OPTIONS, 90_000) as usize].1, 10800);
        assert_eq!(REQUIRE_PASSWORD_OPTIONS[option_for(REQUIRE_PASSWORD_OPTIONS, 2) as usize].1, 5);
        let default = LockScreenConfig::default();
        assert_eq!(DISPLAY_OFF_OPTIONS[option_for(DISPLAY_OFF_OPTIONS, default.ac_display_off_secs) as usize].1, 600);
    }

    #[test]
    fn the_script_knows_every_aid() {
        for aid in Aid::ALL {
            assert!(SCRIPT.contains(aid.name()), "{aid:?}");
        }
    }
}

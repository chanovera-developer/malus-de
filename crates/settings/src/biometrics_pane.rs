//! «Biometría y contraseña»: la contraseña de la cuenta, las huellas registradas y para qué se usan,
//! con el aspecto de «Touch ID y contraseña» de macOS Tahoe.

use crate::biometrics_enroll::{self, show_trouble};
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::Sheet;
use crate::wifi_pane::WIFI_CARD_SQUIRCLE_RADIUS;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Entry, EventControllerFocus, EventControllerKey, EventControllerMotion, Image,
    Label, Orientation, Overlay, PolicyType, Popover, ScrolledWindow, Stack,
};
use malus_de_biometrics::{self as biometrics, Reader, Trouble, FINGERS, POLKIT_SERVICE};
use malus_de_common::config::{BiometricsConfig, LockScreenConfig};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{button, list, popover, surface};
use std::cell::Cell;
use std::process::Command;
use std::rc::{Rc, Weak};

pub const BIOMETRICS_PANEL_ID: &str = "biometrics";

/// Lo que ocupa cada huella de la tira, y cuántas caben en una fila.
const COLUMN: i32 = 110;
const PER_ROW: usize = 5;
const NAME_LENGTH: i32 = 24;

/// Un interruptor y el ajuste que guarda.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Unlock,
    Wallet,
    Authorize,
    Passwords,
    UserSwitch,
}

const USES: [(Use, &str); 5] = [
    (Use::Unlock, "settings_biometrics.toggle_unlock"),
    (Use::Wallet, "settings_biometrics.toggle_wallet"),
    (Use::Authorize, "settings_biometrics.toggle_authorize"),
    (Use::Passwords, "settings_biometrics.toggle_passwords"),
    (Use::UserSwitch, "settings_biometrics.toggle_fast_switch"),
];

impl Use {
    fn slot(self, config: &mut BiometricsConfig) -> &mut bool {
        match self {
            Self::Unlock => &mut config.unlock_with_biometrics,
            Self::Wallet => &mut config.biometrics_for_payments,
            Self::Authorize => &mut config.biometrics_for_store_purchases,
            Self::Passwords => &mut config.biometrics_for_autofill,
            Self::UserSwitch => &mut config.biometrics_for_fast_user_switch,
        }
    }

    /// Si está puesto y tiene efecto: autorizar con la huella depende también del sistema.
    fn is_on(self, config: &mut BiometricsConfig) -> bool {
        *self.slot(config) && (self != Self::Authorize || biometrics::uses_reader(POLKIT_SERVICE))
    }
}

/// Cambia la configuración partiendo de lo que haya en disco.
fn change_config(change: impl FnOnce(&mut BiometricsConfig)) {
    let mut config = BiometricsConfig::load();
    change(&mut config);
    if let Err(err) = config.save() {
        tracing::warn!("no se pudo guardar la configuración de biometría: {err}");
    }
}

/// Cómo se llama una huella: el nombre que se le puso o, si se registró fuera de Ajustes, su dedo.
fn finger_name(finger: &str, config: &BiometricsConfig) -> String {
    if let Some(name) = config.finger_names.get(finger) {
        return name.clone();
    }
    let key = match finger {
        "right-index-finger" => "settings_biometrics.finger_right_index",
        "left-index-finger" => "settings_biometrics.finger_left_index",
        "right-thumb" => "settings_biometrics.finger_right_thumb",
        "left-thumb" => "settings_biometrics.finger_left_thumb",
        "right-middle-finger" => "settings_biometrics.finger_right_middle",
        "left-middle-finger" => "settings_biometrics.finger_left_middle",
        "right-ring-finger" => "settings_biometrics.finger_right_ring",
        "left-ring-finger" => "settings_biometrics.finger_left_ring",
        "right-little-finger" => "settings_biometrics.finger_right_little",
        "left-little-finger" => "settings_biometrics.finger_left_little",
        other => return other.to_string(),
    };
    t(key).to_string()
}

/// El dedo de `fprintd` que está libre y el primer «Dedo N» que no usa ninguna de las huellas.
fn next_finger(enrolled: &[String], config: &BiometricsConfig) -> Option<(&'static str, String)> {
    let free = FINGERS.into_iter().find(|finger| !enrolled.iter().any(|used| used == finger))?;
    let taken: Vec<String> = enrolled.iter().map(|finger| finger_name(finger, config)).collect();
    let name = (1..).map(|n: u32| tf("settings_biometrics.finger_numbered", &[("n", &n.to_string())])).find(|name| !taken.contains(name))?;
    Some((free, name))
}

struct Pane {
    window: ApplicationWindow,
    hint: Label,
    fingers: GtkBox,
    note: Label,
    switches: Vec<(Use, MacSwitch)>,
    /// Los interruptores se están poniendo al día: no hay nada que guardar.
    syncing: Cell<bool>,
    /// Cuenta las lecturas, para no pintar una que ya no es la última.
    turn: Cell<u32>,
}

/// Construye el panel. La función que devuelve vuelve a leer el lector y la configuración.
pub fn create_biometrics_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    let heading = |text: &str| Label::builder().label(text).css_classes(["wifi-section-heading"]).xalign(0.0).build();

    column.append(&heading(t("settings_biometrics.section_password")));
    let (change_wrap, change) = button::pill(t("settings_biometrics.change_btn"), surface::Pill::Soft);
    let hint = Label::builder().css_classes(["card-section-sub"]).xalign(0.0).visible(false).build();
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
    texts.append(&Label::builder().label(t("settings_biometrics.password_set_label")).css_classes(["wifi-row-title"]).wrap(true).xalign(0.0).build());
    texts.append(&hint);
    let password = GtkBox::builder().spacing(12).css_classes(["wifi-pref-row"]).build();
    password.append(&texts);
    password.append(&change_wrap);
    column.append(&surface::section_card(&password, WIFI_CARD_SQUIRCLE_RADIUS));

    let about = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).margin_top(14).build();
    about.append(&heading(t("settings_biometrics.section_biometrics")));
    let description = Label::builder().css_classes(["card-section-sub", "accounts-link"]).wrap(true).xalign(0.0).build();
    let escape = |text: &str| glib::markup_escape_text(text).to_string();
    description.set_markup(&format!(
        "{} <a href=\"privacy\">{}</a>",
        escape(t("settings_biometrics.biometrics_desc")),
        escape(t("settings_biometrics.privacy_link"))
    ));
    let parent = window.clone();
    description.connect_activate_link(move |_, _| {
        show_privacy(&parent);
        glib::Propagation::Stop
    });
    about.append(&description);
    column.append(&about);

    let fingers = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).halign(Align::Center).margin_top(8).margin_bottom(8).build();
    column.append(&fingers);
    let note = Label::builder().css_classes(["card-section-sub"]).halign(Align::Center).justify(gtk4::Justification::Center).wrap(true).visible(false).build();
    column.append(&note);

    let switches: Vec<_> = USES.iter().map(|(usage, _)| (*usage, MacSwitch::new(false))).collect();
    let rows: Vec<GtkBox> = USES.iter().zip(&switches).map(|((_, text), (_, switch))| list::row(t(text), None, switch.widget())).collect();
    column.append(&list::section(WIFI_CARD_SQUIRCLE_RADIUS, &rows));

    let (help, help_button) = button::help(t("settings_biometrics.help_tooltip"));
    help.set_halign(Align::End);
    let help_text = Label::builder()
        .label(t("settings_biometrics.help_body"))
        .css_classes(["card-section-sub"])
        .wrap(true)
        .max_width_chars(42)
        .xalign(0.0)
        .margin_top(10)
        .margin_bottom(10)
        .margin_start(12)
        .margin_end(12)
        .build();
    let help_popover = Popover::builder().autohide(true).build();
    popover::set_content(&help_popover, &help_text);
    help_button.set_popover(Some(&help_popover));
    column.append(&help);

    let pane = Rc::new(Pane { window: window.clone(), hint, fingers, note, switches, syncing: Cell::new(false), turn: Cell::new(0) });
    for (index, (usage, switch)) in pane.switches.iter().enumerate() {
        let (me, usage) = (Rc::downgrade(&pane), *usage);
        switch.connect_state_set(move |_, on| {
            if let Some(pane) = me.upgrade().filter(|pane| !pane.syncing.get()) {
                pane.set_use(index, usage, on);
            }
            glib::Propagation::Proceed
        });
    }
    let refresh: Rc<dyn Fn()> = {
        // Los controles del panel lo mantienen vivo; quien lo refresca, no.
        let pane = pane.clone();
        Rc::new(move || pane.refresh())
    };
    let (parent, again) = (window.clone(), refresh.clone());
    change.connect_clicked(move |_| crate::users_sheets::show_own_password(&parent, again.clone()));
    refresh();

    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&column).build();
    (scrolled, refresh)
}

impl Pane {
    fn refresh(self: &Rc<Self>) {
        let hint = LockScreenConfig::load().password_hint;
        self.hint.set_label(&tf("settings_biometrics.configured_hint", &[("hint", hint.trim())]));
        self.hint.set_visible(!hint.trim().is_empty());

        let mut config = BiometricsConfig::load();
        self.syncing.set(true);
        for (usage, switch) in &self.switches {
            switch.set_active(usage.is_on(&mut config));
        }
        self.syncing.set(false);

        self.turn.set(self.turn.get().wrapping_add(1));
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        glib::spawn_future_local(async move {
            let found = biometrics::fingers("").await;
            if let Some(pane) = me.upgrade().filter(|pane| pane.turn.get() == turn) {
                pane.show(found);
            }
        });
    }

    fn show(self: &Rc<Self>, found: Result<Vec<String>, Trouble>) {
        let config = BiometricsConfig::load();
        let note = match &found {
            Ok(_) => None,
            Err(Trouble::NoService) => Some(t("settings_biometrics.no_service")),
            Err(Trouble::Other(text)) => Some(text.as_str()),
            Err(_) => Some(t("settings_biometrics.no_reader")),
        };
        self.note.set_label(note.unwrap_or_default());
        self.note.set_visible(note.is_some());

        while let Some(child) = self.fingers.first_child() {
            self.fingers.remove(&child);
        }
        let enrolled = found.as_deref().unwrap_or_default();
        let mut cells: Vec<gtk4::Widget> = enrolled.iter().map(|finger| self.finger_cell(finger, &finger_name(finger, &config)).upcast()).collect();
        if let Some((finger, name)) = next_finger(enrolled, &config) {
            cells.push(self.add_cell(finger, name, found.is_ok()).upcast());
        }
        for cells in cells.chunks(PER_ROW) {
            let row = GtkBox::builder().halign(Align::Center).build();
            for cell in cells {
                cell.set_size_request(COLUMN, -1);
                row.append(cell);
            }
            self.fingers.append(&row);
        }
        self.sync_sensitive(!enrolled.is_empty());
    }

    /// Sin huellas no hay nada que elegir; y el cambio de usuario se vuelve con el desbloqueo.
    fn sync_sensitive(&self, any: bool) {
        let unlock = self.switches.iter().any(|(usage, switch)| *usage == Use::Unlock && switch.is_active());
        for (usage, switch) in &self.switches {
            switch.set_sensitive(any && (*usage != Use::UserSwitch || unlock));
        }
    }

    fn set_use(self: &Rc<Self>, index: usize, usage: Use, on: bool) {
        change_config(|config| *usage.slot(config) = on);
        if usage == Use::Unlock {
            for (usage, switch) in &self.switches {
                if *usage == Use::UserSwitch {
                    switch.set_sensitive(on);
                }
            }
        }
        if usage != Use::Authorize || !on || biometrics::uses_reader(POLKIT_SERVICE) {
            return;
        }
        // La autorización la decide el sistema: también él tiene que pedir la huella.
        let Some(command) = biometrics::enable_command() else {
            show_mac_alert(&self.window, t("settings_biometrics.system_title"), t("settings_biometrics.system_body"));
            return self.put_back(index);
        };
        let switch = self.switches[index].1.clone();
        switch.set_sensitive(false);
        let me = Rc::downgrade(self);
        in_background(
            move || Command::new("pkexec").args(command).status().is_ok_and(|status| status.success()),
            move |_| {
                switch.set_sensitive(true);
                if let Some(pane) = me.upgrade().filter(|_| !biometrics::uses_reader(POLKIT_SERVICE)) {
                    pane.put_back(index);
                }
            },
        );
    }

    /// Apaga un interruptor que no se pudo encender. El ajuste se queda guardado: no estorba.
    fn put_back(self: &Rc<Self>, index: usize) {
        let me = Rc::downgrade(self);
        // El interruptor todavía está terminando de encenderse.
        glib::idle_add_local_once(move || {
            if let Some(pane) = me.upgrade() {
                pane.syncing.set(true);
                pane.switches[index].1.set_active(false);
                pane.syncing.set(false);
            }
        });
    }

    fn add_cell(self: &Rc<Self>, finger: &'static str, name: String, ready: bool) -> GtkBox {
        let button = Button::builder()
            .child(&Image::builder().icon_name("list-add-symbolic").pixel_size(16).build())
            .has_frame(false)
            .css_classes(["bio-add"])
            .halign(Align::Center)
            .sensitive(ready)
            .build();
        let me = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            let Some(pane) = me.upgrade() else { return };
            // Hasta que se acepte la contraseña no se ve nada más: que no se pida dos veces.
            button.set_sensitive(false);
            biometrics_enroll::start(&pane.window, finger.to_string(), name.clone(), pane.refresher());
        });
        cell(&button, &Label::builder().label(t("settings_biometrics.add_label")).css_classes(["bio-name"]).sensitive(ready).build())
    }

    /// Una huella: al pasar por encima sale el botón de eliminarla y al pulsar el nombre se cambia.
    fn finger_cell(self: &Rc<Self>, finger: &str, name: &str) -> GtkBox {
        let glyph = Overlay::builder().halign(Align::Center).build();
        glyph.set_child(Some(&Image::builder().icon_name("auth-fingerprint-symbolic").pixel_size(30).css_classes(["bio-glyph"]).build()));
        let delete = Button::builder()
            .child(&Image::builder().icon_name("window-close-symbolic").pixel_size(8).build())
            .has_frame(false)
            .css_classes(["bio-delete"])
            .tooltip_text(t("settings_biometrics.delete_tooltip"))
            .halign(Align::Start)
            .valign(Align::Start)
            .opacity(0.0)
            .build();
        glyph.add_overlay(&delete);

        let label = Button::builder()
            .child(&Label::builder().label(name).css_classes(["bio-name"]).ellipsize(gtk4::pango::EllipsizeMode::End).build())
            .has_frame(false)
            .css_classes(["bio-rename"])
            .tooltip_text(t("settings_biometrics.rename_tooltip"))
            .halign(Align::Center)
            .build();
        let entry = Entry::builder().css_classes(["flat", "bio-entry"]).max_length(NAME_LENGTH).xalign(0.5).width_chars(1).max_width_chars(1).build();
        let names = Stack::builder().hhomogeneous(false).vhomogeneous(true).build();
        names.add_named(&label, Some("name"));
        names.add_named(&entry, Some("edit"));

        let (stack, field, current) = (names.downgrade(), entry.clone(), name.to_string());
        label.connect_clicked(move |_| {
            if let Some(stack) = stack.upgrade() {
                field.set_text(&current);
                stack.set_visible_child_name("edit");
                field.grab_focus();
            }
        });
        let (stack, me, id, old) = (names.downgrade(), Rc::downgrade(self), finger.to_string(), name.to_string());
        let accept = Rc::new(move |field: &Entry| {
            let Some(stack) = stack.upgrade().filter(|stack| stack.visible_child_name().as_deref() == Some("edit")) else { return };
            stack.set_visible_child_name("name");
            let new = field.text().trim().to_string();
            if new.is_empty() || new == old {
                return;
            }
            change_config(|config| {
                config.finger_names.insert(id.clone(), new);
            });
            // Fuera de este aviso: al refrescar desaparece el campo que lo da.
            refresh_soon(&me);
        });
        let done = accept.clone();
        entry.connect_activate(move |field| done(field));
        let leave = EventControllerFocus::new();
        let field = entry.downgrade();
        leave.connect_leave(move |_| {
            if let Some(field) = field.upgrade() {
                accept(&field);
            }
        });
        entry.add_controller(leave);
        let escape = EventControllerKey::new();
        let stack = names.downgrade();
        escape.connect_key_pressed(move |_, key, _, _| {
            if key != gtk4::gdk::Key::Escape {
                return glib::Propagation::Proceed;
            }
            if let Some(stack) = stack.upgrade() {
                stack.set_visible_child_name("name");
            }
            glib::Propagation::Stop
        });
        entry.add_controller(escape);

        let (me, finger, name) = (Rc::downgrade(self), finger.to_string(), name.to_string());
        let shown = delete.clone();
        delete.connect_clicked(move |_| {
            if let Some(pane) = me.upgrade() {
                pane.ask_delete(&finger, &name);
            }
        });
        let cell = cell(&glyph, &names);
        let hover = EventControllerMotion::new();
        let hidden = shown.clone();
        hover.connect_enter(move |_, _, _| shown.set_opacity(1.0));
        hover.connect_leave(move |_| hidden.set_opacity(0.0));
        cell.add_controller(hover);
        cell
    }

    fn ask_delete(self: &Rc<Self>, finger: &str, name: &str) {
        let (me, finger) = (Rc::downgrade(self), finger.to_string());
        show_mac_confirm(
            &self.window,
            &tf("settings_biometrics.delete_title", &[("name", name)]),
            t("settings_biometrics.delete_body"),
            t("common.delete"),
            surface::Pill::Accent,
            move || {
                let (me, finger) = (me.clone(), finger.clone());
                glib::spawn_future_local(async move {
                    let outcome = match Reader::claim().await {
                        Ok(reader) => reader.delete(&finger).await,
                        Err(trouble) => Err(trouble),
                    };
                    let Some(pane) = me.upgrade() else { return };
                    match outcome {
                        Ok(()) => change_config(|config| {
                            config.finger_names.remove(&finger);
                        }),
                        Err(trouble) => show_trouble(&pane.window, t("settings_biometrics.delete_error"), &trouble),
                    }
                    pane.refresh();
                });
            },
        );
    }

    fn refresher(self: &Rc<Self>) -> Rc<dyn Fn()> {
        let me = Rc::downgrade(self);
        Rc::new(move || refresh_soon(&me))
    }
}

fn refresh_soon(pane: &Weak<Pane>) {
    let pane = pane.clone();
    glib::idle_add_local_once(move || {
        if let Some(pane) = pane.upgrade() {
            pane.refresh();
        }
    });
}

/// Un elemento de la tira: el dibujo y debajo su nombre.
fn cell(picture: &impl IsA<gtk4::Widget>, name: &impl IsA<gtk4::Widget>) -> GtkBox {
    let cell = GtkBox::builder().orientation(Orientation::Vertical).spacing(5).build();
    cell.append(picture);
    cell.append(name);
    cell
}

fn show_privacy(window: &ApplicationWindow) {
    let sheet = Sheet::new(window, t("settings_biometrics.privacy_title"), 480);
    sheet.body.append(&Label::builder().label(t("settings_biometrics.privacy_title")).css_classes(["mac-alert-title"]).xalign(0.0).build());
    for text in ["privacy_stays", "privacy_stored", "privacy_password", "privacy_delete"] {
        let text = t(&format!("settings_biometrics.{text}"));
        sheet.body.append(&Label::builder().label(text).css_classes(["bio-enroll-body"]).wrap(true).max_width_chars(64).xalign(0.0).build());
    }
    sheet.closing_button(t("settings_wifi.ok_short"), surface::Pill::Accent);
    sheet.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_finger_takes_the_first_free_place_and_number() {
        let mut config = BiometricsConfig::default();
        let first = next_finger(&[], &config).unwrap();
        assert_eq!(first.0, "right-index-finger");
        config.finger_names.insert(first.0.into(), first.1.clone());
        config.finger_names.insert("right-thumb".into(), "Guitarra".into());
        let enrolled = ["right-index-finger".to_string(), "right-thumb".to_string()];
        let second = next_finger(&enrolled, &config).unwrap();
        assert_eq!(second.0, "left-index-finger");
        assert_ne!(second.1, first.1);
        assert_eq!(finger_name("right-thumb", &config), "Guitarra");
        // El nombre de una huella que ya no está vuelve a quedar libre.
        assert_eq!(next_finger(&enrolled[1..], &config).unwrap(), first);
        // Registrada fuera de Ajustes: se llama como su dedo.
        assert_eq!(finger_name("left-thumb", &config), t("settings_biometrics.finger_left_thumb"));
        let all: Vec<String> = FINGERS.iter().map(|finger| finger.to_string()).collect();
        assert!(next_finger(&all, &config).is_none());
    }
}

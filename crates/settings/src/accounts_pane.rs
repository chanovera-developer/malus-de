//! Cuentas de Internet: la lista y la ficha de cada cuenta. Las guarda GNOME Online Accounts ([`crate::goa`]);
//! para agregarlas, [`crate::accounts_add`].

use crate::accounts_check as check;
use crate::goa::{self, Account, Brand, Problem};
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::sharing::{self, Failure};
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{card, help, note, rows, title, Sheet};
use crate::vpn_l2tp::field_row;
use crate::{accounts_add, goa_sign_in};
use gtk4::prelude::*;
use gtk4::{Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, Orientation, PolicyType, ScrolledWindow, Widget};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::switch::MacSwitch;
use malus_de_ui::{badge, button, list, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub const ACCOUNTS_PANEL_ID: &str = "accounts";

type Rgb = (f64, f64, f64);

/// El icono de una cuenta: el de GOA, si está, o una insignia.
pub(crate) fn brand_icon(brand: Brand, size: i32) -> Widget {
    let logo = match brand {
        Brand::Google => "goa-account-google",
        Brand::Microsoft => "goa-account-ms365",
        Brand::Exchange => "goa-account-exchange",
        Brand::Nextcloud => "goa-account-owncloud",
        _ => "",
    };
    let has = |name: &str| gtk4::gdk::Display::default().is_some_and(|display| gtk4::IconTheme::for_display(&display).has_icon(name));
    if !logo.is_empty() && has(logo) {
        return Image::builder().icon_name(logo).pixel_size(size).valign(Align::Center).build().upcast();
    }
    const BLUE: [Rgb; 2] = [(0.14, 0.54, 1.00), (0.04, 0.42, 0.90)];
    const CYAN: [Rgb; 2] = [(0.24, 0.72, 0.98), (0.10, 0.54, 0.88)];
    const ORANGE: [Rgb; 2] = [(1.00, 0.62, 0.08), (0.90, 0.45, 0.02)];
    const VIOLET: [Rgb; 2] = [(0.55, 0.36, 0.90), (0.42, 0.24, 0.78)];
    const GRAY: [Rgb; 2] = [(0.56, 0.57, 0.60), (0.43, 0.44, 0.48)];
    let (icon, [top, bottom]) = match brand {
        Brand::ICloud | Brand::Nextcloud => ("weather-overcast-symbolic", CYAN),
        Brand::Google | Brand::Microsoft | Brand::Exchange | Brand::Fastmail | Brand::Mail => ("mail-unread-symbolic", BLUE),
        Brand::Yahoo => ("mail-unread-symbolic", VIOLET),
        Brand::Aol => ("mail-unread-symbolic", GRAY),
        Brand::Dav => ("x-office-calendar-symbolic", ORANGE),
        Brand::Other => ("goa-panel-symbolic", GRAY),
    };
    let badge = badge::badge(size, icon, size * 6 / 10, f64::from(size) * 0.27, top, bottom);
    badge.set_valign(Align::Center);
    badge.upcast()
}

struct Pane {
    window: ApplicationWindow,
    list: GtkBox,
    add: Button,
    busy: Cell<bool>,
    /// Lo que se ve, para no rehacer la lista si no cambia.
    shown: RefCell<Option<Vec<Account>>>,
    waiting: Cell<bool>,
}

pub fn create_accounts_pane(window: &ApplicationWindow) -> (ScrolledWindow, Rc<dyn Fn()>) {
    let content = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    let list = GtkBox::builder().orientation(Orientation::Vertical).build();
    content.append(&card(&list));
    let footer = GtkBox::builder().spacing(8).halign(Align::End).build();
    let (wrap, add) = button::pill(t("settings_accounts.add_account_btn"), surface::Pill::Soft);
    footer.append(&wrap);
    footer.append(&help(t("settings_accounts.help_body")));
    content.append(&footer);

    let pane = Rc::new(Pane { window: window.clone(), list, add, busy: Cell::new(false), shown: RefCell::new(None), waiting: Cell::new(false) });
    pane.fill(Vec::new());
    let me = Rc::downgrade(&pane);
    pane.add.connect_clicked(move |_| {
        if let Some(pane) = me.upgrade() {
            pane.add_account();
        }
    });
    let me = Rc::downgrade(&pane);
    goa::watch(move || {
        // Un cambio son varias señales seguidas.
        let Some(pane) = me.upgrade().filter(|pane| !pane.waiting.replace(true)) else { return };
        glib::timeout_add_local_once(Duration::from_millis(150), move || {
            pane.waiting.set(false);
            pane.refresh();
        });
    });
    pane.refresh();
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&content).build();
    // El panel vive lo que su función de refresco.
    (scrolled, Rc::new(move || pane.refresh()))
}

impl Pane {
    fn refresh(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        in_background(
            || if goa::installed() { goa::accounts() } else { Ok(Vec::new()) },
            move |accounts| {
                let Some(pane) = me.upgrade() else { return };
                match accounts {
                    Ok(accounts) => pane.fill(accounts),
                    Err(problem) => tracing::warn!("no se pudieron leer las cuentas de GOA: {}", problem.text()),
                }
            },
        );
    }

    fn fill(self: &Rc<Self>, accounts: Vec<Account>) {
        if self.shown.borrow().as_ref() == Some(&accounts) {
            return;
        }
        // Si no, el foco de una fila que desaparece salta a «Buscar».
        if gtk4::prelude::GtkWindowExt::focus(&self.window).is_some_and(|focus| focus.is_ancestor(&self.list)) {
            gtk4::prelude::GtkWindowExt::set_focus(&self.window, None::<&Widget>);
        }
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        if accounts.is_empty() {
            let row = list::empty_row();
            let empty = note(t("settings_accounts.empty"));
            empty.set_hexpand(true);
            row.append(&empty);
            self.list.append(&row);
        }
        for (index, account) in accounts.iter().enumerate() {
            if index > 0 {
                self.list.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            }
            self.list.append(&self.row(account));
        }
        self.shown.replace(Some(accounts));
    }

    fn row(self: &Rc<Self>, account: &Account) -> Button {
        let row = GtkBox::builder().spacing(12).build();
        row.append(&brand_icon(account.brand, 28));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).valign(Align::Center).build();
        let name = format!("{} · {}", account.name(), account.shown);
        texts.append(&Label::builder().label(&name).css_classes(["wifi-row-title"]).xalign(0.0).ellipsize(gtk4::pango::EllipsizeMode::End).build());
        let about = note(&if account.needs_attention() { t("settings_accounts.attention").to_string() } else { account.summary() });
        if account.needs_attention() {
            about.add_css_class("accounts-attention");
        }
        texts.append(&about);
        row.append(&texts);
        row.append(&Image::builder().icon_name("go-next-symbolic").pixel_size(13).css_classes(["wifi-chevron"]).valign(Align::Center).build());
        let button = Button::builder().child(&row).css_classes(["wifi-nav-row"]).has_frame(false).hexpand(true).build();
        let (me, account) = (Rc::downgrade(self), account.clone());
        button.connect_clicked(move |_| {
            if let Some(pane) = me.upgrade() {
                pane.show_account(&account);
            }
        });
        button
    }

    // ---- Agregar ----

    /// Abre la hoja de agregar. Si falta GOA, antes ofrece instalarlo.
    fn add_account(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let pane = self.clone();
        in_background(goa::installed, move |installed| {
            if installed {
                return pane.show_add();
            }
            let me = pane.clone();
            show_mac_confirm(
                &pane.window,
                t("settings_accounts.install_title"),
                t("settings_accounts.install_body"),
                t("settings_general.sharing_install_btn"),
                surface::Pill::Accent,
                move || me.install(),
            );
        });
    }

    fn install(self: &Rc<Self>) {
        self.set_busy(true);
        let pane = self.clone();
        in_background(sharing::install_accounts, move |outcome| {
            pane.set_busy(false);
            match outcome {
                Ok(()) => pane.show_add(),
                Err(Failure::Message(text)) => show_mac_alert(&pane.window, t("settings_accounts.install_error"), &text),
                Err(_) => {}
            }
        });
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.add.set_sensitive(!busy);
        button::set_text(&self.add, t(if busy { "settings_printers.installing" } else { "settings_accounts.add_account_btn" }));
    }

    fn show_add(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        accounts_add::show(&self.window, move || {
            if let Some(pane) = me.upgrade() {
                pane.refresh();
            }
        });
    }

    // ---- Ficha de una cuenta ----

    fn show_account(self: &Rc<Self>, account: &Account) {
        let sheet = Sheet::new(&self.window, account.name(), 440);
        let head = GtkBox::builder().spacing(12).margin_bottom(4).build();
        head.append(&brand_icon(account.brand, 40));
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).valign(Align::Center).build();
        texts.append(&Label::builder().label(account.name()).css_classes(["accounts-name"]).xalign(0.0).build());
        texts.append(&note(&account.shown));
        head.append(&texts);
        sheet.body.append(&head);

        if account.needs_attention() {
            sheet.body.append(&self.sign_in_again(account, &sheet));
        }
        let services = account.services();
        if services.is_empty() {
            sheet.body.append(&note(t("settings_accounts.no_services")));
        } else {
            let lines: Vec<GtkBox> = services.into_iter().map(|(service, on)| self.service_row(account, service, on)).collect();
            sheet.body.append(&rows(&lines));
            let about = note(t(if account.brand == Brand::Google { "settings_accounts.uses_google" } else { "settings_accounts.uses" }));
            about.set_margin_start(10);
            about.set_margin_end(10);
            sheet.body.append(&about);
        }

        let delete = sheet.left_button(t("settings_accounts.delete_account_btn"));
        delete.set_sensitive(!account.locked());
        let (me, dialog, account) = (Rc::downgrade(self), sheet.dialog.clone(), account.clone());
        delete.connect_clicked(move |_| {
            let Some(pane) = me.upgrade() else { return };
            let (dialog, account, after) = (dialog.clone(), account.clone(), pane.clone());
            let question = tf("settings_accounts.delete_title", &[("name", account.name()), ("account", &account.shown)]);
            show_mac_confirm(&pane.window, &question, t("settings_accounts.delete_body"), t("common.delete"), surface::Pill::Accent, move || {
                crate::close_attached_modal(&dialog);
                let (account, pane) = (account.clone(), after.clone());
                in_background(move || account.remove(), move |result| pane.finished(result));
            });
        });
        let ok = sheet.closing_button(t("settings_wallet.done"), surface::Pill::Accent);
        sheet.present();
        ok.grab_focus();
    }

    fn service_row(self: &Rc<Self>, account: &Account, service: goa::Service, on: bool) -> GtkBox {
        let switch = MacSwitch::new(on);
        let row = list::row(service.name(), None, switch.widget());
        let (me, account) = (Rc::downgrade(self), account.clone());
        switch.connect_state_set(move |_, on| {
            if let Some(pane) = me.upgrade() {
                let account = account.clone();
                in_background(move || account.set_service(service, on), move |result| pane.finished(result));
            }
            glib::Propagation::Proceed
        });
        row
    }

    fn finished(self: &Rc<Self>, result: Result<(), Problem>) {
        if let Err(problem) = result {
            show_mac_alert(&self.window, t("settings_accounts.change_error"), &problem.text());
        }
        self.refresh();
    }

    /// Lo que se ve cuando el servicio ya no acepta la cuenta.
    fn sign_in_again(self: &Rc<Self>, account: &Account, sheet: &Sheet) -> gtk4::Overlay {
        let row = list::empty_row();
        let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).hexpand(true).build();
        texts.append(&title(t("settings_accounts.attention")));
        texts.append(&note(t(if account.signs_in_with_browser() { "settings_accounts.attention_browser" } else { "settings_accounts.attention_password" })));
        row.append(&texts);
        let (wrap, again) = button::pill(t("settings_accounts.sign_in_btn"), surface::Pill::Soft);
        wrap.set_valign(Align::Center);
        row.append(&wrap);
        let (me, account, dialog) = (Rc::downgrade(self), account.clone(), sheet.dialog.clone());
        again.connect_clicked(move |_| {
            let Some(pane) = me.upgrade() else { return };
            crate::close_attached_modal(&dialog);
            if account.signs_in_with_browser() {
                let entry = &account.entries[0];
                goa_sign_in::sign_in(&entry.provider, Some(&entry.id), &gio::Cancellable::new(), move |result| match result {
                    Err(Problem::Cancelled) => {}
                    result => pane.finished(result),
                });
            } else {
                pane.ask_password(&account);
            }
        });
        rows(&[row])
    }

    fn ask_password(self: &Rc<Self>, account: &Account) {
        let sheet = Sheet::plain(&self.window, account.name(), 400);
        sheet.body.append(&title(&tf("settings_accounts.new_password", &[("account", &account.shown)])));
        let (row, entry) = field_row(t("settings_accounts.password"), t("settings_wallet.required"), "", true);
        sheet.body.append(&rows(&[row]));
        if check::preset(account.brand).is_some() {
            sheet.body.append(&note(t("settings_accounts.app_password_note")));
        }
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let ok = sheet.button(t("settings_accounts.sign_in_short"), surface::Pill::Accent);
        ok.set_sensitive(false);
        let button = ok.clone();
        entry.connect_changed(move |entry| button.set_sensitive(!entry.text().is_empty()));
        let button = ok.clone();
        entry.connect_activate(move |_| button.emit_clicked());
        let (me, account, dialog, text) = (Rc::downgrade(self), account.clone(), sheet.dialog.clone(), entry.clone());
        ok.connect_clicked(move |ok| {
            let Some(pane) = me.upgrade().filter(|_| ok.is_sensitive()) else { return };
            crate::close_attached_modal(&dialog);
            let (account, password) = (account.clone(), text.text().to_string());
            in_background(move || account.set_password(&password), move |result| pane.finished(result));
        });
        sheet.present();
        entry.grab_focus();
    }
}

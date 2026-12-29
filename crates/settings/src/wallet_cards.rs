//! Wallet > Tarjetas en autorrelleno: pide la contraseña y enseña las tarjetas guardadas en Malus y las
//! de los navegadores. Al salir de la página, o tras un rato con Ajustes en segundo plano, se bloquea.

use crate::link_privacy;
use crate::mac_dialogs::show_mac_confirm;
use crate::sharing_pane::in_background;
use crate::sharing_sheets::{note, rows, title, Sheet};
use crate::vpn_l2tp::field_row;
use crate::wallet_store::{self as store, Brand, BrowserCard, Card};
use crate::wifi_pane::copy_secret;
use gtk4::cairo::Context;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, DrawingArea, Entry, EventControllerFocus, InputPurpose, Label, Orientation, Overlay, PasswordEntry, PolicyType, ScrolledWindow, Stack, Window,
};
use malus_de_biometrics::{self as biometrics, Event, Purpose, Watch};
use malus_de_common::i18n::{t, tf};
use malus_de_common::pam_auth;
use malus_de_ui::tokens::Rgba;
use malus_de_ui::{button, field, glass, list, paint, shape, surface};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

pub(crate) const PANEL_ID: &str = "wallet-cards";

/// Lo que aguanta abierta con Ajustes en segundo plano, como Contraseñas.
const IDLE_LOCK: Duration = Duration::from_secs(5 * 60);

struct Page {
    window: ApplicationWindow,
    stack: Stack,
    entry: PasswordEntry,
    error: Label,
    list: GtkBox,
    /// Cambia al bloquear: descarta lo que se estaba leyendo.
    turn: Cell<u32>,
    idle: RefCell<Option<glib::SourceId>>,
    sheet: glib::WeakRef<Window>,
    body: Label,
    /// La huella, mientras la página está bloqueada y a la vista.
    finger: RefCell<Option<Watch>>,
    /// Demasiadas huellas equivocadas: hasta que se escriba la contraseña no se vuelve a escuchar.
    finger_spent: Cell<bool>,
}

pub(crate) fn create(window: &ApplicationWindow) -> ScrolledWindow {
    let entry = PasswordEntry::builder().placeholder_text(t("settings_wallet.password")).width_request(240).halign(Align::Center).build();
    let error = Label::builder().css_classes(["wallet-lock-error"]).visible(false).build();
    let list = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).css_classes(["wifi-content-pane"]).valign(Align::Start).build();
    let stack = Stack::builder().vhomogeneous(false).vexpand(true).build();
    let body = Label::builder().css_classes(["wallet-lock-body"]).justify(gtk4::Justification::Center).wrap(true).max_width_chars(44).build();
    stack.add_named(&locked_view(&body, &entry, &error), Some("locked"));
    stack.add_named(&list, Some("cards"));
    let scrolled = ScrolledWindow::builder().hscrollbar_policy(PolicyType::Never).hexpand(true).vexpand(true).child(&stack).build();

    let page = Rc::new(Page {
        window: window.clone(),
        stack,
        entry,
        error,
        list,
        turn: Cell::new(0),
        idle: RefCell::new(None),
        sheet: glib::WeakRef::new(),
        body,
        finger: RefCell::new(None),
        finger_spent: Cell::new(false),
    });
    page.offer_finger(false);
    let me = Rc::downgrade(&page);
    page.entry.connect_activate(move |_| {
        if let Some(page) = me.upgrade() {
            page.try_unlock();
        }
    });
    let me = Rc::downgrade(&page);
    scrolled.connect_map(move |_| {
        // Aún no se puede dar el foco: la página está entrando.
        let me = me.clone();
        glib::idle_add_local_once(move || {
            if let Some(page) = me.upgrade() {
                page.sync_finger();
                page.entry.grab_focus();
            }
        });
    });
    let me = Rc::downgrade(&page);
    window.connect_is_active_notify(move |window| {
        let Some(page) = me.upgrade() else { return };
        page.sync_finger();
        if let Some(id) = page.idle.borrow_mut().take() {
            id.remove();
        }
        // Las hojas son ventanas de Ajustes: con una abierta la principal no está activa.
        if window.is_active() {
            return;
        }
        let me = Rc::downgrade(&page);
        let id = glib::timeout_add_local_once(IDLE_LOCK, move || {
            if let Some(page) = me.upgrade() {
                page.idle.borrow_mut().take();
                page.lock();
            }
        });
        page.idle.replace(Some(id));
    });
    // La página vive lo que su widget.
    scrolled.connect_unmap(move |_| page.lock());
    scrolled
}

fn locked_view(body: &Label, entry: &PasswordEntry, error: &Label) -> GtkBox {
    let view = GtkBox::builder().orientation(Orientation::Vertical).halign(Align::Center).valign(Align::Center).vexpand(true).margin_start(24).margin_end(24).build();
    let padlock = DrawingArea::builder().content_width(64).content_height(72).halign(Align::Center).build();
    padlock.set_draw_func(|area, cr, w, _| {
        let ink = paint::foreground(area).with_alpha(0.16);
        cr.scale(f64::from(w) / 64.0, f64::from(w) / 64.0);
        // El arco y el cuerpo no se solapan: con transparencia se notaría.
        cr.set_line_width(7.0);
        cr.move_to(17.5, 31.0);
        cr.line_to(17.5, 19.0);
        cr.arc(32.0, 19.0, 14.5, std::f64::consts::PI, 0.0);
        cr.line_to(46.5, 31.0);
        shape::stroke_preserve(cr, ink);
        cr.new_path();
        shape::squircle(cr, 6.0, 31.0, 52.0, 40.0, 9.0);
        shape::fill(cr, ink);
    });
    view.append(&padlock);
    view.append(&Label::builder().label(t("settings_wallet.locked_title")).css_classes(["wallet-lock-title"]).margin_top(14).build());
    view.append(body);
    let field = field::wrap(entry, None);
    field.set_halign(Align::Center);
    field.set_margin_top(12);
    view.append(&field);
    view.append(error);
    view
}

impl Page {
    fn lock(self: &Rc<Self>) {
        self.turn.set(self.turn.get() + 1);
        self.entry.set_text("");
        self.entry.set_sensitive(true);
        self.error.set_visible(false);
        self.stack.set_visible_child_name("locked");
        self.clear();
        self.sync_finger();
        if let Some(sheet) = self.sheet.upgrade() {
            crate::close_attached_modal(&sheet);
        }
    }

    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
    }

    fn try_unlock(self: &Rc<Self>) {
        let mut password = self.entry.text().to_string();
        if password.is_empty() {
            return;
        }
        self.entry.set_sensitive(false);
        self.error.set_visible(false);
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        in_background(
            move || {
                let right = biometrics::verify_password(&pam_auth::current_username(), &password);
                pam_auth::zeroize_string(&mut password);
                right
            },
            move |right| {
                let Some(page) = me.upgrade().filter(|page| page.turn.get() == turn) else { return };
                page.entry.set_sensitive(true);
                page.entry.set_text("");
                match right {
                    Ok(true) => page.open(),
                    Ok(false) => page.complain(t("settings_wallet.wrong_password")),
                    Err(err) => {
                        tracing::warn!("no se pudo comprobar la contraseña: {err}");
                        page.complain(t("settings_wallet.cannot_check"));
                    }
                }
            },
        );
    }

    fn open(self: &Rc<Self>) {
        self.finger_spent.set(false);
        self.finger.take();
        self.offer_finger(false);
        self.reload();
    }

    /// Escucha la huella solo con la página bloqueada y a la vista: el lector es uno para todos.
    fn sync_finger(self: &Rc<Self>) {
        let locked = self.stack.visible_child_name().as_deref() == Some("locked");
        if !locked || !self.stack.is_mapped() || !self.window.is_active() {
            self.finger.take();
            return self.offer_finger(false);
        }
        if self.finger.borrow().is_some() || self.finger_spent.get() {
            return;
        }
        let me = Rc::downgrade(self);
        let watch = biometrics::watch(Purpose::Wallet, move |event| {
            let Some(page) = me.upgrade() else { return };
            page.offer_finger(!matches!(event, Event::Away | Event::TooMany));
            match event {
                Event::Match => {
                    page.error.set_visible(false);
                    page.open();
                }
                Event::NoMatch => page.complain(t("settings_wallet.finger_no_match")),
                Event::Retry(_) => page.complain(t("settings_wallet.finger_retry")),
                Event::TooMany => {
                    page.finger_spent.set(true);
                    page.complain(t("settings_wallet.finger_too_many"));
                }
                Event::Ready | Event::Away => {}
            }
        });
        self.finger.replace(Some(watch));
    }

    fn offer_finger(&self, listening: bool) {
        let user = glib::real_name().to_string_lossy().into_owned();
        let user = if user.is_empty() || user == "Unknown" { crate::sharing_pane::user() } else { user };
        let text = if listening { "settings_wallet.locked_body_finger" } else { "settings_wallet.locked_body" };
        self.body.set_label(&tf(text, &[("user", &user)]));
    }

    fn complain(&self, text: &str) {
        self.error.set_label(text);
        self.error.set_visible(true);
        self.entry.grab_focus();
    }

    /// Lee las tarjetas y las enseña. Solo se llama con la página desbloqueada.
    fn reload(self: &Rc<Self>) {
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        in_background(
            || (store::load(), store::browser_cards()),
            move |(saved, browsers)| {
                if let Some(page) = me.upgrade().filter(|page| page.turn.get() == turn) {
                    page.show(saved, browsers);
                }
            },
        );
    }

    fn show(self: &Rc<Self>, saved: Result<Vec<Card>, String>, browsers: Vec<BrowserCard>) {
        // Si se quita el botón que tiene el foco, GTK se lo da a «Buscar».
        GtkWindowExt::set_focus(&self.window, None::<&gtk4::Widget>);
        self.clear();
        let mut lines = Vec::new();
        let failed = saved.is_err();
        match saved {
            Ok(cards) => {
                for card in cards {
                    let (row, info) = card_row(card.brand(), card.title(), &dots(card.last4()));
                    let me = Rc::downgrade(self);
                    info.connect_clicked(move |_| {
                        if let Some(page) = me.upgrade() {
                            page.edit(Some(card.clone()));
                        }
                    });
                    lines.push(row);
                }
            }
            Err(err) => {
                tracing::warn!("no se pudieron leer las tarjetas del llavero: {err}");
                lines.push(plain_row(t("settings_wallet.keyring_error")));
            }
        }
        let any_browser = !browsers.is_empty();
        for card in browsers {
            let name = browser_title(&card);
            let detail = match (card.last4.is_empty(), card.expiry.is_empty()) {
                (false, _) => dots(&card.last4),
                (true, false) => tf("settings_wallet.expires", &[("date", &card.expiry)]),
                (true, true) => card.holder.clone(),
            };
            // «Tarjeta de Brave» ya lo dice.
            let from = Some(card.browser.to_string()).filter(|browser| !name.contains(browser.as_str()));
            let detail = [Some(detail).filter(|d| !d.is_empty()), from].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let (row, info) = card_row(card.brand, &name, &detail);
            let me = Rc::downgrade(self);
            info.connect_clicked(move |_| {
                if let Some(page) = me.upgrade() {
                    page.show_browser_card(&card);
                }
            });
            lines.push(row);
        }
        if lines.is_empty() {
            lines.push(plain_row(t("settings_wallet.no_cards")));
        }
        let (wrap, add) = button::pill(t("settings_wallet.add_card"), surface::Pill::Soft);
        wrap.set_halign(Align::End);
        wrap.set_hexpand(true);
        add.set_sensitive(!failed);
        let me = Rc::downgrade(self);
        add.connect_clicked(move |_| {
            if let Some(page) = me.upgrade() {
                page.edit(None);
            }
        });
        let last = list::empty_row();
        last.append(&wrap);
        lines.push(last);
        self.list.append(&rows(&lines));
        if any_browser {
            let note = note(t("settings_wallet.browser_note"));
            note.set_margin_start(10);
            note.set_margin_end(10);
            self.list.append(&note);
        }
        self.stack.set_visible_child_name("cards");
    }

    /// Hoja para agregar una tarjeta, o para ver y cambiar una guardada.
    fn edit(self: &Rc<Self>, old: Option<Card>) {
        let adding = old.is_none();
        let old = old.unwrap_or_default();
        let (sheet, art, column) = card_sheet(&self.window, if adding { t("settings_wallet.fill_in") } else { old.title() });
        let required = t("settings_wallet.required");
        let (holder_row, holder) = field_row(t("settings_wallet.holder"), required, &old.holder, false);
        let (number_row, number) = field_row(t("settings_wallet.number"), required, &store::grouped(&old.number), false);
        let (expiry_row, expiry) = field_row(t("settings_wallet.expiry"), t("settings_wallet.expiry_hint"), &old.expiry, false);
        let (label_row, label) = field_row(t("settings_wallet.label"), t("settings_wallet.optional"), &old.label, false);
        number.set_input_purpose(InputPurpose::Digits);
        if !old.number.is_empty() {
            let copy = button::icon("edit-copy-symbolic", t("settings_wallet.copy_number"));
            let secret = old.number.clone();
            copy.connect_clicked(move |copy| {
                if copy_secret(&secret) {
                    copy.set_tooltip_text(Some(t("settings_wallet.copied")));
                    copy.set_icon_name("object-select-symbolic");
                }
            });
            number_row.append(&copy);
        }
        column.append(&rows(&[holder_row, number_row, expiry_row, label_row]));
        let hint = note("");
        hint.set_margin_start(10);
        column.append(&hint);

        if !adding {
            let delete = sheet.left_button(t("settings_wallet.delete_card"));
            let (me, dialog, id, name) = (Rc::downgrade(self), sheet.dialog.clone(), old.id.clone(), old.title().to_string());
            delete.connect_clicked(move |_| {
                let Some(page) = me.upgrade() else { return };
                let (me, dialog, id) = (me.clone(), dialog.clone(), id.clone());
                show_mac_confirm(
                    &page.window,
                    &tf("settings_wallet.delete_title", &[("name", &name)]),
                    t("settings_wallet.delete_body"),
                    t("common.delete"),
                    surface::Pill::Accent,
                    move || {
                        crate::close_attached_modal(&dialog);
                        let id = id.clone();
                        if let Some(page) = me.upgrade() {
                            page.apply(move || store::delete(&id));
                        }
                    },
                );
            });
        }
        sheet.closing_button(t("common.cancel"), surface::Pill::Soft);
        let done = sheet.button(t("settings_wallet.done"), surface::Pill::Accent);

        let written = {
            let (holder, number, expiry, label) = (holder.clone(), number.clone(), expiry.clone(), label.clone());
            move || Card {
                id: old.id.clone(),
                label: label.text().trim().to_string(),
                holder: holder.text().trim().to_string(),
                number: store::digits(&number.text()).into(),
                expiry: expiry.text().trim().to_string(),
                ..Card::default()
            }
        };
        let check = {
            let (written, done) = (written.clone(), done.clone());
            move || {
                let card = written();
                let (number_ok, expiry) = (store::is_card_number(&card.number), store::expiry(&card.expiry));
                done.set_sensitive(number_ok && expiry.is_some() && !card.holder.is_empty());
                // Solo se queja de lo que ya está escrito del todo.
                hint.set_label(if !number_ok && card.number.len() >= 15 {
                    t("settings_wallet.bad_number")
                } else if expiry.is_none() && card.expiry.len() >= 5 {
                    t("settings_wallet.bad_expiry")
                } else {
                    ""
                });
                art.show(card);
            }
        };
        check();
        for entry in [&holder, &number, &expiry, &label] {
            let check = check.clone();
            entry.connect_changed(move |_| check());
            let done = done.clone();
            entry.connect_activate(move |_| done.emit_clicked());
        }
        // Al dejar el campo: el número en grupos y «0829» como «08/29».
        tidy_on_leave(&number, |text| store::grouped(&store::digits(text)));
        tidy_on_leave(&expiry, |text| store::expiry(text).unwrap_or_else(|| text.to_string()));

        let (me, dialog) = (Rc::downgrade(self), sheet.dialog.clone());
        done.connect_clicked(move |done| {
            let Some(page) = me.upgrade().filter(|_| done.is_sensitive()) else { return };
            let mut card = written();
            card.expiry = store::expiry(&card.expiry).unwrap_or_default();
            crate::close_attached_modal(&dialog);
            page.apply(move || store::save(card));
        });
        self.sheet.set(Some(&sheet.dialog));
        sheet.present();
        if adding {
            holder.grab_focus();
        }
    }

    /// Cambia algo en el llavero y vuelve a leerlo.
    fn apply(self: &Rc<Self>, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let (me, turn) = (Rc::downgrade(self), self.turn.get());
        in_background(work, move |result| {
            let Some(page) = me.upgrade() else { return };
            if let Err(err) = result {
                tracing::warn!("no se pudo cambiar el llavero: {err}");
                crate::mac_dialogs::show_mac_alert(&page.window, t("settings_wallet.save_error"), t("settings_wallet.keyring_error"));
            }
            // Si se ha bloqueado mientras tanto, recargar la volvería a abrir.
            if page.turn.get() == turn {
                page.reload();
            }
        });
    }

    /// Lo que se sabe de una tarjeta de un navegador. No se cambia desde aquí.
    fn show_browser_card(self: &Rc<Self>, card: &BrowserCard) {
        let (sheet, art, column) = card_sheet(&self.window, &browser_title(card));
        let shown = |text: &str| if text.is_empty() { "—".to_string() } else { text.to_string() };
        let number = if card.last4.is_empty() { tf("settings_wallet.only_in", &[("browser", card.browser)]) } else { dots(&card.last4) };
        let line = |title: &str, value: &str| list::value_row(title, value).0;
        column.append(&rows(&[
            line(t("settings_wallet.holder"), &shown(&card.holder)),
            line(t("settings_wallet.number"), &number),
            line(t("settings_wallet.expiry"), &shown(&card.expiry)),
        ]));
        let why = note(&tf("settings_wallet.browser_card_note", &[("browser", card.browser)]));
        why.set_margin_start(10);
        column.append(&why);
        art.show(Card { holder: card.holder.clone(), last4: card.last4.clone(), brand: card.brand.name().to_string(), expiry: card.expiry.clone(), ..Card::default() });
        let open = sheet.left_button(&tf("settings_wallet.open_in", &[("browser", card.browser)]));
        let command = card.open.clone();
        open.connect_clicked(move |_| {
            let args: Vec<&std::ffi::OsStr> = command.iter().map(AsRef::as_ref).collect();
            // gio recoge el proceso cuando termina.
            if let Err(err) = gio::Subprocess::newv(&args, gio::SubprocessFlags::NONE) {
                tracing::warn!("no se pudo abrir el navegador: {err}");
            }
        });
        let ok = sheet.closing_button(t("settings_wifi.ok_short"), surface::Pill::Accent);
        self.sheet.set(Some(&sheet.dialog));
        sheet.present();
        ok.grab_focus();
    }
}

fn tidy_on_leave(entry: &Entry, tidy: impl Fn(&str) -> String + 'static) {
    let focus = EventControllerFocus::new();
    let weak = entry.downgrade();
    focus.connect_leave(move |_| {
        let Some(entry) = weak.upgrade() else { return };
        let text = tidy(&entry.text());
        if entry.text() != text {
            entry.set_text(&text);
        }
    });
    entry.add_controller(focus);
}

fn dots(last4: &str) -> String {
    if last4.is_empty() { String::new() } else { format!("•••• {last4}") }
}

fn browser_title(card: &BrowserCard) -> String {
    if !card.label.is_empty() {
        card.label.clone()
    } else if card.brand != Brand::Other {
        card.brand.name().to_string()
    } else {
        tf("settings_wallet.card_of", &[("browser", card.browser)])
    }
}

fn plain_row(text: &str) -> GtkBox {
    let row = list::empty_row();
    row.append(&note(text));
    row
}

fn card_row(brand: Brand, name: &str, detail: &str) -> (GtkBox, gtk4::Button) {
    let row = list::empty_row();
    row.set_height_request(52);
    let tile = DrawingArea::builder().content_width(32).content_height(32).valign(Align::Center).build();
    tile.set_draw_func(move |area, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        shape::squircle(cr, 0.5, 0.5, w - 1.0, h - 1.0, 7.0);
        shape::fill(cr, if brand == Brand::Amex { AMEX } else { Rgba::new(1.0, 1.0, 1.0, 1.0) });
        shape::hairline(cr, 0.0, 0.0, w, h, 7.5, paint::foreground(area).with_alpha(0.22));
        paint_brand(cr, brand, w / 2.0, h / 2.0, 1.0, Rgba::new(0.45, 0.45, 0.48, 1.0));
    });
    row.append(&tile);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).valign(Align::Center).build();
    let name = title(name);
    name.set_wrap(false);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    texts.append(&name);
    if !detail.is_empty() {
        texts.append(&note(detail));
    }
    row.append(&texts);
    let info = button::info(t("settings_wallet.details"));
    info.set_valign(Align::Center);
    row.append(&info);
    (row, info)
}

// ---- Dibujo de la tarjeta ----------------------------------------------------------------

const VISA: Rgba = Rgba { r: 0.08, g: 0.20, b: 0.60, a: 1.0 };
const AMEX: Rgba = Rgba { r: 0.0, g: 0.44, b: 0.81, a: 1.0 };

/// Texto centrado en (`cx`, `cy`).
fn paint_text(cr: &Context, text: &str, font: &str, cx: f64, cy: f64, color: Rgba) {
    let layout = pangocairo::functions::create_layout(cr);
    layout.set_font_description(Some(&gtk4::pango::FontDescription::from_string(font)));
    layout.set_text(text);
    let (w, h) = layout.pixel_size();
    cr.move_to(cx - f64::from(w) / 2.0, cy - f64::from(h) / 2.0);
    cr.set_source_rgba(color.r, color.g, color.b, color.a);
    pangocairo::functions::show_layout(cr, &layout);
    cr.new_path();
}

/// Marca de la tarjeta centrada en (`cx`, `cy`); `scale` 1 es la de una fila. `other` es el color de una
/// tarjeta sin marca conocida.
fn paint_brand(cr: &Context, brand: Brand, cx: f64, cy: f64, scale: f64, other: Rgba) {
    let px = |size: f64| (size * scale).round();
    match brand {
        Brand::Visa => paint_text(cr, "VISA", &format!("Inter Italic Heavy {}px", px(10.0)), cx, cy, VISA),
        Brand::Amex => paint_text(cr, "AMEX", &format!("Inter Heavy {}px", px(9.0)), cx, cy, Rgba::new(1.0, 1.0, 1.0, 1.0)),
        Brand::Mastercard => {
            let r = 6.5 * scale;
            for (x, color) in [(-0.62, Rgba::new(0.92, 0.0, 0.11, 1.0)), (0.62, Rgba::new(0.97, 0.62, 0.11, 0.88))] {
                cr.arc(cx + r * x, cy, r, 0.0, std::f64::consts::TAU);
                shape::fill(cr, color);
            }
        }
        Brand::Other => {
            let (w, h) = (17.0 * scale, 12.0 * scale);
            let (x, y) = (cx - w / 2.0, cy - h / 2.0);
            cr.set_line_width(1.3 * scale);
            shape::squircle(cr, x, y, w, h, 2.8 * scale);
            shape::stroke_preserve(cr, other);
            cr.new_path();
            cr.rectangle(x, y + h * 0.27, w, h * 0.2);
            shape::fill(cr, other);
        }
    }
}

/// La tarjeta dibujada a la izquierda de su hoja.
#[derive(Clone)]
struct Art {
    area: DrawingArea,
    card: Rc<RefCell<Card>>,
}

impl Art {
    fn new() -> Self {
        let card = Rc::new(RefCell::new(Card::default()));
        let area = DrawingArea::builder().content_width(192).content_height(121).valign(Align::Center).build();
        let shown = card.clone();
        area.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let card = shown.borrow();
            let dark = glass::widget_is_dark(area);
            let fg = paint::foreground(area);
            let (from, to) = if dark { (0.30, 0.24) } else { (0.90, 0.85) };
            let gradient = gtk4::cairo::LinearGradient::new(0.0, 0.0, w, h);
            gradient.add_color_stop_rgb(0.0, from, from, from + 0.012);
            gradient.add_color_stop_rgb(1.0, to, to, to + 0.018);
            shape::squircle(cr, 0.0, 0.0, w, h, 12.0);
            let _ = cr.set_source(&gradient);
            let _ = cr.fill();
            shape::hairline(cr, 0.0, 0.0, w, h, 12.0, fg.with_alpha(0.10));

            // La marca va sobre su ficha: el azul de Visa no se lee en el gris oscuro.
            let brand = card.brand();
            let (bw, bh) = (38.0, 24.0);
            if brand != Brand::Other {
                shape::squircle(cr, 12.0, 12.0, bw, bh, 6.0);
                shape::fill(cr, if brand == Brand::Amex { AMEX } else { Rgba::new(1.0, 1.0, 1.0, 1.0) });
            }
            paint_brand(cr, brand, 12.0 + bw / 2.0, 12.0 + bh / 2.0, 1.15, fg.with_alpha(0.35));

            let line = |text: &str, font: &str, y: f64, alpha: f64, right: bool| {
                let layout = pangocairo::functions::create_layout(cr);
                layout.set_font_description(Some(&gtk4::pango::FontDescription::from_string(font)));
                layout.set_text(text);
                layout.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                let width = layout.pixel_size().0;
                let room = if right { 40 } else { w as i32 - 24 - 44 };
                if width > room && !right && y > 90.0 {
                    layout.set_width(room * gtk4::pango::SCALE);
                }
                cr.move_to(if right { w - 14.0 - f64::from(width) } else { 14.0 }, y);
                cr.set_source_rgba(fg.r, fg.g, fg.b, alpha);
                pangocairo::functions::show_layout(cr, &layout);
                cr.new_path();
            };
            if !card.last4().is_empty() {
                line(&dots(card.last4()), "Inter Medium 14px", 68.0, 0.75, false);
            }
            line(&card.holder, "Inter 11px", 95.0, 0.6, false);
            line(&card.expiry, "Inter 11px", 95.0, 0.6, true);
        });
        Self { area, card }
    }

    fn show(&self, card: Card) {
        self.card.replace(card);
        self.area.queue_draw();
    }
}

/// Hoja con la tarjeta dibujada a la izquierda y `heading` sobre la columna de la derecha.
fn card_sheet(window: &ApplicationWindow, heading: &str) -> (Sheet, Art, GtkBox) {
    let sheet = Sheet::new(window, heading, 600);
    let art = Art::new();
    let columns = GtkBox::builder().spacing(22).height_request(210).build();
    columns.append(&art.area);
    let column = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).hexpand(true).valign(Align::Center).build();
    column.append(&Label::builder().label(heading).css_classes(["wallet-sheet-title"]).xalign(0.0).wrap(true).margin_start(10).build());
    columns.append(&column);
    sheet.body.append(&columns);
    (sheet, art, column)
}

/// «Wallet y la privacidad».
pub(crate) fn show_privacy(window: &ApplicationWindow) {
    let page = link_privacy::page_box();
    page.append(&link_privacy::people_icon());
    page.append(&link_privacy::title(t("settings_wallet.privacy_title")));
    page.append(&link_privacy::paragraph(t("settings_wallet.privacy_intro")));
    for key in ["privacy_cards", "privacy_browsers", "privacy_lock", "privacy_details", "privacy_code"] {
        let line = GtkBox::builder().spacing(8).margin_start(4).build();
        line.append(&Label::builder().label("•").css_classes(["link-privacy-text"]).valign(Align::Start).build());
        let text = link_privacy::paragraph(t(&format!("settings_wallet.{key}")));
        text.set_hexpand(true);
        line.append(&text);
        page.append(&line);
    }
    link_privacy::text_sheet(window, t("settings_wallet.privacy_title"), &page, None::<&Overlay>);
}

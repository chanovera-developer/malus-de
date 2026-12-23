//! Detalle de una red Wi-Fi (fase 3 de ADR 0020), como en macOS:
//!
//! ```text
//!  [⇪] [Olvidar] [🔍 Buscar en Wi-Fi        ]   ← cabecera (`Shell::detail_actions`)
//!  ┌──────────────────────────────────────────┐
//!  │                 [ wifi ]                 │
//!  │                LaCebolla                 │
//!  ├──────────────────────────────────────────┤
//!  │ Nombre                         LaCebolla │  clic: copiar
//!  │ Contraseña              •••••••••••••••• │  se ve al pasar el ratón; clic: copiar
//!  │ Tipo                       WPA3 personal │
//!  │ Código QR                     [Mostrar]  │  modal con el código
//!  └──────────────────────────────────────────┘
//! ```
//!
//! El QR lleva la contraseña dentro, así que solo se ve en su modal, al pedirlo.

use super::widgets::{monogram, wifi_security_label};
use super::worker::Command;
use super::UiRc;
use gtk4::prelude::*;
use gtk4::{glib, Align, Box as GtkBox, Button, DrawingArea, Label, Orientation, Popover, Stack, Window};
use malus_de_common::i18n::{t, tf};
use passwords_core::model::{Item, WifiSecurity};
use passwords_core::wifi::share_payload;
use std::rc::Rc;

/// Siempre los mismos puntos, sea cual sea el largo de la contraseña (no lo delatan).
const MASK: &str = "••••••••••••••••••••";
const MASKED: &str = "masked";
/// Casi la mitad del ancho del modal, como en el diseño de macOS.
const QR_SIZE: i32 = 232;

pub fn build(ui: &UiRc, item: &Item) -> GtkBox {
    let info = item.wifi.clone().unwrap_or_default();
    let payload = share_payload(&item.title, info.security, &item.password, info.hidden);
    fill_header(ui, item, payload.clone());

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_start(super::shell::CONTENT_INSET)
        .margin_end(super::shell::CONTENT_INSET)
        .margin_top(12)
        .margin_bottom(22)
        .css_classes(["pw-detail"])
        .build();
    // Tarjeta agrupada: el separador entre filas va de lado a lado del relleno.
    let card = malus_de_ui::list::Grouped::new(18.0, false, 0);
    let body = card.body();
    body.set_margin_start(16);
    body.set_margin_end(16);
    body.set_margin_bottom(2);

    // ---- Icono y nombre ----
    let hero = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).css_classes(["pw-wifi-hero"]).build();
    let icon = monogram(item, 52);
    icon.set_halign(Align::Center);
    hero.append(&icon);
    hero.append(
        &Label::builder()
            .label(&item.title)
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .css_classes(["pw-wifi-title"])
            .build(),
    );
    card.append(&hero);

    // ---- Filas ----
    let name = value(&item.title);
    add_row(&card, t("passwords.wifi_name"), &copyable(ui, &name, &item.title, false, t("passwords.wifi_copy_network")));

    let needs_password = info.security.needs_password();
    if needs_password {
        if item.password.is_empty() {
            let missing = value(t("passwords.wifi_no_password"));
            add_row(&card, t("passwords.field_password"), &missing);
        } else {
            let (secret, revealed) = secret_value(&item.password);
            let holder = copyable(ui, &secret, &item.password, true, t("passwords.copy_password"));
            add_row(&card, t("passwords.field_password"), &holder);
            // Al pasar el ratón se ve; con un clic, se copia.
            let motion = gtk4::EventControllerMotion::new();
            {
                let secret = secret.clone();
                motion.connect_enter(move |_, _, _| secret.set_visible_child(&revealed));
            }
            motion.connect_leave(move |_| secret.set_visible_child_name(MASKED));
            holder.add_controller(motion);
        }
    }

    add_row(&card, t("passwords.wifi_type"), &value(wifi_security_label(info.security)));

    match &payload {
        Some(payload) => {
            let show = Button::builder().label(t("passwords.wifi_show")).css_classes(["pw-wifi-button"]).build();
            malus_de_ui::button::style(&show, malus_de_ui::button::Look::Soft, 10, 3);
            let weak = Rc::downgrade(ui);
            let (ssid, payload) = (item.title.clone(), payload.clone());
            show.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    show_qr(&ui, &ssid, &payload);
                }
            });
            add_row(&card, t("passwords.wifi_qr"), &show);
        }
        None => {
            let why = if info.security == WifiSecurity::Enterprise {
                t("passwords.wifi_qr_enterprise")
            } else {
                t("passwords.wifi_qr_no_password")
            };
            let unavailable = value(t("passwords.wifi_qr_unavailable"));
            unavailable.set_tooltip_text(Some(why));
            add_row(&card, t("passwords.wifi_qr"), &unavailable);
        }
    }
    root.append(&card.root);
    root
}

/// Compartir y Olvidar, en cápsulas de cristal a la izquierda del buscador.
fn fill_header(ui: &UiRc, item: &Item, payload: Option<String>) {
    let actions = &ui.shell.detail_actions;

    // Compartir (el menú de macOS): vista previa, destinos y «Copiar».
    let share = gtk4::MenuButton::builder()
        .icon_name("share-symbolic")
        .tooltip_text(t("passwords.wifi_share"))
        .css_classes(["pw-tool-btn"])
        .build();
    share.set_popover(Some(&share_popover(ui, item, payload)));
    actions.append(&glass(&share));

    // Olvidar, con confirmación: NetworkManager borra la red y su contraseña.
    let forget = Button::builder()
        .label(t("passwords.wifi_forget"))
        .has_frame(false)
        .css_classes(["pw-tool-btn", "pw-tool-text"])
        .build();
    let weak = Rc::downgrade(ui);
    let (ssid, uuid) = (item.title.clone(), item.wifi.as_ref().map(|w| w.uuid.clone()).unwrap_or_default());
    forget.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        let window = ui.shell.window.clone().upcast::<Window>();
        let weak = Rc::downgrade(&ui);
        let uuid = uuid.clone();
        malus_de_dialogs::show_confirmation(
            &ui.app,
            Some(&window),
            &tf("passwords.wifi_forget_title", &[("network", &ssid)]),
            t("passwords.wifi_forget_body"),
            t("passwords.wifi_forget"),
            move || {
                if let Some(ui) = weak.upgrade() {
                    ui.send(Command::ForgetWifi(uuid));
                }
            },
            || {},
        );
    });
    actions.append(&glass(&forget));
}

/// Texto que se comparte: nombre y contraseña, como en macOS.
fn share_text(item: &Item) -> String {
    let mut text = tf("passwords.wifi_share_name", &[("network", &item.title)]);
    if !item.password.is_empty() {
        text.push('\n');
        text.push_str(&tf("passwords.wifi_share_password", &[("password", &item.password)]));
    }
    text
}

/// Menú de Compartir:
///
/// ```text
///  [wifi]  Nombre de la red: LaCebolla
///          Contraseña: arquetipo-…
///  ─────────────────────────────
///  ✉ Correo            (si hay una app de correo)
///  ▦ Código QR
///  ─────────────────────────────
///  ⧉ Copiar
/// ```
fn share_popover(ui: &UiRc, item: &Item, payload: Option<String>) -> Popover {
    // Globo de cristal con pico hacia el botón, como los menús de Branches y del dock.
    let bubble = malus_de_ui::bubble::Bubble::with_arrow();
    let pop = bubble.popover.clone();
    pop.add_css_class("pw-share-menu");
    let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(2).build();

    let preview = GtkBox::builder().spacing(10).css_classes(["pw-share-preview"]).build();
    let mut shown = item.clone();
    if let Some(info) = shown.wifi.as_mut() {
        info.connected = true;
    }
    let icon = monogram(&shown, 40);
    icon.set_valign(Align::Start);
    preview.append(&icon);
    let text = share_text(item);
    preview.append(
        &Label::builder()
            .label(&text)
            .xalign(0.0)
            .max_width_chars(24)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .lines(3)
            .wrap(true)
            .css_classes(["pw-share-preview-text"])
            .build(),
    );
    col.append(&preview);
    col.append(&gtk4::Separator::new(Orientation::Horizontal));

    let entry = |icon: Option<gtk4::gio::Icon>, label: &str, f: Box<dyn Fn(&UiRc)>| {
        let row = GtkBox::builder().spacing(8).build();
        let image = match icon {
            Some(icon) => gtk4::Image::from_gicon(&icon),
            None => gtk4::Image::new(),
        };
        image.set_pixel_size(16);
        row.append(&image);
        row.append(&Label::builder().label(label).xalign(0.0).build());
        let b = Button::builder().child(&row).has_frame(false).css_classes(["pw-menu-row"]).build();
        malus_de_ui::button::style(&b, malus_de_ui::button::Look::MenuRow, 10, 4);
        row.set_halign(Align::Start);
        let weak = Rc::downgrade(ui);
        let pop = pop.clone();
        b.connect_clicked(move |_| {
            pop.popdown();
            if let Some(ui) = weak.upgrade() {
                f(&ui);
            }
        });
        col.append(&b);
    };
    let themed = |name: &str| Some(gtk4::gio::ThemedIcon::new(name).upcast::<gtk4::gio::Icon>());

    // Correo, con la app que el sistema tenga para `mailto:`.
    if let Some(mail) = gtk4::gio::AppInfo::default_for_uri_scheme("mailto") {
        let subject = item.title.clone();
        let body = text.clone();
        entry(
            mail.icon().or_else(|| themed("mail-send-symbolic")),
            t("passwords.wifi_share_mail"),
            Box::new(move |_| {
                let uri = format!(
                    "mailto:?subject={}&body={}",
                    glib::Uri::escape_string(&subject, None, false),
                    glib::Uri::escape_string(&body, None, false)
                );
                if let Err(e) = gtk4::gio::AppInfo::launch_default_for_uri(&uri, gtk4::gio::AppLaunchContext::NONE) {
                    tracing::warn!("No se pudo abrir el correo: {e}");
                }
            }),
        );
    }
    if let Some(payload) = payload {
        let ssid = item.title.clone();
        entry(themed("qrscanner-symbolic"), t("passwords.wifi_qr"), Box::new(move |ui| show_qr(ui, &ssid, &payload)));
    }
    col.append(&gtk4::Separator::new(Orientation::Horizontal));
    entry(themed("edit-copy-symbolic"), t("passwords.wifi_share_copy"), Box::new(move |ui| ui.copy(&text, true)));
    bubble.body.append(&col);
    pop
}

/// Cápsula de cristal de 37 px, como la del botón de la barra lateral.
fn glass(child: &impl IsA<gtk4::Widget>) -> GtkBox {
    let pill = malus_de_ui::glass::GlassPill::new_box();
    pill.add_css_class("pw-tool-pill");
    pill.set_valign(Align::Center);
    pill.append(child);
    pill
}

/// La contraseña tapada y destapada: los puntos, sin relación con el largo, y el texto, en una
/// línea si cabe; si no, en dos (cortando donde haga falta: no tiene palabras), y solo entonces
/// se recorta. Devuelve también la etiqueta destapada.
///
/// Las dos ocupan siempre el mismo hueco, el de la mayor. Si al destaparla cambiara de tamaño,
/// el ratón se quedaría fuera, se volvería a tapar, y así en bucle.
fn secret_value(password: &str) -> (Stack, Label) {
    let mask = Label::builder().label(MASK).xalign(1.0).css_classes(["pw-wifi-value", "pw-wifi-secret"]).build();
    // Al partir la línea, Pango añadiría un guion que no es de la contraseña.
    let no_hyphens = gtk4::pango::AttrList::new();
    no_hyphens.insert(gtk4::pango::AttrInt::new_insert_hyphens(false));
    let revealed = Label::builder()
        .label(password)
        .xalign(1.0)
        .justify(gtk4::Justification::Right)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::Char)
        // Pide el ancho de una sola línea; sin esto GTK la parte aunque sobre sitio.
        .natural_wrap_mode(gtk4::NaturalWrapMode::None)
        .lines(2)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .attributes(&no_hyphens)
        .css_classes(["pw-wifi-value"])
        .build();
    let secret = Stack::builder().hhomogeneous(true).vhomogeneous(true).build();
    secret.add_named(&mask, Some(MASKED));
    secret.add_child(&revealed);
    (secret, revealed)
}

fn value(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(1.0)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .css_classes(["pw-wifi-value"])
        .build()
}

fn add_row(card: &malus_de_ui::list::Grouped, label: &str, value: &impl IsA<gtk4::Widget>) {
    let row = GtkBox::builder().spacing(16).css_classes(["pw-wifi-row"]).build();
    row.append(&Label::builder().label(label).xalign(0.0).hexpand(true).css_classes(["pw-wifi-label"]).build());
    value.set_valign(Align::Center);
    value.set_halign(Align::End);
    row.append(value);
    card.append(&row);
}

/// El valor con «clic para copiar» (con marca de secreto si lo es). Al copiar, una cápsula
/// «Copiado» ocupa su sitio un momento; sin el aviso al pie, que sobraría.
fn copyable(ui: &UiRc, widget: &impl IsA<gtk4::Widget>, text: &str, secret: bool, tooltip: &str) -> GtkBox {
    let weak = Rc::downgrade(ui);
    let text = text.to_string();
    let holder = malus_de_ui::list::copy_on_click(widget, t("passwords.wifi_copied"), move || {
        if let Some(ui) = weak.upgrade() {
            ui.copy_quiet(&text, secret);
        }
    });
    holder.set_tooltip_text(Some(tooltip));
    holder
}

/// Modal «Escanea el código QR para conectarte a “…”», con «Listo».
fn show_qr(ui: &UiRc, ssid: &str, payload: &str) {
    let dialog = Window::builder()
        .transient_for(&ui.shell.window)
        .modal(true)
        .decorated(false)
        .resizable(false)
        .default_width(480)
        .css_classes(["pw-qr-dialog"])
        .build();
    dialog.set_application(Some(&ui.app));
    let root = GtkBox::builder().orientation(Orientation::Vertical).build();
    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(52).css_classes(["pw-qr-body"]).build();
    body.append(
        &Label::builder()
            .label(tf("passwords.wifi_qr_title", &[("network", ssid)]))
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .css_classes(["pw-qr-title"])
            .build(),
    );
    let qr = qr_area(payload);
    qr.set_halign(Align::Center);
    body.append(&qr);
    root.append(&body);
    root.append(&gtk4::Separator::builder().css_classes(["pw-qr-sep"]).build());
    let footer = GtkBox::builder().halign(Align::End).css_classes(["pw-qr-footer"]).build();
    let done = Button::builder().label(t("passwords.wifi_done")).css_classes(["pw-wifi-button"]).build();
    malus_de_ui::button::style(&done, malus_de_ui::button::Look::Soft, 14, 3);
    {
        let d = dialog.downgrade();
        done.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
    }
    footer.append(&done);
    root.append(&footer);
    // Las esquinas las pone el compositor, con el mismo radio squircle que la ventana padre.
    dialog.set_child(Some(&root));

    // Esc cierra; Intro pulsa «Listo».
    malus_de_ui::modal::keys(&dialog, Some(&done));
    ui.present_modal(&dialog);
    done.grab_focus();
}

/// El QR dibujado con Cairo en negro sobre blanco, con módulos de tamaño entero para que no se
/// emborronen. El modal es claro también en modo oscuro: las cámaras leen peor los códigos
/// invertidos o sin margen claro.
fn qr_area(payload: &str) -> DrawingArea {
    let area = DrawingArea::builder().content_width(QR_SIZE).content_height(QR_SIZE).build();
    let Ok(code) = qrcode::QrCode::new(payload.as_bytes()) else { return area };
    let modules = code.width();
    let dark: Vec<bool> = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    area.set_draw_func(move |_, cr, w, h| {
        let side = w.min(h) as f64;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(0.0, 0.0, side, side);
        let _ = cr.fill();
        // El modal es siempre blanco: el código ocupa toda el área, sin margen propio.
        let unit = (side / modules as f64).floor().max(1.0);
        let offset = ((side - unit * modules as f64) / 2.0).floor();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        for y in 0..modules {
            for x in 0..modules {
                if dark[y * modules + x] {
                    cr.rectangle(offset + x as f64 * unit, offset + y as f64 * unit, unit, unit);
                }
            }
        }
        let _ = cr.fill();
    });
    area
}

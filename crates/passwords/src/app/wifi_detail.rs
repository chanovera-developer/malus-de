//! Detalle de una red Wi-Fi (fase 3 de ADR 0020), de solo lectura:
//!
//! ```text
//!  [wifi]  Casa                         [Editar en Ajustes]
//!          WPA3 Personal
//!  ┌──────────────────────────────────────────────┐
//!  │ Red          Casa                          ⧉ │
//!  │ Contraseña   ••••••••••••               👁 ⧉ │
//!  └──────────────────────────────────────────────┘
//!  [Mostrar código QR de red]
//!  ┌───────────┐  Escanea el código con la cámara de un
//!  │ ▓▓ ▓ ▓▓▓  │  teléfono para unirte a «Casa».
//!  └───────────┘
//! ```
//!
//! El QR lleva la contraseña dentro, así que no se muestra hasta que se pide.

use super::detail::{append_row, icon_button, new_card, value_label};
use super::widgets::{monogram, wifi_security_label};
use super::UiRc;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation};
use malus_de_common::i18n::{t, tf};
use passwords_core::model::{Item, WifiSecurity};
use passwords_core::wifi::share_payload;
use std::rc::Rc;

const MASK: &str = "••••••••••••";
const QR_SIZE: i32 = 168;

pub fn build(ui: &UiRc, item: &Item) -> GtkBox {
    let info = item.wifi.clone().unwrap_or_default();
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(16)
        .margin_start(28)
        .margin_end(28)
        .margin_top(22)
        .margin_bottom(28)
        .css_classes(["pw-detail"])
        .build();

    // ---- Cabecera ----
    let header = GtkBox::builder().spacing(14).build();
    header.append(&monogram(item, 56));
    let titles = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).hexpand(true).build();
    titles.append(&Label::builder().label(&item.title).xalign(0.0).wrap(true).css_classes(["pw-detail-title"]).build());
    let mut subtitle = wifi_security_label(info.security).to_string();
    if info.hidden {
        subtitle.push_str(" · ");
        subtitle.push_str(t("passwords.wifi_hidden"));
    }
    titles.append(&Label::builder().label(subtitle).xalign(0.0).css_classes(["pw-detail-subtitle"]).build());
    header.append(&titles);
    let settings = Button::builder()
        .label(t("passwords.wifi_edit_in_settings"))
        .valign(Align::Center)
        .css_classes(["pw-pill-button"])
        .build();
    settings.connect_clicked(|_| {
        if let Err(e) = std::process::Command::new("malus-de-settings").args(["--panel", "wifi"]).spawn() {
            tracing::warn!("No se pudo abrir Ajustes > Wi-Fi: {e}");
        }
    });
    header.append(&settings);
    root.append(&header);

    // ---- Campos ----
    let card = new_card();
    let ssid = value_label(&item.title);
    ssid.set_selectable(true);
    append_row(&card, t("passwords.wifi_network"), &ssid, Some(copy(ui, &item.title, false).upcast()));
    let needs_password = matches!(info.security, WifiSecurity::Wep | WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal);
    if needs_password {
        if item.password.is_empty() {
            let missing = value_label(t("passwords.wifi_no_password"));
            missing.add_css_class("dim-label");
            append_row(&card, t("passwords.field_password"), &missing, None);
        } else {
            let value = value_label(MASK);
            value.add_css_class("pw-secret");
            let eye = icon_button("view-reveal-symbolic", t("passwords.show_password"));
            {
                let value = value.clone();
                let password = item.password.clone();
                eye.connect_clicked(move |b| {
                    let showing = value.label() != MASK;
                    value.set_label(if showing { MASK } else { &password });
                    value.set_selectable(!showing);
                    b.set_tooltip_text(Some(if showing { t("passwords.show_password") } else { t("passwords.hide_password") }));
                    if let Some(img) = b.child().and_downcast::<Image>() {
                        img.set_icon_name(Some(if showing { "view-reveal-symbolic" } else { "view-conceal-symbolic" }));
                    }
                });
            }
            let extras = GtkBox::builder().spacing(4).build();
            extras.append(&eye);
            extras.append(&copy(ui, &item.password, true));
            append_row(&card, t("passwords.field_password"), &value, Some(extras.upcast()));
        }
    }
    root.append(&card);

    // ---- QR para compartir ----
    match share_payload(&item.title, info.security, &item.password, info.hidden) {
        Some(payload) => root.append(&share_section(&item.title, &payload)),
        None => {
            let why = if info.security == WifiSecurity::Enterprise {
                t("passwords.wifi_qr_enterprise")
            } else {
                t("passwords.wifi_qr_no_password")
            };
            root.append(&Label::builder().label(why).xalign(0.0).wrap(true).css_classes(["pw-detail-subtitle"]).build());
        }
    }

    root.append(
        &Label::builder()
            .label(t("passwords.wifi_read_only"))
            .xalign(0.0)
            .wrap(true)
            .css_classes(["pw-detail-subtitle"])
            .build(),
    );
    root
}

fn copy(ui: &UiRc, text: &str, secret: bool) -> Button {
    let tooltip = if secret { t("passwords.copy_password") } else { t("passwords.wifi_copy_network") };
    let b = icon_button("edit-copy-symbolic", tooltip);
    let weak = Rc::downgrade(ui);
    let text = text.to_string();
    b.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.copy(&text, secret);
        }
    });
    b
}

/// Botón «Mostrar código QR de red» y, al pulsarlo, el código con su explicación.
fn share_section(ssid: &str, payload: &str) -> GtkBox {
    let section = GtkBox::builder().orientation(Orientation::Vertical).spacing(12).build();
    let toggle = Button::builder()
        .label(t("passwords.wifi_show_qr"))
        .halign(Align::Start)
        .css_classes(["pw-pill-button"])
        .build();
    let body = GtkBox::builder().spacing(16).visible(false).css_classes(["pw-wifi-qr"]).build();
    body.append(&qr_area(payload));
    body.append(
        &Label::builder()
            .label(tf("passwords.wifi_qr_help", &[("network", ssid)]))
            .xalign(0.0)
            .wrap(true)
            .valign(Align::Center)
            .hexpand(true)
            .css_classes(["pw-detail-subtitle"])
            .build(),
    );
    {
        let body = body.clone();
        toggle.connect_clicked(move |b| {
            let show = !body.is_visible();
            body.set_visible(show);
            b.set_label(if show { t("passwords.wifi_hide_qr") } else { t("passwords.wifi_show_qr") });
        });
    }
    section.append(&toggle);
    section.append(&body);
    section
}

/// El QR dibujado con Cairo: módulos negros sobre una tarjeta blanca (también en modo oscuro,
/// que las cámaras leen peor invertido).
fn qr_area(payload: &str) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(QR_SIZE)
        .content_height(QR_SIZE)
        .halign(Align::Start)
        .valign(Align::Center)
        .build();
    let Ok(code) = qrcode::QrCode::new(payload.as_bytes()) else { return area };
    let modules = code.width();
    let dark: Vec<bool> = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    area.set_draw_func(move |_, cr, w, h| {
        let side = w.min(h) as f64;
        let r = side * 0.08;
        cr.new_sub_path();
        cr.arc(side - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(side - r, side - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(r, side - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        cr.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        cr.close_path();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        let _ = cr.fill();
        // Margen de 3 módulos y módulos de tamaño entero en píxeles, para que no se emborronen.
        let unit = (side / (modules + 6) as f64).floor().max(1.0);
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

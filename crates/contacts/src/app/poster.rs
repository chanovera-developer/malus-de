//! Vista Póster de la tarjeta del contacto (modo lectura estilo macOS Tahoe):
//! - Degradado vertical a sangre.
//! - Avatar circular y botón «Editar» con cristal Liquid Glass del Centro de Control
//!   (y radio squircle de «Editar» concéntrico al radio de la ventana).
//! - Todos los bloques informativos y botones de acción con border-radius squircle (`n = 4.2`).

use super::avatar::{build_avatar, AvatarStyle};
use super::glass_fx::{
    wrap_cc_glass_button, wrap_cc_glass_circle_button, wrap_squircle_card,
};
use contacts_core::model::{Contact, ContactsSettings, POSTER_PALETTES};
use gtk4::cairo::LinearGradient;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation, Overlay, PolicyType,
    ScrolledWindow, Separator, WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::tokens::Rgba;
use std::rc::Rc;

/// Separación idéntica del botón «Editar» respecto a los bordes superior y derecho de la ventana.
const EDIT_BTN_EDGE_INSET: i32 = 12;

/// Acciones disparadas desde la Vista Póster.
#[derive(Clone)]
pub struct PosterCallbacks {
    pub on_edit: Rc<dyn Fn()>,
    pub on_copy: Rc<dyn Fn(String, String)>,
    pub on_open_uri: Rc<dyn Fn(String, String)>,
    pub on_share: Rc<dyn Fn()>,
    pub on_toggle_allowed: Rc<dyn Fn()>,
    pub on_toggle_blocked: Rc<dyn Fn()>,
    pub on_notes_changed: Rc<dyn Fn(String)>,
}

/// Construye la vista póster completa con degradado a sangre, avatar Liquid Glass,
/// botón «Editar» concéntrico Liquid Glass y tarjetas squircle translúcidas.
pub fn build_poster_view(
    contact: &Contact,
    settings: &ContactsSettings,
    cb: PosterCallbacks,
    show_edit_btn: bool,
) -> Overlay {
    let palette_idx = contact.poster_palette.min(POSTER_PALETTES.len() - 1);
    let (_, top, mid, bot) = POSTER_PALETTES[palette_idx];

    let backdrop = DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .build();
    backdrop.set_draw_func(move |_, cr, w, h| {
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf <= 0.0 || hf <= 0.0 {
            return;
        }
        let g = LinearGradient::new(0.0, 0.0, 0.0, hf);
        g.add_color_stop_rgb(0.0, top[0], top[1], top[2]);
        g.add_color_stop_rgb(0.54, mid[0], mid[1], mid[2]);
        g.add_color_stop_rgb(1.0, bot[0], bot[1], bot[2]);
        let _ = cr.set_source(&g);
        cr.rectangle(0.0, 0.0, wf, hf);
        let _ = cr.fill();
    });

    let root = Overlay::builder()
        .child(&backdrop)
        .hexpand(true)
        .vexpand(true)
        .build();

    // Contenido desplazable a altura completa para que pase por debajo del botón flotante «Editar»
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_start(44)
        .margin_end(44)
        .margin_top(48)
        .margin_bottom(24)
        .build();

    // Avatar grande con efecto Liquid Glass circular del Centro de Control
    let avatar = build_avatar(contact, 138, AvatarStyle::Poster);
    avatar.set_margin_bottom(6);
    content.append(&avatar);

    // Nombre completo y subtítulo
    let name_lbl = Label::builder()
        .label(contact.display_name(settings, t("contacts.unnamed")))
        .wrap(true)
        .justify(gtk4::Justification::Center)
        .halign(Align::Center)
        .css_classes(["ct-poster-name"])
        .build();
    content.append(&name_lbl);

    let sub_text = contact.subtitle();
    if !sub_text.is_empty() {
        let sub_lbl = Label::builder()
            .label(&sub_text)
            .wrap(true)
            .justify(gtk4::Justification::Center)
            .halign(Align::Center)
            .css_classes(["ct-poster-subtitle"])
            .build();
        content.append(&sub_lbl);
    }

    if contact.is_me {
        let me_lbl = Label::builder()
            .label(t("contacts.my_card_badge"))
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(10)
            .margin_end(10)
            .css_classes(["ct-poster-me-pill"])
            .build();
        let me_wrap = wrap_squircle_card(
            &me_lbl,
            Rgba::new(1.0, 1.0, 1.0, 0.20),
            None,
            Rgba::new(1.0, 1.0, 1.0, 0.26),
            12.0,
            Option::<&Button>::None,
        );
        me_wrap.set_hexpand(false);
        me_wrap.set_halign(Align::Center);
        content.append(&me_wrap);
    }

    // 4 botones circulares de acción rápida con cristal del Centro de Control
    let first_phone = contact
        .phones
        .iter()
        .find(|p| !p.value.trim().is_empty())
        .map(|p| p.value.trim().to_string());
    let first_email = contact
        .emails
        .iter()
        .find(|e| !e.value.trim().is_empty())
        .map(|e| e.value.trim().to_string());

    let actions_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .halign(Align::Center)
        .margin_top(6)
        .margin_bottom(10)
        .build();

    let make_circle = |icon: &str, tip: &str, enabled: bool| -> (Overlay, Button) {
        let b = Button::builder()
            .child(&Image::builder().icon_name(icon).pixel_size(15).build())
            .tooltip_text(tip)
            .sensitive(enabled)
            .has_frame(false)
            .css_classes(["ct-quick-circle"])
            .build();
        b.set_focus_on_click(false);
        let ov = wrap_cc_glass_circle_button(&b, palette_idx, 0.43, 0.08);
        (ov, b)
    };

    // Mensaje
    let msg_target = first_phone.clone().or_else(|| first_email.clone());
    let (msg_ov, msg_btn) = make_circle(
        "mail-reply-sender-symbolic",
        t("contacts.action_message"),
        msg_target.is_some(),
    );
    if let Some(target) = msg_target {
        let open_uri = cb.on_open_uri.clone();
        msg_btn.connect_clicked(move |_| {
            let uri = if target.contains('@') {
                format!("mailto:{target}")
            } else {
                format!("sms:{target}")
            };
            open_uri(uri, target.clone());
        });
    }
    actions_row.append(&msg_ov);

    // Llamar
    let (call_ov, call_btn) = make_circle(
        "call-start-symbolic",
        t("contacts.action_call"),
        first_phone.is_some(),
    );
    if let Some(ref phone) = first_phone {
        let open_uri = cb.on_open_uri.clone();
        let ph = phone.clone();
        call_btn.connect_clicked(move |_| open_uri(format!("tel:{ph}"), ph.clone()));
    }
    actions_row.append(&call_ov);

    // Video
    let video_target = first_email.clone().or_else(|| first_phone.clone());
    let (video_ov, video_btn) = make_circle(
        "camera-video-symbolic",
        t("contacts.action_video"),
        video_target.is_some(),
    );
    if let Some(target) = video_target {
        let copy = cb.on_copy.clone();
        video_btn.connect_clicked(move |_| copy(target.clone(), t("contacts.copied_toast").to_string()));
    }
    actions_row.append(&video_ov);

    // Correo
    let (mail_ov, mail_btn) = make_circle(
        "mail-unread-symbolic",
        t("contacts.action_mail"),
        first_email.is_some(),
    );
    if let Some(ref mail) = first_email {
        let open_uri = cb.on_open_uri.clone();
        let m = mail.clone();
        mail_btn.connect_clicked(move |_| open_uri(format!("mailto:{m}"), m.clone()));
    }
    actions_row.append(&mail_ov);

    content.append(&actions_row);

    let card_fill = Rgba::new(1.0, 1.0, 1.0, 0.145);
    let card_hover = Rgba::new(1.0, 1.0, 1.0, 0.24);
    let card_border = Rgba::new(1.0, 1.0, 1.0, 0.13);

    // ---- Tarjeta squircle de Teléfonos ----
    let phones: Vec<_> = contact
        .phones
        .iter()
        .filter(|p| !p.value.trim().is_empty())
        .collect();
    if !phones.is_empty() {
        let card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["ct-poster-card"])
            .build();
        for (idx, p) in phones.iter().enumerate() {
            if idx > 0 {
                card.append(&Separator::builder().css_classes(["ct-poster-sep"]).build());
            }
            let row = GtkBox::new(Orientation::Horizontal, 8);
            let left = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .build();
            left.append(
                &Label::builder()
                    .label(&p.label)
                    .xalign(0.0)
                    .css_classes(["ct-poster-field-label"])
                    .build(),
            );
            let val_btn = Button::builder()
                .child(
                    &Label::builder()
                        .label(&p.value)
                        .xalign(0.0)
                        .css_classes(["ct-poster-field-value"])
                        .build(),
                )
                .halign(Align::Start)
                .css_classes(["ct-poster-field-btn"])
                .build();
            val_btn.set_focus_on_click(false);
            let copy = cb.on_copy.clone();
            let val_s = p.value.clone();
            val_btn.connect_clicked(move |_| copy(val_s.clone(), t("contacts.copied_toast").to_string()));
            left.append(&val_btn);
            row.append(&left);

            let call_inline = Button::builder()
                .child(&Image::builder().icon_name("call-start-symbolic").pixel_size(13).build())
                .valign(Align::Center)
                .tooltip_text(t("contacts.action_call"))
                .css_classes(["ct-poster-inline-icon"])
                .build();
            call_inline.set_focus_on_click(false);
            let open_uri = cb.on_open_uri.clone();
            let val_call = p.value.clone();
            call_inline.connect_clicked(move |_| open_uri(format!("tel:{val_call}"), val_call.clone()));
            row.append(&call_inline);
            card.append(&row);
        }
        content.append(&wrap_squircle_card(
            &card,
            card_fill,
            None,
            card_border,
            16.0,
            Option::<&Button>::None,
        ));
    }

    // ---- Tarjeta squircle de Correos ----
    let emails: Vec<_> = contact
        .emails
        .iter()
        .filter(|e| !e.value.trim().is_empty())
        .collect();
    if !emails.is_empty() {
        let card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["ct-poster-card"])
            .build();
        for (idx, e) in emails.iter().enumerate() {
            if idx > 0 {
                card.append(&Separator::builder().css_classes(["ct-poster-sep"]).build());
            }
            let row = GtkBox::new(Orientation::Horizontal, 8);
            let left = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .build();
            left.append(
                &Label::builder()
                    .label(&e.label)
                    .xalign(0.0)
                    .css_classes(["ct-poster-field-label"])
                    .build(),
            );
            let val_btn = Button::builder()
                .child(
                    &Label::builder()
                        .label(&e.value)
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .css_classes(["ct-poster-field-value"])
                        .build(),
                )
                .halign(Align::Start)
                .css_classes(["ct-poster-field-btn"])
                .build();
            val_btn.set_focus_on_click(false);
            let copy = cb.on_copy.clone();
            let val_s = e.value.clone();
            val_btn.connect_clicked(move |_| copy(val_s.clone(), t("contacts.copied_toast").to_string()));
            left.append(&val_btn);
            row.append(&left);

            let mail_inline = Button::builder()
                .child(&Image::builder().icon_name("mail-unread-symbolic").pixel_size(13).build())
                .valign(Align::Center)
                .tooltip_text(t("contacts.action_mail"))
                .css_classes(["ct-poster-inline-icon"])
                .build();
            mail_inline.set_focus_on_click(false);
            let open_uri = cb.on_open_uri.clone();
            let val_m = e.value.clone();
            mail_inline.connect_clicked(move |_| open_uri(format!("mailto:{val_m}"), val_m.clone()));
            row.append(&mail_inline);
            card.append(&row);
        }
        content.append(&wrap_squircle_card(
            &card,
            card_fill,
            None,
            card_border,
            16.0,
            Option::<&Button>::None,
        ));
    }

    // ---- Tarjeta squircle de URLs, Cumpleaños, Pronombres, IM, Perfiles, Relaciones y Direcciones ----
    let mut extra_rows: Vec<(String, String, Option<String>)> = Vec::new();
    if !contact.pronouns.trim().is_empty() {
        extra_rows.push((t("contacts.lbl_pronouns").to_string(), contact.pronouns.clone(), None));
    }
    for u in contact.urls.iter().filter(|u| !u.value.trim().is_empty()) {
        let uri = if u.value.starts_with("http://") || u.value.starts_with("https://") {
            u.value.clone()
        } else {
            format!("https://{}", u.value.trim())
        };
        extra_rows.push((u.label.clone(), u.value.clone(), Some(uri)));
    }
    if !contact.birthday.trim().is_empty() {
        extra_rows.push((t("contacts.lbl_birthday").to_string(), contact.birthday.clone(), None));
    }
    if !contact.lunar_birthday.trim().is_empty() {
        extra_rows.push((
            t("contacts.field_lunar_birthday").to_string(),
            contact.lunar_birthday.clone(),
            None,
        ));
    }
    for d in contact.dates.iter().filter(|d| !d.value.trim().is_empty()) {
        extra_rows.push((d.label.clone(), d.value.clone(), None));
    }
    for m in contact.ims.iter().filter(|m| !m.username.trim().is_empty()) {
        extra_rows.push((format!("{} · {}", m.service, m.label), m.username.clone(), None));
    }
    for s in contact.socials.iter().filter(|s| !s.username.trim().is_empty()) {
        extra_rows.push((s.service.clone(), s.username.clone(), None));
    }
    for r in contact.relations.iter().filter(|r| !r.value.trim().is_empty()) {
        extra_rows.push((r.label.clone(), r.value.clone(), None));
    }
    for a in contact.addresses.iter().filter(|a| !a.is_empty()) {
        extra_rows.push((a.label.clone(), a.formatted(), None));
    }

    if !extra_rows.is_empty() {
        let card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["ct-poster-card"])
            .build();
        for (idx, (lbl, val, uri_opt)) in extra_rows.into_iter().enumerate() {
            if idx > 0 {
                card.append(&Separator::builder().css_classes(["ct-poster-sep"]).build());
            }
            let item = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .build();
            item.append(
                &Label::builder()
                    .label(&lbl)
                    .xalign(0.0)
                    .css_classes(["ct-poster-field-label"])
                    .build(),
            );
            let btn = Button::builder()
                .child(
                    &Label::builder()
                        .label(&val)
                        .xalign(0.0)
                        .wrap(true)
                        .css_classes(["ct-poster-field-value"])
                        .build(),
                )
                .halign(Align::Start)
                .css_classes(["ct-poster-field-btn"])
                .build();
            btn.set_focus_on_click(false);
            if let Some(uri) = uri_opt {
                let open_uri = cb.on_open_uri.clone();
                btn.connect_clicked(move |_| open_uri(uri.clone(), val.clone()));
            } else {
                let copy = cb.on_copy.clone();
                btn.connect_clicked(move |_| copy(val.clone(), t("contacts.copied_toast").to_string()));
            }
            item.append(&btn);
            card.append(&item);
        }
        content.append(&wrap_squircle_card(
            &card,
            card_fill,
            None,
            card_border,
            16.0,
            Option::<&Button>::None,
        ));
    }

    // ---- Tarjeta squircle de Notas ----
    let notes_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .css_classes(["ct-poster-card"])
        .build();
    notes_card.append(
        &Label::builder()
            .label(t("contacts.notes_title"))
            .xalign(0.0)
            .css_classes(["ct-poster-field-label"])
            .build(),
    );
    let tv = gtk4::TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .hexpand(true)
        .height_request(62)
        .build();
    tv.add_css_class("ct-poster-notes-tv");
    tv.buffer().set_text(&contact.notes);
    let on_notes = cb.on_notes_changed.clone();
    let tv_buf = tv.buffer();
    let focus = gtk4::EventControllerFocus::new();
    focus.connect_leave(move |_| {
        let txt = tv_buf
            .text(&tv_buf.start_iter(), &tv_buf.end_iter(), false)
            .to_string();
        on_notes(txt);
    });
    tv.add_controller(focus);
    notes_card.append(&tv);
    content.append(&wrap_squircle_card(
        &notes_card,
        card_fill,
        None,
        card_border,
        16.0,
        Option::<&Button>::None,
    ));

    // ---- Acciones inferiores en tarjetas squircle translúcidas ----
    let make_action = |label: &str, destructive: bool, on_click: Rc<dyn Fn()>| -> Overlay {
        let btn = Button::builder()
            .child(&Label::builder().label(label).xalign(0.0).build())
            .has_frame(false)
            .css_classes(if destructive {
                vec!["ct-poster-action", "destructive"]
            } else {
                vec!["ct-poster-action"]
            })
            .build();
        btn.set_focus_on_click(false);
        btn.connect_clicked(move |_| on_click());
        wrap_squircle_card(&btn, card_fill, Some(card_hover), card_border, 16.0, Some(&btn))
    };

    content.append(&make_action(
        t("contacts.share_contact"),
        false,
        cb.on_share.clone(),
    ));
    content.append(&make_action(
        if contact.allowed_contact {
            t("contacts.remove_allowed_contact")
        } else {
            t("contacts.add_allowed_contact")
        },
        false,
        cb.on_toggle_allowed.clone(),
    ));
    content.append(&make_action(
        if contact.blocked {
            t("contacts.unblock_contact")
        } else {
            t("contacts.block_contact")
        },
        true,
        cb.on_toggle_blocked.clone(),
    ));

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&content)
        .css_classes(["ct-poster-scroll"])
        .build();
    root.add_overlay(&scroll);

    // Barra superior 100 % transparente flotando sobre el póster (arrastrable + botón «Editar» Liquid Glass)
    let top_bar = GtkBox::builder()
        .margin_top(EDIT_BTN_EDGE_INSET)
        .margin_end(EDIT_BTN_EDGE_INSET)
        .margin_start(EDIT_BTN_EDGE_INSET)
        .css_classes(["ct-poster-topbar"])
        .build();
    top_bar.append(&GtkBox::builder().hexpand(true).build());
    if show_edit_btn {
        let edit_btn = Button::builder()
            .label(t("contacts.edit"))
            .has_frame(false)
            .css_classes(["ct-poster-edit-btn"])
            .build();
        edit_btn.set_focus_on_click(false);
        let on_edit = cb.on_edit.clone();
        edit_btn.connect_clicked(move |_| on_edit());
        let glass_edit = wrap_cc_glass_button(
            &edit_btn,
            palette_idx,
            0.02,
            0.06,
            f64::from(EDIT_BTN_EDGE_INSET),
        );
        top_bar.append(&glass_edit);
    }
    let top_handle = WindowHandle::builder()
        .child(&top_bar)
        .valign(Align::Start)
        .hexpand(true)
        .css_classes(["ct-poster-topbar"])
        .build();
    root.add_overlay(&top_handle);
    root.set_measure_overlay(&top_handle, false);

    root
}

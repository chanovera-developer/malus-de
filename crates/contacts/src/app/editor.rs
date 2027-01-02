//! Modo Edición de la tarjeta del contacto (fiel al diseño, alineación en rejilla y menús de macOS Tahoe).

use super::avatar::{build_avatar, AvatarStyle};
use super::glass_fx::wrap_cc_glass_accent_button;
use contacts_core::model::{
    Contact, ContactsSettings, FieldKind, LabeledValue, PostalAddress, ServiceHandle,
    POSTER_PALETTES,
};
use gtk4::cairo::{LineCap, LineJoin};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, Entry, Grid, Label, Orientation, Overlay,
    PolicyType, ScrolledWindow, TextView, WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::bubble::Bubble;
use malus_de_ui::checkbox;
use malus_de_ui::select;
use std::cell::RefCell;
use std::rc::Rc;

const COL_GAP: i32 = 10;
const OK_BTN_INSET: i32 = 12;

/// Menú exacto de etiquetas de teléfono.
pub const PHONE_LABELS: &[&str] = &[
    "celular",
    "iPhone",
    "Apple Watch",
    "casa",
    "trabajo",
    "principal",
    "fax casa",
    "fax trabajo",
    "otro fax",
    "localizador",
    "otro",
];

/// Menú exacto de etiquetas de correo electrónico.
pub const EMAIL_LABELS: &[&str] = &["casa", "trabajo", "otro"];

/// Menú exacto de etiquetas de página web.
pub const URL_LABELS: &[&str] = &["página web", "casa", "trabajo", "otro"];

/// Menú exacto de etiquetas de mensajería instantánea y dirección.
pub const ADDR_LABELS: &[&str] = &["casa", "trabajo", "otro"];

pub const DATE_LABELS: &[&str] = &["aniversario", "otro"];

pub const RELATION_LABELS: &[&str] = &[
    "madre",
    "padre",
    "hermano",
    "hermana",
    "pareja",
    "cónyuge",
    "amigo",
    "asistente",
    "jefe",
    "otro",
];

/// Menú exacto de servicios de mensajería instantánea.
pub const IM_SERVICES: &[&str] = &[
    "Facebook",
    "Gadu-Gadu",
    "Google Talk",
    "ICQ",
    "Jabber",
    "MSN",
    "QQ",
    "Skype",
    "Yahoo",
];

pub const SOCIAL_SERVICES: &[&str] = &[
    "Twitter",
    "LinkedIn",
    "GitHub",
    "Instagram",
    "Mastodon",
    "Facebook",
    "Web",
];

/// Menú exacto de tonos de llamada.
pub const RINGTONES: &[&str] = &[
    "Reflejo",
    "Alba",
    "Arbolada",
    "Arpegio",
    "Cazatesoros",
    "Chalet",
    "Cuádruple",
    "Cuento",
    "Desenredo",
    "Despegue",
    "Espolvoreo",
    "Gorjeo",
    "Inclinación",
    "Malteada",
    "Mercurio",
    "Pasos",
    "Picoteo",
    "Radial",
    "Refugio",
    "Semillero",
    "Tetera",
    "Titulares",
];

/// Menú exacto de tonos de texto.
pub const TEXT_TONES: &[&str] = &[
    "Nota",
    "Acontecimiento",
    "Acorde",
    "Bienvenido",
    "Deslizamiento",
    "Gota de agua",
    "Pasaje",
    "Payasada",
    "Portal",
    "Rebote",
    "Sonaja",
    "Traspaso",
    "Vítores",
    "Clásico",
    "Ninguno",
];

pub const PRONOUN_PRESETS: &[&str] = &[
    "Seleccionar pronombres",
    "él / lo",
    "ella / la",
    "elle / le",
    "él / elle",
    "ella / elle",
];

#[derive(Clone)]
pub struct EditorCallbacks {
    pub on_commit: Rc<dyn Fn(Contact)>,
    pub on_pick_photo: Rc<dyn Fn(Contact)>,
    pub on_draft_changed: Rc<dyn Fn(Contact)>,
}

/// Asegura que la copia de trabajo contenga las filas de la plantilla + un campo pedido.
pub fn prepare_draft(
    contact: &Contact,
    settings: &ContactsSettings,
    extra_field: Option<FieldKind>,
) -> Contact {
    let mut d = contact.clone();
    let want = |k: FieldKind| settings.template_fields.contains(&k) || extra_field == Some(k);

    if d.phones.is_empty() && want(FieldKind::Phone) {
        let rows: Vec<String> = settings
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::Phone)
            .map(|(i, _)| settings.template_label_at(i))
            .collect();
        if rows.is_empty() {
            d.phones.push(LabeledValue::new("celular", ""));
        } else {
            for lbl in rows {
                d.phones.push(LabeledValue::new(lbl, ""));
            }
        }
    }
    if d.emails.is_empty() && want(FieldKind::Email) {
        let rows: Vec<String> = settings
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::Email)
            .map(|(i, _)| settings.template_label_at(i))
            .collect();
        if rows.is_empty() {
            d.emails.push(LabeledValue::new("casa", ""));
        } else {
            for lbl in rows {
                d.emails.push(LabeledValue::new(lbl, ""));
            }
        }
    }
    if d.urls.is_empty() && want(FieldKind::Url) {
        let rows: Vec<String> = settings
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::Url)
            .map(|(i, _)| settings.template_label_at(i))
            .collect();
        if rows.is_empty() {
            d.urls.push(LabeledValue::new("página web", ""));
        } else {
            for lbl in rows {
                d.urls.push(LabeledValue::new(lbl, ""));
            }
        }
    }
    if d.ims.is_empty() && want(FieldKind::InstantMessage) {
        let rows: Vec<(String, String)> = settings
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::InstantMessage)
            .map(|(i, _)| (settings.template_label_at(i), settings.template_service_at(i)))
            .collect();
        if rows.is_empty() {
            d.ims.push(ServiceHandle::new("casa", "Jabber", ""));
        } else {
            for (lbl, svc) in rows {
                d.ims.push(ServiceHandle::new(lbl, svc, ""));
            }
        }
    }
    if d.addresses.is_empty() && want(FieldKind::Address) {
        let rows: Vec<String> = settings
            .template_fields
            .iter()
            .enumerate()
            .filter(|(_, k)| **k == FieldKind::Address)
            .map(|(i, _)| settings.template_label_at(i))
            .collect();
        if rows.is_empty() {
            d.addresses.push(PostalAddress {
                label: "casa".into(),
                ..Default::default()
            });
        } else {
            for lbl in rows {
                d.addresses.push(PostalAddress {
                    label: lbl,
                    ..Default::default()
                });
            }
        }
    }
    if d.dates.is_empty() && settings.template_fields.contains(&FieldKind::Date) {
        for (i, k) in settings.template_fields.iter().enumerate() {
            if *k == FieldKind::Date {
                d.dates.push(LabeledValue::new(settings.template_label_at(i), ""));
            }
        }
    }
    if d.relations.is_empty() && settings.template_fields.contains(&FieldKind::Relation) {
        for (i, k) in settings.template_fields.iter().enumerate() {
            if *k == FieldKind::Relation {
                d.relations.push(LabeledValue::new(settings.template_label_at(i), ""));
            }
        }
    }
    if d.socials.is_empty()
        && (settings.template_fields.contains(&FieldKind::Twitter)
            || settings.template_fields.contains(&FieldKind::SocialProfile))
    {
        for (i, k) in settings.template_fields.iter().enumerate() {
            if matches!(*k, FieldKind::Twitter | FieldKind::SocialProfile) {
                d.socials.push(ServiceHandle::new(
                    settings.template_label_at(i),
                    settings.template_service_at(i),
                    "",
                ));
            }
        }
    }
    if let Some(k) = extra_field {
        match k {
            FieldKind::Phone => d.phones.push(LabeledValue::new("iPhone", "")),
            FieldKind::Email => d.emails.push(LabeledValue::new("trabajo", "")),
            FieldKind::Url => d.urls.push(LabeledValue::new("página web", "")),
            FieldKind::Date => d.dates.push(LabeledValue::new("aniversario", "")),
            FieldKind::Relation => d.relations.push(LabeledValue::new("pareja", "")),
            FieldKind::InstantMessage => d.ims.push(ServiceHandle::new("casa", "Jabber", "")),
            FieldKind::Twitter => d.socials.push(ServiceHandle::new("perfil", "Twitter", "")),
            FieldKind::SocialProfile => {
                d.socials.push(ServiceHandle::new("perfil", "LinkedIn", ""))
            }
            FieldKind::Address => d.addresses.push(PostalAddress {
                label: "trabajo".into(),
                ..Default::default()
            }),
            _ => {}
        }
    }
    d
}

/// Construye la vista de edición con `gtk4::Grid` de 2 columnas (eje vertical matemático exacto
/// entre avatar/etiquetas y campos), inputs planos sin caja gris y botón «OK» de cristal.
pub fn build_editor_view(
    draft: Contact,
    settings: &ContactsSettings,
    extra_fields: &[FieldKind],
    cb: EditorCallbacks,
) -> Overlay {
    let state = Rc::new(RefCell::new(draft));
    let is_company = state.borrow().is_company;

    let grid = Grid::builder()
        .column_spacing(COL_GAP)
        .row_spacing(5)
        .halign(Align::Center)
        .margin_top(48)
        .margin_bottom(28)
        .margin_start(24)
        .margin_end(24)
        .build();

    let mut row_idx: i32 = 0;
    fn attach_pair(
        grid: &Grid,
        row_idx: &mut i32,
        left: &impl IsA<gtk4::Widget>,
        right: &impl IsA<gtk4::Widget>,
    ) {
        left.as_ref().set_halign(Align::End);
        right.as_ref().set_halign(Align::Start);
        grid.attach(left, 0, *row_idx, 1, 1);
        grid.attach(right, 1, *row_idx, 1, 1);
        *row_idx += 1;
    }
    macro_rules! push_pair {
        ($left:expr, $right:expr) => {
            attach_pair(&grid, &mut row_idx, $left, $right)
        };
    }

    let has_opt = |k: FieldKind| {
        extra_fields.contains(&k) || settings.template_fields.contains(&k)
    };

    // ---- Fila 0: Avatar a la derecha de col 0 + Nombre/Empresa/Checkbox en col 1 ----
    let av_btn = Button::builder()
        .child(&build_avatar(&state.borrow(), 62, AvatarStyle::Editor))
        .has_frame(false)
        .halign(Align::End)
        .valign(Align::Start)
        .margin_bottom(14)
        .tooltip_text(t("contacts.choose_custom_image"))
        .css_classes(["ct-avatar-btn"])
        .build();
    av_btn.set_focus_on_click(false);
    {
        let st = state.clone();
        let on_pick = cb.on_pick_photo.clone();
        av_btn.connect_clicked(move |_| on_pick(st.borrow().clone()));
    }

    let ident_fields = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .valign(Align::Center)
        .margin_bottom(14)
        .build();

    let build_person_line = |primary: bool| -> GtkBox {
        let css = if primary { "ct-edit-primary" } else { "ct-edit-secondary" };
        let line = GtkBox::new(Orientation::Horizontal, 4);
        if has_opt(FieldKind::Prefix) || !state.borrow().prefix.is_empty() {
            let e = bound_entry(&state.borrow().prefix, t("contacts.field_prefix"), css, 5, {
                let st = state.clone();
                move |v| st.borrow_mut().prefix = v
            });
            line.append(&e);
        }
        let first_chars = (state.borrow().first_name.chars().count() as i32 + 1).clamp(7, 18);
        let first_e = bound_entry(
            &state.borrow().first_name,
            t("contacts.ph_first_name"),
            css,
            first_chars,
            {
                let st = state.clone();
                move |v| st.borrow_mut().first_name = v
            },
        );
        line.append(&first_e);

        if has_opt(FieldKind::MiddleName) || !state.borrow().middle_name.is_empty() {
            let e = bound_entry(
                &state.borrow().middle_name,
                t("contacts.field_middle_name"),
                css,
                8,
                {
                    let st = state.clone();
                    move |v| st.borrow_mut().middle_name = v
                },
            );
            line.append(&e);
        }

        let last_chars = (state.borrow().last_name.chars().count() as i32 + 1).clamp(9, 18);
        let last_e = bound_entry(
            &state.borrow().last_name,
            t("contacts.ph_last_name"),
            css,
            last_chars,
            {
                let st = state.clone();
                move |v| st.borrow_mut().last_name = v
            },
        );
        line.append(&last_e);

        if has_opt(FieldKind::Suffix) || !state.borrow().suffix.is_empty() {
            let e = bound_entry(&state.borrow().suffix, t("contacts.field_suffix"), css, 5, {
                let st = state.clone();
                move |v| st.borrow_mut().suffix = v
            });
            line.append(&e);
        }
        line
    };

    let build_company_entry = |primary: bool| -> Entry {
        let css = if primary { "ct-edit-primary" } else { "ct-edit-secondary" };
        let chars = (state.borrow().company.chars().count() as i32 + 1).clamp(12, 24);
        bound_entry(&state.borrow().company, t("contacts.ph_company"), css, chars, {
            let st = state.clone();
            move |v| st.borrow_mut().company = v
        })
    };

    // Si «Empresa» está marcado, el campo Empresa sube a la línea principal arriba.
    if is_company {
        ident_fields.append(&build_company_entry(true));
        ident_fields.append(&build_person_line(false));
    } else {
        ident_fields.append(&build_person_line(true));
        if has_opt(FieldKind::JobTitle) || !state.borrow().job_title.is_empty() {
            ident_fields.append(&bound_entry(
                &state.borrow().job_title,
                t("contacts.field_job_title"),
                "ct-edit-secondary",
                18,
                {
                    let st = state.clone();
                    move |v| st.borrow_mut().job_title = v
                },
            ));
        }
        if has_opt(FieldKind::Department) || !state.borrow().department.is_empty() {
            ident_fields.append(&bound_entry(
                &state.borrow().department,
                t("contacts.field_department"),
                "ct-edit-secondary",
                18,
                {
                    let st = state.clone();
                    move |v| st.borrow_mut().department = v
                },
            ));
        }
        ident_fields.append(&build_company_entry(false));
    }

    if has_opt(FieldKind::PhoneticName)
        || !state.borrow().phonetic_first.is_empty()
        || !state.borrow().phonetic_last.is_empty()
    {
        let ph_line = GtkBox::new(Orientation::Horizontal, 4);
        ph_line.append(&bound_entry(
            &state.borrow().phonetic_first,
            t("contacts.ph_phonetic_first"),
            "ct-edit-secondary",
            12,
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_first = v
            },
        ));
        ph_line.append(&bound_entry(
            &state.borrow().phonetic_last,
            t("contacts.ph_phonetic_last"),
            "ct-edit-secondary",
            12,
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_last = v
            },
        ));
        ident_fields.append(&ph_line);
    }

    if has_opt(FieldKind::Nickname) || !state.borrow().nickname.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().nickname,
            t("contacts.field_nickname"),
            "ct-edit-secondary",
            16,
            {
                let st = state.clone();
                move |v| st.borrow_mut().nickname = v
            },
        ));
    }

    if has_opt(FieldKind::MaidenName) || !state.borrow().maiden_name.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().maiden_name,
            t("contacts.field_maiden_name"),
            "ct-edit-secondary",
            16,
            {
                let st = state.clone();
                move |v| st.borrow_mut().maiden_name = v
            },
        ));
    }

    if has_opt(FieldKind::PhoneticCompany) || !state.borrow().phonetic_company.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().phonetic_company,
            t("contacts.field_phonetic_company"),
            "ct-edit-secondary",
            18,
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_company = v
            },
        ));
    }

    // Checkbox «Empresa»
    let company_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .margin_top(3)
        .margin_start(3)
        .build();
    let company_chk = checkbox::new(t("contacts.ph_company"), is_company);
    company_chk.add_css_class("ct-company-chk");
    {
        let st = state.clone();
        let on_redraft = cb.on_draft_changed.clone();
        company_chk.connect_toggled(move |btn| {
            let mut d = st.borrow().clone();
            if d.is_company != btn.is_active() {
                d.is_company = btn.is_active();
                on_redraft(d);
            }
        });
    }
    company_row.append(&company_chk);
    ident_fields.append(&company_row);
    push_pair!(&av_btn, &ident_fields);

    // ---- Teléfonos ----
    let phone_len = state.borrow().phones.len();
    for idx in 0..phone_len {
        let cur_lbl = state.borrow().phones[idx].label.clone();
        let cur_val = state.borrow().phones[idx].value.clone();
        let show_minus = !cur_val.trim().is_empty() || phone_len > 1;
        let left = make_left_label_widget(
            PHONE_LABELS,
            &cur_lbl,
            show_minus,
            {
                let st = state.clone();
                move |new_lbl| {
                    if let Some(p) = st.borrow_mut().phones.get_mut(idx) {
                        p.label = new_lbl;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.phones.len() {
                        d.phones.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let right = bound_entry(&cur_val, t("contacts.field_phone"), "ct-edit-val", 22, {
            let st = state.clone();
            move |new_val| {
                if let Some(p) = st.borrow_mut().phones.get_mut(idx) {
                    p.value = new_val;
                }
            }
        });
        push_pair!(&left, &right);
    }

    // ---- Correos electrónicos ----
    let email_len = state.borrow().emails.len();
    for idx in 0..email_len {
        let cur_lbl = state.borrow().emails[idx].label.clone();
        let cur_val = state.borrow().emails[idx].value.clone();
        let show_minus = !cur_val.trim().is_empty() || email_len > 1;
        let left = make_left_label_widget(
            EMAIL_LABELS,
            &cur_lbl,
            show_minus,
            {
                let st = state.clone();
                move |new_lbl| {
                    if let Some(e) = st.borrow_mut().emails.get_mut(idx) {
                        e.label = new_lbl;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.emails.len() {
                        d.emails.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let right = bound_entry(&cur_val, t("contacts.ph_email"), "ct-edit-val", 22, {
            let st = state.clone();
            move |new_val| {
                if let Some(e) = st.borrow_mut().emails.get_mut(idx) {
                    e.value = new_val;
                }
            }
        });
        push_pair!(&left, &right);
    }

    // ---- Pronombres (se oculta cuando «Empresa» está marcado) ----
    if !is_company && (has_opt(FieldKind::Pronouns) || !state.borrow().pronouns.is_empty()) {
        let current = if state.borrow().pronouns.is_empty() {
            PRONOUN_PRESETS[0].to_string()
        } else {
            state.borrow().pronouns.clone()
        };
        let muted_val = state.borrow().pronouns.is_empty();
        let picker = inline_menu_picker(
            &current,
            PRONOUN_PRESETS,
            None,
            false,
            if muted_val { PickerLook::MutedChevronDown } else { PickerLook::Value },
            false,
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move |chosen| {
                    let mut d = st.borrow().clone();
                    d.pronouns = if chosen == PRONOUN_PRESETS[0] {
                        String::new()
                    } else {
                        chosen
                    };
                    on_redraft(d);
                }
            },
        );
        push_pair!(&right_muted_label(t("contacts.lbl_pronouns")), &picker);
    }

    // ---- Tono de llamada ----
    if has_opt(FieldKind::Ringtone) || !state.borrow().ringtone.is_empty() {
        let cur = if state.borrow().ringtone.is_empty() {
            "Reflejo".to_string()
        } else {
            state.borrow().ringtone.clone()
        };
        let picker = inline_menu_picker(
            &cur,
            RINGTONES,
            Some(("Predeterminado", "Reflejo")),
            false,
            PickerLook::Value,
            true,
            {
                let st = state.clone();
                move |chosen| st.borrow_mut().ringtone = chosen
            },
        );
        push_pair!(&right_muted_label(t("contacts.lbl_ringtone")), &picker);
    }

    // ---- Tono de texto ----
    if has_opt(FieldKind::TextTone) || !state.borrow().text_tone.is_empty() {
        let cur = if state.borrow().text_tone.is_empty() {
            "Nota".to_string()
        } else {
            state.borrow().text_tone.clone()
        };
        let picker = inline_menu_picker(
            &cur,
            TEXT_TONES,
            Some(("Predeterminado", "Nota")),
            false,
            PickerLook::Value,
            true,
            {
                let st = state.clone();
                move |chosen| st.borrow_mut().text_tone = chosen
            },
        );
        push_pair!(&right_muted_label(t("contacts.lbl_text_tone")), &picker);
    }

    // ---- Páginas web ----
    let url_len = state.borrow().urls.len();
    for idx in 0..url_len {
        let cur_lbl = state.borrow().urls[idx].label.clone();
        let cur_val = state.borrow().urls[idx].value.clone();
        let show_minus = !cur_val.trim().is_empty() || url_len > 1;
        let left = make_left_label_widget(
            URL_LABELS,
            &cur_lbl,
            show_minus,
            {
                let st = state.clone();
                move |new_lbl| {
                    if let Some(u) = st.borrow_mut().urls.get_mut(idx) {
                        u.label = new_lbl;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.urls.len() {
                        d.urls.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let right = bound_entry(&cur_val, "URL", "ct-edit-val", 22, {
            let st = state.clone();
            move |new_val| {
                if let Some(u) = st.borrow_mut().urls.get_mut(idx) {
                    u.value = new_val;
                }
            }
        });
        push_pair!(&left, &right);
    }

    // ---- Cumpleaños ----
    if has_opt(FieldKind::Birthday) || !state.borrow().birthday.is_empty() {
        let e = bound_entry(
            &state.borrow().birthday,
            t("contacts.ph_birthday"),
            "ct-edit-val",
            18,
            {
                let st = state.clone();
                move |v| st.borrow_mut().birthday = v
            },
        );
        push_pair!(&right_muted_label(t("contacts.lbl_birthday")), &e);
    }

    if has_opt(FieldKind::LunarBirthday) || !state.borrow().lunar_birthday.is_empty() {
        let e = bound_entry(
            &state.borrow().lunar_birthday,
            t("contacts.ph_birthday"),
            "ct-edit-val",
            18,
            {
                let st = state.clone();
                move |v| st.borrow_mut().lunar_birthday = v
            },
        );
        push_pair!(&right_muted_label(t("contacts.field_lunar_birthday")), &e);
    }

    if has_opt(FieldKind::VerificationCode) || !state.borrow().verification_code.is_empty() {
        let e = bound_entry(
            &state.borrow().verification_code,
            t("contacts.field_verification_code"),
            "ct-edit-val",
            18,
            {
                let st = state.clone();
                move |v| st.borrow_mut().verification_code = v
            },
        );
        push_pair!(&right_muted_label(t("contacts.field_verification_code")), &e);
    }

    // ---- Fechas extra ----
    let date_len = state.borrow().dates.len();
    for idx in 0..date_len {
        let cur_lbl = state.borrow().dates[idx].label.clone();
        let cur_val = state.borrow().dates[idx].value.clone();
        let left = make_left_label_widget(
            &["aniversario", "otro"],
            &cur_lbl,
            true,
            {
                let st = state.clone();
                move |l| {
                    if let Some(d) = st.borrow_mut().dates.get_mut(idx) {
                        d.label = l;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.dates.len() {
                        d.dates.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let right = bound_entry(&cur_val, t("contacts.ph_birthday"), "ct-edit-val", 18, {
            let st = state.clone();
            move |v| {
                if let Some(d) = st.borrow_mut().dates.get_mut(idx) {
                    d.value = v;
                }
            }
        });
        push_pair!(&left, &right);
    }

    // ---- Relaciones ----
    let rel_len = state.borrow().relations.len();
    for idx in 0..rel_len {
        let cur_lbl = state.borrow().relations[idx].label.clone();
        let cur_val = state.borrow().relations[idx].value.clone();
        let left = make_left_label_widget(
            &["pareja", "madre", "padre", "hermano/a", "amigo/a", "asistente", "jefe/a"],
            &cur_lbl,
            true,
            {
                let st = state.clone();
                move |l| {
                    if let Some(r) = st.borrow_mut().relations.get_mut(idx) {
                        r.label = l;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.relations.len() {
                        d.relations.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let right = bound_entry(&cur_val, t("contacts.ph_name"), "ct-edit-val", 18, {
            let st = state.clone();
            move |v| {
                if let Some(r) = st.borrow_mut().relations.get_mut(idx) {
                    r.value = v;
                }
            }
        });
        push_pair!(&left, &right);
    }

    // ---- Mensajería instantánea ----
    let im_len = state.borrow().ims.len();
    for idx in 0..im_len {
        let cur = state.borrow().ims[idx].clone();
        let show_minus = !cur.username.trim().is_empty() || im_len > 1;
        let left = make_left_label_widget(
            ADDR_LABELS,
            &cur.label,
            show_minus,
            {
                let st = state.clone();
                move |lbl| {
                    if let Some(item) = st.borrow_mut().ims.get_mut(idx) {
                        item.label = lbl;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.ims.len() {
                        d.ims.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );

        let right_box = GtkBox::new(Orientation::Horizontal, 4);
        let user_e = bound_entry(&cur.username, t("contacts.ph_username"), "ct-edit-val", 14, {
            let st = state.clone();
            move |v| {
                if let Some(item) = st.borrow_mut().ims.get_mut(idx) {
                    item.username = v;
                }
            }
        });
        right_box.append(&user_e);

        let srv_picker = inline_menu_picker(
            &cur.service,
            IM_SERVICES,
            None,
            false,
            PickerLook::Value,
            false,
            {
                let st = state.clone();
                move |srv| {
                    if let Some(item) = st.borrow_mut().ims.get_mut(idx) {
                        item.service = srv;
                    }
                }
            },
        );
        right_box.append(&srv_picker);
        push_pair!(&left, &right_box);
    }

    // ---- Perfiles sociales ----
    let soc_len = state.borrow().socials.len();
    for idx in 0..soc_len {
        let cur = state.borrow().socials[idx].clone();
        let left = make_left_label_widget(
            SOCIAL_SERVICES,
            &cur.service,
            true,
            {
                let st = state.clone();
                move |srv| {
                    if let Some(item) = st.borrow_mut().socials.get_mut(idx) {
                        item.service = srv;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.socials.len() {
                        d.socials.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        let user_e = bound_entry(&cur.username, "@usuario", "ct-edit-val", 18, {
            let st = state.clone();
            move |v| {
                if let Some(item) = st.borrow_mut().socials.get_mut(idx) {
                    item.username = v;
                }
            }
        });
        push_pair!(&left, &user_e);
    }

    // ---- Direcciones postales ----
    let addr_len = state.borrow().addresses.len();
    for idx in 0..addr_len {
        let cur = state.borrow().addresses[idx].clone();
        let show_minus = !cur.is_empty() || addr_len > 1;
        let left = make_left_label_widget(
            ADDR_LABELS,
            &cur.label,
            show_minus,
            {
                let st = state.clone();
                move |lbl| {
                    if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                        a.label = lbl;
                    }
                }
            },
            {
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.addresses.len() {
                        d.addresses.remove(idx);
                    }
                    on_redraft(d);
                }
            },
        );
        left.set_valign(Align::Start);

        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .build();
        col.append(&bound_entry(&cur.street, t("contacts.ph_street"), "ct-edit-val", 22, {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.street = v;
                }
            }
        }));
        let city_line = GtkBox::new(Orientation::Horizontal, 2);
        city_line.append(&bound_entry(&cur.postal_code, t("contacts.ph_postal_code"), "ct-edit-val", 5, {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.postal_code = v;
                }
            }
        }));
        city_line.append(&bound_entry(&cur.city, t("contacts.ph_city"), "ct-edit-val", 8, {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.city = v;
                }
            }
        }));
        city_line.append(&bound_entry(&cur.state, t("contacts.ph_state"), "ct-edit-val", 8, {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.state = v;
                }
            }
        }));
        col.append(&city_line);
        col.append(&bound_entry(&cur.country, t("contacts.ph_country"), "ct-edit-val", 22, {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.country = v;
                }
            }
        }));
        push_pair!(&left, &col);
    }

    // ---- Nota (limpia, sin recuadro gris) ----
    let note_lbl = right_muted_label(t("contacts.lbl_note"));
    note_lbl.set_valign(Align::Start);
    note_lbl.set_margin_top(6);

    let tv = TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .width_request(210)
        .height_request(52)
        .margin_top(4)
        .margin_start(4)
        .css_classes(["ct-notes-edit"])
        .build();
    tv.buffer().set_text(&state.borrow().notes);
    {
        let st = state.clone();
        tv.buffer().connect_changed(move |buf| {
            let txt = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            st.borrow_mut().notes = txt;
        });
    }
    push_pair!(&note_lbl, &tv);

    // ---- Color del póster ----
    let dots = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .margin_top(4)
        .margin_start(4)
        .build();
    let current_pal = state.borrow().poster_palette;
    for (pidx, (_, top, _, bot)) in POSTER_PALETTES.iter().enumerate() {
        let dot = DrawingArea::builder()
            .content_width(16)
            .content_height(16)
            .can_target(false)
            .build();
        let (t_c, b_c) = (*top, *bot);
        dot.set_draw_func(move |_, cr, w, h| {
            let r = f64::from(w.min(h)) * 0.5;
            cr.arc(
                f64::from(w) * 0.5,
                f64::from(h) * 0.5,
                r,
                0.0,
                std::f64::consts::TAU,
            );
            let g = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, f64::from(h));
            g.add_color_stop_rgb(0.0, t_c[0], t_c[1], t_c[2]);
            g.add_color_stop_rgb(1.0, b_c[0], b_c[1], b_c[2]);
            let _ = cr.set_source(&g);
            let _ = cr.fill();
        });
        let b = Button::builder()
            .child(&dot)
            .css_classes(if pidx == current_pal {
                vec!["ct-swatch-btn", "active"]
            } else {
                vec!["ct-swatch-btn"]
            })
            .build();
        b.set_focus_on_click(false);
        let st = state.clone();
        let on_redraft = cb.on_draft_changed.clone();
        b.connect_clicked(move |_| {
            let mut d = st.borrow().clone();
            d.poster_palette = pidx;
            on_redraft(d);
        });
        dots.append(&b);
    }
    let poster_lbl = right_muted_label(t("contacts.lbl_poster"));
    poster_lbl.set_margin_top(4);
    push_pair!(&poster_lbl, &dots);

    // ---- Scroll a altura completa + barra flotante transparente con botón «OK» de cristal ----
    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&grid)
        .css_classes(["ct-editor-pane", "ct-poster-scroll"])
        .build();

    let root = Overlay::builder()
        .child(&scroll)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["ct-editor-pane"])
        .build();

    let top = GtkBox::builder()
        .margin_top(OK_BTN_INSET)
        .margin_end(OK_BTN_INSET)
        .margin_start(OK_BTN_INSET)
        .css_classes(["ct-editor-topbar"])
        .build();
    top.append(&GtkBox::builder().hexpand(true).build());

    let ok_btn = Button::builder()
        .label("OK")
        .has_frame(false)
        .css_classes(["ct-ok-btn"])
        .build();
    ok_btn.set_focus_on_click(false);
    {
        let st = state.clone();
        let on_commit = cb.on_commit.clone();
        ok_btn.connect_clicked(move |_| {
            let mut finished = st.borrow().clone();
            finished.prune_empty_entries();
            on_commit(finished);
        });
    }
    let ok_glass = wrap_cc_glass_accent_button(&ok_btn, f64::from(OK_BTN_INSET));
    top.append(&ok_glass);

    let top_handle = WindowHandle::builder()
        .child(&top)
        .valign(Align::Start)
        .hexpand(true)
        .css_classes(["ct-editor-topbar"])
        .build();
    root.add_overlay(&top_handle);
    root.set_measure_overlay(&top_handle, false);

    root
}

fn bound_entry(
    initial: &str,
    placeholder: &str,
    css: &str,
    width_chars: i32,
    on_change: impl Fn(String) + 'static,
) -> Entry {
    let e = Entry::builder()
        .text(initial)
        .placeholder_text(placeholder)
        .width_chars(width_chars)
        .has_frame(false)
        .css_classes(["flat", css])
        .build();
    e.connect_changed(move |entry| on_change(entry.text().to_string()));
    e
}

fn right_muted_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(1.0)
        .halign(Align::End)
        .valign(Align::Center)
        .css_classes(["ct-edit-label-muted"])
        .build()
}

fn make_minus_btn(on_click: impl Fn() + 'static) -> Button {
    let b = Button::builder()
        .label("−")
        .valign(Align::Center)
        .css_classes(["ct-minus-circle"])
        .build();
    b.set_focus_on_click(false);
    b.connect_clicked(move |_| on_click());
    b
}

/// Dibuja en Cairo las flechas apiladas verticalmente (`⌃` arriba y `⌄` abajo) estilo macOS,
/// o una sola flecha `⌄` para «Seleccionar pronombres».
pub(super) fn make_chevron_glyph(single_down: bool) -> DrawingArea {
    let da = DrawingArea::builder()
        .content_width(9)
        .content_height(12)
        .valign(Align::Center)
        .can_target(false)
        .build();
    da.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        cr.set_source_rgba(
            f64::from(c.red()),
            f64::from(c.green()),
            f64::from(c.blue()),
            f64::from(c.alpha()),
        );
        cr.set_line_width(1.25);
        cr.set_line_cap(LineCap::Round);
        cr.set_line_join(LineJoin::Round);
        let cx = f64::from(w) * 0.5;
        let cy = f64::from(h) * 0.5;
        let dx = 2.4;
        let dy = 2.0;
        if single_down {
            cr.move_to(cx - dx, cy - 1.0);
            cr.line_to(cx, cy + 1.6);
            cr.line_to(cx + dx, cy - 1.0);
            let _ = cr.stroke();
        } else {
            // Arriba (⌃)
            let ty = cy - 2.3;
            cr.move_to(cx - dx, ty + dy * 0.5);
            cr.line_to(cx, ty - dy * 0.5);
            cr.line_to(cx + dx, ty + dy * 0.5);
            let _ = cr.stroke();
            // Abajo (⌄)
            let by = cy + 2.3;
            cr.move_to(cx - dx, by - dy * 0.5);
            cr.line_to(cx, by + dy * 0.5);
            cr.line_to(cx + dx, by - dy * 0.5);
            let _ = cr.stroke();
        }
    });
    da
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PickerLook {
    /// Etiqueta azul en columna izquierda (`celular`, `casa`, `página web`).
    BlueLabel,
    /// Valor normal en columna derecha (`Reflejo`, `Nota`, `Jabber`).
    Value,
    /// Placeholder atenuado con chevron hacia abajo (`Seleccionar pronombres`).
    MutedChevronDown,
}

pub(super) fn inline_menu_picker(
    initial: &str,
    options: &'static [&'static str],
    default_header: Option<(&'static str, &'static str)>,
    allow_custom: bool,
    look: PickerLook,
    _scrollable: bool,
    on_choose: impl Fn(String) + 'static,
) -> Button {
    let current = Rc::new(RefCell::new(initial.to_string()));
    let (lbl_css, chev_css) = match look {
        PickerLook::BlueLabel => ("ct-inline-lbl-blue", "ct-inline-lbl-blue"),
        PickerLook::Value => ("ct-inline-lbl-val", "ct-inline-lbl-val"),
        PickerLook::MutedChevronDown => ("ct-inline-lbl-muted", "ct-inline-lbl-muted"),
    };
    let text_lbl = Label::builder()
        .label(initial)
        .xalign(if look == PickerLook::BlueLabel { 1.0 } else { 0.0 })
        .css_classes([lbl_css])
        .build();
    let chev = make_chevron_glyph(look == PickerLook::MutedChevronDown);
    chev.add_css_class(chev_css);

    let inner = GtkBox::new(Orientation::Horizontal, 3);
    inner.append(&text_lbl);
    inner.append(&chev);

    let btn = Button::builder()
        .child(&inner)
        .has_frame(false)
        .halign(if look == PickerLook::BlueLabel {
            Align::End
        } else {
            Align::Start
        })
        .valign(Align::Center)
        .css_classes(["ct-inline-select"])
        .build();
    btn.set_focus_on_click(false);

    let on_choose = Rc::new(on_choose);
    let cur_c = current.clone();
    let lbl_c = text_lbl.clone();
    btn.connect_clicked(move |anchor| {
        let menu = select::Menu::new(false);
        let active = cur_c.borrow().clone();

        if let Some((hdr, def_val)) = default_header {
            menu.append_heading(hdr);
            let cur_r = cur_c.clone();
            let lbl_r = lbl_c.clone();
            let cb = on_choose.clone();
            menu.append_option(def_val, None, false, move || {
                *cur_r.borrow_mut() = def_val.to_string();
                lbl_r.set_label(def_val);
                cb(def_val.to_string());
            });
            menu.append_separator();
        }

        for &opt in options {
            if opt == "Ninguno" {
                menu.append_separator();
            }
            let selected = opt.eq_ignore_ascii_case(&active);
            let cur_r = cur_c.clone();
            let lbl_r = lbl_c.clone();
            let cb = on_choose.clone();
            menu.append_option(opt, None, selected, move || {
                *cur_r.borrow_mut() = opt.to_string();
                lbl_r.set_label(opt);
                cb(opt.to_string());
            });
        }

        if allow_custom {
            menu.append_separator();
            let anchor_w = anchor.downgrade();
            let cur_r = cur_c.clone();
            let lbl_r = lbl_c.clone();
            let cb = on_choose.clone();
            menu.append_action("Personalizar...", true, move || {
                if let Some(a) = anchor_w.upgrade() {
                    open_custom_label_popover(&a, &cur_r, &lbl_r, cb.clone());
                }
            });
        }

        menu.popup(anchor, &lbl_c);
    });

    btn
}

fn open_custom_label_popover(
    anchor: &Button,
    current: &Rc<RefCell<String>>,
    label_widget: &Label,
    on_choose: Rc<dyn Fn(String)>,
) {
    let bubble = Bubble::menu();
    bubble.popover.set_parent(anchor);
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();
    let entry = Entry::builder()
        .text(&*current.borrow())
        .placeholder_text("Etiqueta personalizada")
        .width_chars(16)
        .build();
    let ok = Button::builder()
        .label("OK")
        .css_classes(["ct-modal-btn", "suggested"])
        .build();
    let commit = {
        let p = bubble.popover.clone();
        let cur = current.clone();
        let lbl = label_widget.clone();
        let e = entry.clone();
        let cb = on_choose;
        Rc::new(move || {
            let txt = e.text().trim().to_string();
            if !txt.is_empty() {
                *cur.borrow_mut() = txt.clone();
                lbl.set_label(&txt);
                cb(txt);
            }
            p.popdown();
        })
    };
    {
        let c = commit.clone();
        ok.connect_clicked(move |_| c());
    }
    {
        let c = commit;
        entry.connect_activate(move |_| c());
    }
    row.append(&malus_de_ui::field::wrap(&entry, None));
    row.append(&ok);
    bubble.body.append(&row);
    bubble.popover.connect_closed(|p| p.unparent());
    bubble.popover.popup();
    entry.grab_focus();
}

fn make_left_label_widget(
    labels: &'static [&'static str],
    current_label: &str,
    show_minus: bool,
    on_label: impl Fn(String) + 'static,
    on_remove: impl Fn() + 'static,
) -> GtkBox {
    let slot = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::End)
        .valign(Align::Center)
        .build();
    if show_minus {
        slot.append(&make_minus_btn(on_remove));
    }
    let picker = inline_menu_picker(
        current_label,
        labels,
        None,
        true,
        PickerLook::BlueLabel,
        false,
        on_label,
    );
    slot.append(&picker);
    slot
}

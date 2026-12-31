//! Modo Edición de la tarjeta del contacto (idéntico al formulario de macOS Contactos).

use super::avatar::{build_avatar, AvatarStyle};
use contacts_core::model::{
    Contact, ContactsSettings, FieldKind, LabeledValue, PostalAddress, ServiceHandle,
    POSTER_PALETTES,
};
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Entry, Label, Orientation, PolicyType, ScrolledWindow, TextView,
    WindowHandle,
};
use malus_de_common::i18n::t;
use malus_de_ui::checkbox;
use malus_de_ui::select::Select;
use std::cell::RefCell;
use std::rc::Rc;

const LABEL_COL_W: i32 = 104;

pub const PHONE_LABELS: &[&str] = &[
    "celular",
    "iPhone",
    "casa",
    "trabajo",
    "principal",
    "fax de casa",
    "fax del trabajo",
    "otro",
];

pub const EMAIL_LABELS: &[&str] = &["casa", "trabajo", "iCloud", "otro"];
pub const URL_LABELS: &[&str] = &["página web", "casa", "trabajo", "otro"];
pub const ADDR_LABELS: &[&str] = &["casa", "trabajo", "otro"];
pub const IM_SERVICES: &[&str] = &[
    "Jabber",
    "WhatsApp",
    "Telegram",
    "Signal",
    "Discord",
    "Matrix",
    "Slack",
    "Facebook",
    "Google Talk",
    "IRC",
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
pub const RINGTONES: &[&str] = &[
    "Reflejo",
    "Alba",
    "Arboleda",
    "Arpegio",
    "Cascabeles",
    "Cima",
    "Cuádruple",
    "Despertar",
    "Despegue",
    "Espiral",
    "Gajos",
    "Inclinación",
    "Malvado",
    "Mercurio",
    "Ondas",
    "Radar",
];
pub const TEXT_TONES: &[&str] = &[
    "Nota",
    "Acorde",
    "Bambú",
    "Círculos",
    "Completo",
    "Hola",
    "Ingreso",
    "Palomitas",
    "Pulso",
    "Síntesis",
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

/// Asegura que la copia de trabajo contenga al menos las filas de la plantilla + un campo pedido.
pub fn prepare_draft(
    contact: &Contact,
    settings: &ContactsSettings,
    extra_field: Option<FieldKind>,
) -> Contact {
    let mut d = contact.clone();
    let want = |k: FieldKind| settings.template_fields.contains(&k) || extra_field == Some(k);

    if d.phones.is_empty() && want(FieldKind::Phone) {
        d.phones.push(LabeledValue::new("celular", ""));
    }
    if d.emails.is_empty() && want(FieldKind::Email) {
        d.emails.push(LabeledValue::new("casa", ""));
    }
    if d.urls.is_empty() && want(FieldKind::Url) {
        d.urls.push(LabeledValue::new("página web", ""));
    }
    if d.ims.is_empty() && want(FieldKind::InstantMessage) {
        d.ims.push(ServiceHandle::new("casa", "Jabber", ""));
    }
    if d.addresses.is_empty() && want(FieldKind::Address) {
        d.addresses.push(PostalAddress {
            label: "casa".into(),
            ..Default::default()
        });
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

/// Construye la vista de edición del contacto con formulario estructurado en dos columnas.
pub fn build_editor_view(
    draft: Contact,
    settings: &ContactsSettings,
    extra_fields: &[FieldKind],
    cb: EditorCallbacks,
) -> GtkBox {
    let state = Rc::new(RefCell::new(draft));
    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["ct-editor-pane"])
        .build();

    // Cabecera arrastrable con botón azul squircle «OK» concéntrico a la esquina de la ventana
    let top = GtkBox::builder()
        .margin_top(12)
        .margin_end(12)
        .margin_start(12)
        .margin_bottom(4)
        .build();
    top.append(&GtkBox::builder().hexpand(true).build());
    let ok_btn = Button::builder()
        .label(t("common.ok"))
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
    let ok_bg = gtk4::DrawingArea::builder()
        .can_target(false)
        .hexpand(false)
        .vexpand(false)
        .build();
    let ok_w = ok_btn.downgrade();
    ok_bg.set_draw_func(move |area, cr, w, h| {
        let Some(b) = ok_w.upgrade() else { return };
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 2.0 || hf < 2.0 {
            return;
        }
        let win_r = malus_de_common::config::DisplaysConfig::current_window_corner_radius();
        let r = malus_de_ui::tokens::concentric_radius(win_r, 12.0, hf);
        let acc = malus_de_ui::paint::theme_accent(area);
        let flags = b.state_flags();
        let mult = if flags.contains(gtk4::StateFlags::ACTIVE) {
            0.88
        } else if flags.contains(gtk4::StateFlags::PRELIGHT) {
            1.08
        } else {
            1.0
        };
        let fill = malus_de_ui::tokens::Rgba::new(
            (acc.r * mult).min(1.0),
            (acc.g * mult).min(1.0),
            (acc.b * mult).min(1.0),
            1.0,
        );
        malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, r);
        malus_de_ui::shape::fill(cr, fill);
    });
    let ok_bg_ref = ok_bg.clone();
    ok_btn.connect_state_flags_changed(move |_, _| ok_bg_ref.queue_draw());
    let ok_ov = gtk4::Overlay::builder().child(&ok_bg).valign(Align::Center).build();
    ok_ov.add_overlay(&ok_btn);
    ok_ov.set_measure_overlay(&ok_btn, true);
    top.append(&ok_ov);
    root.append(&WindowHandle::builder().child(&top).build());

    let form = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_start(22)
        .margin_end(22)
        .margin_top(8)
        .margin_bottom(24)
        .build();

    // ---- Cabecera de identidad: avatar clicable + Nombre / Apellidos / Cargo / Empresa ----
    let ident_row = GtkBox::new(Orientation::Horizontal, 14);
    ident_row.set_margin_bottom(12);
    ident_row.set_margin_start(26);

    let av_btn = Button::builder()
        .child(&build_avatar(&state.borrow(), 66, AvatarStyle::Editor))
        .has_frame(false)
        .valign(Align::Start)
        .tooltip_text(t("contacts.choose_custom_image"))
        .build();
    av_btn.set_focus_on_click(false);
    {
        let st = state.clone();
        let on_pick = cb.on_pick_photo.clone();
        av_btn.connect_clicked(move |_| on_pick(st.borrow().clone()));
    }
    ident_row.append(&av_btn);

    let ident_fields = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();

    let has_opt = |k: FieldKind| {
        extra_fields.contains(&k) || settings.template_fields.contains(&k)
    };

    // Prefijo / Nombre / Segundo nombre / Apellidos / Sufijo
    let name_line = GtkBox::new(Orientation::Horizontal, 4);
    if has_opt(FieldKind::Prefix) || !state.borrow().prefix.is_empty() {
        let e = bound_entry(&state.borrow().prefix, t("contacts.field_prefix"), "ct-edit-name", {
            let st = state.clone();
            move |v| st.borrow_mut().prefix = v
        });
        e.set_width_chars(6);
        name_line.append(&e);
    }
    let first_e = bound_entry(&state.borrow().first_name, t("contacts.ph_first_name"), "ct-edit-name", {
        let st = state.clone();
        move |v| st.borrow_mut().first_name = v
    });
    first_e.set_hexpand(true);
    name_line.append(&first_e);

    if has_opt(FieldKind::MiddleName) || !state.borrow().middle_name.is_empty() {
        let e = bound_entry(&state.borrow().middle_name, t("contacts.field_middle_name"), "ct-edit-name", {
            let st = state.clone();
            move |v| st.borrow_mut().middle_name = v
        });
        e.set_width_chars(10);
        name_line.append(&e);
    }

    let last_e = bound_entry(&state.borrow().last_name, t("contacts.ph_last_name"), "ct-edit-name", {
        let st = state.clone();
        move |v| st.borrow_mut().last_name = v
    });
    last_e.set_hexpand(true);
    name_line.append(&last_e);

    if has_opt(FieldKind::Suffix) || !state.borrow().suffix.is_empty() {
        let e = bound_entry(&state.borrow().suffix, t("contacts.field_suffix"), "ct-edit-name", {
            let st = state.clone();
            move |v| st.borrow_mut().suffix = v
        });
        e.set_width_chars(6);
        name_line.append(&e);
    }
    ident_fields.append(&name_line);

    if has_opt(FieldKind::PhoneticName)
        || !state.borrow().phonetic_first.is_empty()
        || !state.borrow().phonetic_last.is_empty()
    {
        let ph_line = GtkBox::new(Orientation::Horizontal, 4);
        let pf = bound_entry(
            &state.borrow().phonetic_first,
            t("contacts.ph_phonetic_first"),
            "ct-edit-sub",
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_first = v
            },
        );
        pf.set_hexpand(true);
        let pl = bound_entry(
            &state.borrow().phonetic_last,
            t("contacts.ph_phonetic_last"),
            "ct-edit-sub",
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_last = v
            },
        );
        pl.set_hexpand(true);
        ph_line.append(&pf);
        ph_line.append(&pl);
        ident_fields.append(&ph_line);
    }

    if has_opt(FieldKind::Nickname) || !state.borrow().nickname.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().nickname,
            t("contacts.field_nickname"),
            "ct-edit-sub",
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
            "ct-edit-sub",
            {
                let st = state.clone();
                move |v| st.borrow_mut().maiden_name = v
            },
        ));
    }

    if has_opt(FieldKind::JobTitle) || !state.borrow().job_title.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().job_title,
            t("contacts.field_job_title"),
            "ct-edit-sub",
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
            "ct-edit-sub",
            {
                let st = state.clone();
                move |v| st.borrow_mut().department = v
            },
        ));
    }

    ident_fields.append(&bound_entry(
        &state.borrow().company,
        t("contacts.ph_company"),
        "ct-edit-sub",
        {
            let st = state.clone();
            move |v| st.borrow_mut().company = v
        },
    ));

    if has_opt(FieldKind::PhoneticCompany) || !state.borrow().phonetic_company.is_empty() {
        ident_fields.append(&bound_entry(
            &state.borrow().phonetic_company,
            t("contacts.field_phonetic_company"),
            "ct-edit-sub",
            {
                let st = state.clone();
                move |v| st.borrow_mut().phonetic_company = v
            },
        ));
    }

    let company_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .margin_top(3)
        .margin_start(4)
        .build();
    let company_chk = checkbox::new(t("contacts.ph_company"), state.borrow().is_company);
    {
        let st = state.clone();
        company_chk.connect_toggled(move |btn| st.borrow_mut().is_company = btn.is_active());
    }
    company_row.append(&company_chk);
    ident_fields.append(&company_row);
    ident_row.append(&ident_fields);
    form.append(&ident_row);

    // ---- Teléfonos ----
    let phone_len = state.borrow().phones.len();
    for idx in 0..phone_len {
        let cur_lbl = state.borrow().phones[idx].label.clone();
        let cur_val = state.borrow().phones[idx].value.clone();
        let row = make_labeled_select_row(
            PHONE_LABELS,
            &cur_lbl,
            &cur_val,
            t("contacts.field_phone"),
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
                move |new_val| {
                    if let Some(p) = st.borrow_mut().phones.get_mut(idx) {
                        p.value = new_val;
                    }
                }
            },
            Some({
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.phones.len() {
                        d.phones.remove(idx);
                    }
                    on_redraft(d);
                }
            }),
            if idx + 1 == phone_len {
                Some({
                    let st = state.clone();
                    let on_redraft = cb.on_draft_changed.clone();
                    move || {
                        let mut d = st.borrow().clone();
                        d.phones.push(LabeledValue::new("iPhone", ""));
                        on_redraft(d);
                    }
                })
            } else {
                None
            },
        );
        form.append(&row);
    }

    // ---- Correos electrónicos ----
    let email_len = state.borrow().emails.len();
    for idx in 0..email_len {
        let cur_lbl = state.borrow().emails[idx].label.clone();
        let cur_val = state.borrow().emails[idx].value.clone();
        let row = make_labeled_select_row(
            EMAIL_LABELS,
            &cur_lbl,
            &cur_val,
            t("contacts.ph_email"),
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
                move |new_val| {
                    if let Some(e) = st.borrow_mut().emails.get_mut(idx) {
                        e.value = new_val;
                    }
                }
            },
            Some({
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.emails.len() {
                        d.emails.remove(idx);
                    }
                    on_redraft(d);
                }
            }),
            if idx + 1 == email_len {
                Some({
                    let st = state.clone();
                    let on_redraft = cb.on_draft_changed.clone();
                    move || {
                        let mut d = st.borrow().clone();
                        d.emails.push(LabeledValue::new("trabajo", ""));
                        on_redraft(d);
                    }
                })
            } else {
                None
            },
        );
        form.append(&row);
    }

    // ---- Pronombres ----
    if has_opt(FieldKind::Pronouns) || !state.borrow().pronouns.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.lbl_pronouns"), true));
        let init_idx = PRONOUN_PRESETS
            .iter()
            .position(|&p| p == state.borrow().pronouns)
            .unwrap_or(0);
        let sel = Select::new(PRONOUN_PRESETS, init_idx as u32);
        {
            let st = state.clone();
            sel.connect_changed(move |idx| {
                let i = idx as usize;
                st.borrow_mut().pronouns = if i == 0 {
                    String::new()
                } else {
                    PRONOUN_PRESETS.get(i).copied().unwrap_or("").to_string()
                };
            });
        }
        row.append(sel.widget());
        form.append(&row);
    }

    // ---- Tono de llamada y Tono de texto ----
    if has_opt(FieldKind::Ringtone) || !state.borrow().ringtone.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.lbl_ringtone"), true));
        let idx = RINGTONES
            .iter()
            .position(|&r| r == state.borrow().ringtone)
            .unwrap_or(0);
        let sel = Select::new(RINGTONES, idx as u32);
        {
            let st = state.clone();
            sel.connect_changed(move |i| {
                if let Some(&name) = RINGTONES.get(i as usize) {
                    st.borrow_mut().ringtone = name.to_string();
                }
            });
        }
        row.append(sel.widget());
        form.append(&row);
    }

    if has_opt(FieldKind::TextTone) || !state.borrow().text_tone.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.lbl_text_tone"), true));
        let idx = TEXT_TONES
            .iter()
            .position(|&r| r == state.borrow().text_tone)
            .unwrap_or(0);
        let sel = Select::new(TEXT_TONES, idx as u32);
        {
            let st = state.clone();
            sel.connect_changed(move |i| {
                if let Some(&name) = TEXT_TONES.get(i as usize) {
                    st.borrow_mut().text_tone = name.to_string();
                }
            });
        }
        row.append(sel.widget());
        form.append(&row);
    }

    // ---- Páginas web ----
    let url_len = state.borrow().urls.len();
    for idx in 0..url_len {
        let cur_lbl = state.borrow().urls[idx].label.clone();
        let cur_val = state.borrow().urls[idx].value.clone();
        let row = make_labeled_select_row(
            URL_LABELS,
            &cur_lbl,
            &cur_val,
            "URL",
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
                move |new_val| {
                    if let Some(u) = st.borrow_mut().urls.get_mut(idx) {
                        u.value = new_val;
                    }
                }
            },
            Some({
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.urls.len() {
                        d.urls.remove(idx);
                    }
                    on_redraft(d);
                }
            }),
            None::<fn()>,
        );
        form.append(&row);
    }

    // ---- Cumpleaños ----
    if has_opt(FieldKind::Birthday) || !state.borrow().birthday.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.lbl_birthday"), true));
        let e = bound_entry(
            &state.borrow().birthday,
            t("contacts.ph_birthday"),
            "ct-edit-val",
            {
                let st = state.clone();
                move |v| st.borrow_mut().birthday = v
            },
        );
        e.set_hexpand(true);
        row.append(&e);
        form.append(&row);
    }

    if has_opt(FieldKind::LunarBirthday) || !state.borrow().lunar_birthday.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.field_lunar_birthday"), true));
        let e = bound_entry(
            &state.borrow().lunar_birthday,
            t("contacts.ph_birthday"),
            "ct-edit-val",
            {
                let st = state.clone();
                move |v| st.borrow_mut().lunar_birthday = v
            },
        );
        e.set_hexpand(true);
        row.append(&e);
        form.append(&row);
    }

    // ---- Código de verificación ----
    if has_opt(FieldKind::VerificationCode) || !state.borrow().verification_code.is_empty() {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        row.append(&spacer_action_slot());
        row.append(&right_label(t("contacts.field_verification_code"), true));
        let e = bound_entry(
            &state.borrow().verification_code,
            t("contacts.field_verification_code"),
            "ct-edit-val",
            {
                let st = state.clone();
                move |v| st.borrow_mut().verification_code = v
            },
        );
        e.set_hexpand(true);
        row.append(&e);
        form.append(&row);
    }

    // ---- Fechas extra ----
    let date_len = state.borrow().dates.len();
    for idx in 0..date_len {
        let cur_lbl = state.borrow().dates[idx].label.clone();
        let cur_val = state.borrow().dates[idx].value.clone();
        let row = make_labeled_select_row(
            &["aniversario", "otro"],
            &cur_lbl,
            &cur_val,
            t("contacts.ph_birthday"),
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
                move |v| {
                    if let Some(d) = st.borrow_mut().dates.get_mut(idx) {
                        d.value = v;
                    }
                }
            },
            Some({
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.dates.len() {
                        d.dates.remove(idx);
                    }
                    on_redraft(d);
                }
            }),
            None::<fn()>,
        );
        form.append(&row);
    }

    // ---- Relaciones ----
    let rel_len = state.borrow().relations.len();
    for idx in 0..rel_len {
        let cur_lbl = state.borrow().relations[idx].label.clone();
        let cur_val = state.borrow().relations[idx].value.clone();
        let row = make_labeled_select_row(
            &["pareja", "madre", "padre", "hermano/a", "amigo/a", "asistente", "jefe/a"],
            &cur_lbl,
            &cur_val,
            t("contacts.ph_name"),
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
                move |v| {
                    if let Some(r) = st.borrow_mut().relations.get_mut(idx) {
                        r.value = v;
                    }
                }
            },
            Some({
                let st = state.clone();
                let on_redraft = cb.on_draft_changed.clone();
                move || {
                    let mut d = st.borrow().clone();
                    if idx < d.relations.len() {
                        d.relations.remove(idx);
                    }
                    on_redraft(d);
                }
            }),
            None::<fn()>,
        );
        form.append(&row);
    }

    // ---- Mensajería instantánea ----
    let im_len = state.borrow().ims.len();
    for idx in 0..im_len {
        let cur = state.borrow().ims[idx].clone();
        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.append(&make_minus_btn({
            let st = state.clone();
            let on_redraft = cb.on_draft_changed.clone();
            move || {
                let mut d = st.borrow().clone();
                if idx < d.ims.len() {
                    d.ims.remove(idx);
                }
                on_redraft(d);
            }
        }));
        let lbl_idx = ADDR_LABELS.iter().position(|&l| l == cur.label).unwrap_or(0);
        let lbl_sel = Select::new(ADDR_LABELS, lbl_idx as u32);
        lbl_sel.widget().set_width_request(LABEL_COL_W);
        {
            let st = state.clone();
            lbl_sel.connect_changed(move |i| {
                if let (Some(item), Some(&lbl)) = (st.borrow_mut().ims.get_mut(idx), ADDR_LABELS.get(i as usize)) {
                    item.label = lbl.to_string();
                }
            });
        }
        row.append(lbl_sel.widget());

        let user_e = bound_entry(&cur.username, t("contacts.ph_username"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(item) = st.borrow_mut().ims.get_mut(idx) {
                    item.username = v;
                }
            }
        });
        user_e.set_hexpand(true);
        row.append(&user_e);

        let srv_idx = IM_SERVICES
            .iter()
            .position(|&s| s.eq_ignore_ascii_case(&cur.service))
            .unwrap_or(0);
        let srv_sel = Select::new(IM_SERVICES, srv_idx as u32);
        {
            let st = state.clone();
            srv_sel.connect_changed(move |i| {
                if let (Some(item), Some(&srv)) = (st.borrow_mut().ims.get_mut(idx), IM_SERVICES.get(i as usize)) {
                    item.service = srv.to_string();
                }
            });
        }
        row.append(srv_sel.widget());
        form.append(&row);
    }

    // ---- Perfiles sociales ----
    let soc_len = state.borrow().socials.len();
    for idx in 0..soc_len {
        let cur = state.borrow().socials[idx].clone();
        let row = GtkBox::new(Orientation::Horizontal, 6);
        row.append(&make_minus_btn({
            let st = state.clone();
            let on_redraft = cb.on_draft_changed.clone();
            move || {
                let mut d = st.borrow().clone();
                if idx < d.socials.len() {
                    d.socials.remove(idx);
                }
                on_redraft(d);
            }
        }));
        let srv_idx = SOCIAL_SERVICES
            .iter()
            .position(|&s| s.eq_ignore_ascii_case(&cur.service))
            .unwrap_or(0);
        let srv_sel = Select::new(SOCIAL_SERVICES, srv_idx as u32);
        srv_sel.widget().set_width_request(LABEL_COL_W);
        {
            let st = state.clone();
            srv_sel.connect_changed(move |i| {
                if let (Some(item), Some(&srv)) =
                    (st.borrow_mut().socials.get_mut(idx), SOCIAL_SERVICES.get(i as usize))
                {
                    item.service = srv.to_string();
                }
            });
        }
        row.append(srv_sel.widget());

        let user_e = bound_entry(&cur.username, "@usuario", "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(item) = st.borrow_mut().socials.get_mut(idx) {
                    item.username = v;
                }
            }
        });
        user_e.set_hexpand(true);
        row.append(&user_e);
        form.append(&row);
    }

    // ---- Direcciones postales ----
    let addr_len = state.borrow().addresses.len();
    for idx in 0..addr_len {
        let cur = state.borrow().addresses[idx].clone();
        let row = GtkBox::new(Orientation::Horizontal, 6);
        let minus = make_minus_btn({
            let st = state.clone();
            let on_redraft = cb.on_draft_changed.clone();
            move || {
                let mut d = st.borrow().clone();
                if idx < d.addresses.len() {
                    d.addresses.remove(idx);
                }
                on_redraft(d);
            }
        });
        minus.set_valign(Align::Start);
        minus.set_margin_top(4);
        row.append(&minus);

        let lbl_idx = ADDR_LABELS.iter().position(|&l| l == cur.label).unwrap_or(0);
        let lbl_sel = Select::new(ADDR_LABELS, lbl_idx as u32);
        lbl_sel.widget().set_width_request(LABEL_COL_W);
        lbl_sel.widget().set_valign(Align::Start);
        {
            let st = state.clone();
            lbl_sel.connect_changed(move |i| {
                if let (Some(a), Some(&lbl)) =
                    (st.borrow_mut().addresses.get_mut(idx), ADDR_LABELS.get(i as usize))
                {
                    a.label = lbl.to_string();
                }
            });
        }
        row.append(lbl_sel.widget());

        let col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(3)
            .hexpand(true)
            .build();
        col.append(&bound_entry(&cur.street, t("contacts.ph_street"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.street = v;
                }
            }
        }));
        let city_line = GtkBox::new(Orientation::Horizontal, 4);
        let cp = bound_entry(&cur.postal_code, t("contacts.ph_postal_code"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.postal_code = v;
                }
            }
        });
        cp.set_width_chars(7);
        let city = bound_entry(&cur.city, t("contacts.ph_city"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.city = v;
                }
            }
        });
        city.set_hexpand(true);
        let state_e = bound_entry(&cur.state, t("contacts.ph_state"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.state = v;
                }
            }
        });
        state_e.set_width_chars(10);
        city_line.append(&cp);
        city_line.append(&city);
        city_line.append(&state_e);
        col.append(&city_line);
        col.append(&bound_entry(&cur.country, t("contacts.ph_country"), "ct-edit-val", {
            let st = state.clone();
            move |v| {
                if let Some(a) = st.borrow_mut().addresses.get_mut(idx) {
                    a.country = v;
                }
            }
        }));
        row.append(&col);
        form.append(&row);
    }

    // ---- Notas ----
    let note_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(6)
        .build();
    note_row.append(&spacer_action_slot());
    let note_lbl = right_label(t("contacts.lbl_note"), true);
    note_lbl.set_valign(Align::Start);
    note_lbl.set_margin_top(6);
    note_row.append(&note_lbl);

    let tv = TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .hexpand(true)
        .height_request(76)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(8)
        .margin_end(8)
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
    let tv_wrap = malus_de_ui::field::wrap(&tv, None);
    note_row.append(&tv_wrap);
    form.append(&note_row);

    // ---- Color del póster ----
    let swatch_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(8)
        .build();
    swatch_row.append(&spacer_action_slot());
    swatch_row.append(&right_label(t("contacts.lbl_poster"), true));
    let dots = GtkBox::new(Orientation::Horizontal, 8);
    let current_pal = state.borrow().poster_palette;
    for (pidx, (_, top, _, bot)) in POSTER_PALETTES.iter().enumerate() {
        let dot = gtk4::DrawingArea::builder()
            .content_width(18)
            .content_height(18)
            .can_target(false)
            .build();
        let (t_c, b_c) = (*top, *bot);
        dot.set_draw_func(move |_, cr, w, h| {
            let r = f64::from(w.min(h)) * 0.5;
            cr.arc(f64::from(w) * 0.5, f64::from(h) * 0.5, r, 0.0, std::f64::consts::TAU);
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
    swatch_row.append(&dots);
    form.append(&swatch_row);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .hexpand(true)
        .child(&form)
        .build();
    root.append(&scroll);
    root
}

fn bound_entry(
    initial: &str,
    placeholder: &str,
    css: &str,
    on_change: impl Fn(String) + 'static,
) -> Entry {
    let e = Entry::builder()
        .text(initial)
        .placeholder_text(placeholder)
        .has_frame(false)
        .css_classes([css])
        .build();
    e.connect_changed(move |entry| on_change(entry.text().to_string()));
    e
}

fn right_label(text: &str, muted: bool) -> Label {
    Label::builder()
        .label(text)
        .xalign(1.0)
        .width_request(LABEL_COL_W)
        .css_classes([if muted {
            "ct-edit-label-muted"
        } else {
            "ct-edit-label"
        }])
        .build()
}

fn spacer_action_slot() -> GtkBox {
    GtkBox::builder().width_request(20).build()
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

fn make_plus_btn(on_click: impl Fn() + 'static) -> Button {
    let b = Button::builder()
        .label("+")
        .valign(Align::Center)
        .css_classes(["ct-plus-circle"])
        .build();
    b.set_focus_on_click(false);
    b.connect_clicked(move |_| on_click());
    b
}

#[allow(clippy::too_many_arguments)]
fn make_labeled_select_row(
    labels: &'static [&'static str],
    current_label: &str,
    current_value: &str,
    placeholder: &str,
    on_label: impl Fn(String) + 'static,
    on_value: impl Fn(String) + 'static,
    on_remove: Option<impl Fn() + 'static>,
    on_add: Option<impl Fn() + 'static>,
) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 6);
    if let Some(rm) = on_remove {
        row.append(&make_minus_btn(rm));
    } else {
        row.append(&spacer_action_slot());
    }

    let idx = labels
        .iter()
        .position(|&l| l.eq_ignore_ascii_case(current_label))
        .unwrap_or(0);
    let sel = Select::new(labels, idx as u32);
    sel.widget().set_width_request(LABEL_COL_W);
    sel.connect_changed(move |i| {
        if let Some(&l) = labels.get(i as usize) {
            on_label(l.to_string());
        }
    });
    row.append(sel.widget());

    let entry = bound_entry(current_value, placeholder, "ct-edit-val", on_value);
    entry.set_hexpand(true);
    row.append(&entry);

    if let Some(add) = on_add {
        row.append(&make_plus_btn(add));
    }
    row
}

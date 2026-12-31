//! Modales nativos animados (Configuración de 4 pestañas, Lista, Lista inteligente, Duplicados y Tarjeta separada).

use super::poster::{build_poster_view, PosterCallbacks};
use contacts_core::model::{
    new_id, Contact, ContactsAccount, ContactsBook, ContactsSettings, DuplicateGroup, FieldKind,
    ShortNameFormat, SmartField, SmartList, SmartOp, SmartRule,
};
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, Entry, Image, Label, ListBox,
    Orientation, PolicyType, ScrolledWindow, Stack, Window, WindowHandle,
};
use malus_de_common::i18n::{t, tf};
use malus_de_ui::checkbox;
use malus_de_ui::field;
use malus_de_ui::lights::{self, Lights};
use malus_de_ui::modal::{self, Scrim};
use malus_de_ui::select::Select;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone)]
pub struct ModalHost {
    pub window: ApplicationWindow,
    pub scrim: Scrim,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Accounts,
    Template,
    VCard,
}

const COUNTRIES: &[&str] = &[
    "México",
    "España",
    "Estados Unidos",
    "Argentina",
    "Chile",
    "Colombia",
    "Perú",
    "Uruguay",
    "Canadá",
    "Reino Unido",
    "Francia",
    "Alemania",
];

const FETCH_INTERVALS: &[&str] = &[
    "Automáticamente",
    "Cada 15 minutos",
    "Cada hora",
    "Manualmente",
];

const VCARD_ENCODINGS: &[&str] = &[
    "UTF-8",
    "Occidental (ISO-8859-1)",
    "Occidental (Mac OS Roman)",
];

fn make_modal_window(host: &ModalHost, title: &str, width: i32, height: i32) -> (Window, GtkBox) {
    let win = Window::builder()
        .transient_for(&host.window)
        .modal(true)
        .decorated(false)
        .title(title)
        .default_width(width)
        .default_height(height)
        .resizable(false)
        .css_classes(["ct-modal-window"])
        .build();
    if let Some(app) = host.window.application() {
        win.set_application(Some(&app));
    }

    let root = GtkBox::new(Orientation::Vertical, 0);
    let bar = GtkBox::builder()
        .spacing(8)
        .css_classes(["ct-modal-header"])
        .build();
    bar.append(&lights::traffic_lights(Lights::CloseWithDimmed));
    let ttl = Label::builder()
        .label(title)
        .hexpand(true)
        .halign(Align::Center)
        .valign(Align::Center)
        .margin_end(54)
        .css_classes(["heading", "ct-modal-title"])
        .build();
    bar.append(&ttl);
    root.append(&WindowHandle::builder().child(&bar).build());

    win.set_child(Some(&root));
    (win, root)
}

/// Ventana modal de Configuración con 4 pestañas: General, Cuentas, Plantilla y vCard.
pub fn show_settings_modal(
    host: &ModalHost,
    initial_tab: SettingsTab,
    settings: ContactsSettings,
    accounts: Vec<ContactsAccount>,
    on_apply: Rc<dyn Fn(ContactsSettings, Vec<ContactsAccount>)>,
) {
    let st = Rc::new(RefCell::new(settings));
    let accs = Rc::new(RefCell::new(accounts));
    let (win, root) = make_modal_window(host, t("contacts.prefs_title"), 540, 400);

    // Barra de pestañas con icono + etiqueta (General / Cuentas / Plantilla / vCard)
    let tab_bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::Center)
        .margin_bottom(10)
        .build();
    let stack = Stack::builder().hexpand(true).vexpand(true).build();

    let tabs_spec = [
        (SettingsTab::General, "general", "emblem-system-symbolic", t("contacts.prefs_general")),
        (SettingsTab::Accounts, "accounts", "mail-unread-symbolic", t("contacts.prefs_accounts")),
        (SettingsTab::Template, "template", "x-office-address-book-symbolic", t("contacts.prefs_template")),
        (SettingsTab::VCard, "vcard", "contact-new-symbolic", t("contacts.prefs_vcard")),
    ];

    let tab_btns: Rc<RefCell<Vec<(SettingsTab, Button)>>> = Rc::new(RefCell::new(Vec::new()));
    for (kind, name, icon, label) in tabs_spec {
        let col = GtkBox::new(Orientation::Vertical, 3);
        col.append(&Image::builder().icon_name(icon).pixel_size(20).build());
        col.append(&Label::builder().label(label).css_classes(["ct-prefs-tab-lbl"]).build());
        let btn = Button::builder()
            .child(&col)
            .css_classes(if kind == initial_tab {
                vec!["ct-prefs-tab", "active"]
            } else {
                vec!["ct-prefs-tab"]
            })
            .build();
        btn.set_focus_on_click(false);
        let stack_c = stack.clone();
        let all_btns = tab_btns.clone();
        let win_c = win.clone();
        let title_str = label.to_string();
        btn.connect_clicked(move |_| {
            stack_c.set_visible_child_name(name);
            win_c.set_title(Some(&title_str));
            for (k, b) in all_btns.borrow().iter() {
                if *k == kind {
                    b.add_css_class("active");
                } else {
                    b.remove_css_class("active");
                }
            }
        });
        tab_bar.append(&btn);
        tab_btns.borrow_mut().push((kind, btn));
    }
    root.append(&tab_bar);

    let emit = {
        let st = st.clone();
        let accs = accs.clone();
        let on_apply = on_apply.clone();
        Rc::new(move || on_apply(st.borrow().clone(), accs.borrow().clone()))
    };

    // ---- Pestaña 1: General ----
    let gen_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(28)
        .margin_end(28)
        .margin_top(6)
        .margin_bottom(18)
        .build();

    let name_row = GtkBox::new(Orientation::Horizontal, 12);
    name_row.append(&prefs_label(t("contacts.prefs_show_name")));
    let radios = GtkBox::new(Orientation::Vertical, 4);
    let r_before = CheckButton::with_label(t("contacts.prefs_before_last"));
    let r_after = CheckButton::with_label(t("contacts.prefs_after_last"));
    r_after.set_group(Some(&r_before));
    if st.borrow().show_first_before_last {
        r_before.set_active(true);
    } else {
        r_after.set_active(true);
    }
    {
        let st = st.clone();
        let emit = emit.clone();
        r_before.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().show_first_before_last = true;
                emit();
            }
        });
    }
    {
        let st = st.clone();
        let emit = emit.clone();
        r_after.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().show_first_before_last = false;
                emit();
            }
        });
    }
    radios.append(&r_before);
    radios.append(&r_after);
    name_row.append(&radios);
    gen_box.append(&name_row);

    let sort_row = GtkBox::new(Orientation::Horizontal, 12);
    sort_row.append(&prefs_label(t("contacts.prefs_sort_by")));
    let sort_opts = [t("contacts.ph_last_name"), t("contacts.ph_first_name")];
    let sort_sel = Select::wide(&sort_opts, if st.borrow().sort_by_last { 0 } else { 1 });
    {
        let st = st.clone();
        let emit = emit.clone();
        sort_sel.connect_changed(move |idx| {
            st.borrow_mut().sort_by_last = idx == 0;
            emit();
        });
    }
    sort_row.append(sort_sel.widget());
    gen_box.append(&sort_row);

    let short_row = GtkBox::new(Orientation::Horizontal, 12);
    short_row.append(&prefs_label(t("contacts.prefs_short_name")));
    let short_opts = [
        t("contacts.short_full"),
        t("contacts.short_first_last_init"),
        t("contacts.short_first_init_last"),
        t("contacts.short_first_only"),
        t("contacts.short_last_only"),
    ];
    let short_idx = ShortNameFormat::ALL
        .iter()
        .position(|&f| f == st.borrow().short_name_format)
        .unwrap_or(3) as u32;
    let short_sel = Select::wide(&short_opts, short_idx);
    {
        let st = st.clone();
        let emit = emit.clone();
        short_sel.connect_changed(move |idx| {
            if let Some(&fmt) = ShortNameFormat::ALL.get(idx as usize) {
                st.borrow_mut().short_name_format = fmt;
                emit();
            }
        });
    }
    short_row.append(short_sel.widget());
    gen_box.append(&short_row);

    let chk_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .margin_start(176)
        .build();
    let nick_chk = checkbox::new(t("contacts.prefs_prefer_nicknames"), st.borrow().prefer_nicknames);
    {
        let st = st.clone();
        let emit = emit.clone();
        nick_chk.connect_toggled(move |b| {
            st.borrow_mut().prefer_nicknames = b.is_active();
            emit();
        });
    }
    let sug_chk = checkbox::new(t("contacts.prefs_suggestions"), st.borrow().show_suggestions);
    {
        let st = st.clone();
        let emit = emit.clone();
        sug_chk.connect_toggled(move |b| {
            st.borrow_mut().show_suggestions = b.is_active();
            emit();
        });
    }
    chk_box.append(&nick_chk);
    chk_box.append(&sug_chk);
    gen_box.append(&chk_box);

    let country_row = GtkBox::new(Orientation::Horizontal, 12);
    country_row.append(&prefs_label(t("contacts.prefs_address_format")));
    let c_idx = COUNTRIES
        .iter()
        .position(|&c| c == st.borrow().address_country)
        .unwrap_or(0) as u32;
    let country_sel = Select::wide(COUNTRIES, c_idx);
    {
        let st = st.clone();
        let emit = emit.clone();
        country_sel.connect_changed(move |idx| {
            if let Some(&c) = COUNTRIES.get(idx as usize) {
                st.borrow_mut().address_country = c.to_string();
                emit();
            }
        });
    }
    country_row.append(country_sel.widget());
    gen_box.append(&country_row);

    let acc_row = GtkBox::new(Orientation::Horizontal, 12);
    acc_row.append(&prefs_label(t("contacts.prefs_default_account")));
    let acc_names: Vec<String> = accs.borrow().iter().map(|a| a.name.clone()).collect();
    let acc_refs: Vec<&str> = acc_names.iter().map(String::as_str).collect();
    let a_idx = accs
        .borrow()
        .iter()
        .position(|a| a.id == st.borrow().default_account)
        .unwrap_or(0) as u32;
    let acc_sel = Select::wide(&acc_refs, a_idx);
    {
        let st = st.clone();
        let accs = accs.clone();
        let emit = emit.clone();
        acc_sel.connect_changed(move |idx| {
            if let Some(a) = accs.borrow().get(idx as usize) {
                st.borrow_mut().default_account = a.id.clone();
                emit();
            }
        });
    }
    acc_row.append(acc_sel.widget());
    gen_box.append(&acc_row);

    stack.add_named(&gen_box, Some("general"));

    // ---- Pestaña 2: Cuentas ----
    let acc_pane = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(4)
        .margin_bottom(16)
        .build();

    let acc_left = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(168)
        .css_classes(["ct-prefs-card"])
        .build();
    let acc_list = ListBox::builder().vexpand(true).build();
    malus_de_ui::list::style(&acc_list);
    for a in accs.borrow().iter() {
        let r = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .margin_start(6)
            .margin_end(6)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        r.append(&Label::builder().label(&a.name).xalign(0.0).css_classes(["ct-row-name"]).build());
        r.append(&Label::builder().label(&a.kind).xalign(0.0).css_classes(["ct-row-sub"]).build());
        acc_list.append(&r);
    }
    if let Some(first) = acc_list.row_at_index(0) {
        acc_list.select_row(Some(&first));
    }
    acc_left.append(&acc_list);

    let sync_acc_btn = Button::builder()
        .label(t("contacts.menu_sync_accounts"))
        .margin_top(8)
        .css_classes(["ct-modal-btn"])
        .build();
    {
        let win_ref = host.window.downgrade();
        sync_acc_btn.connect_clicked(move |_| {
            if let Some(w) = win_ref.upgrade() {
                if let Some(app) = w.application() {
                    app.activate_action("sync-accounts", None);
                }
            }
        });
    }
    acc_left.append(&sync_acc_btn);

    let add_acc_btn = Button::builder()
        .label(t("contacts.prefs_open_internet_accounts"))
        .margin_top(6)
        .css_classes(["ct-modal-btn"])
        .build();
    add_acc_btn.connect_clicked(|_| {
        let _ = std::process::Command::new("malus-de-settings").spawn();
    });
    acc_left.append(&add_acc_btn);
    acc_pane.append(&acc_left);

    let acc_detail = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .css_classes(["ct-prefs-card"])
        .build();
    let render_acc_detail = {
        let acc_detail = acc_detail.clone();
        let accs = accs.clone();
        let emit = emit.clone();
        Rc::new(move |index: usize| {
            while let Some(c) = acc_detail.first_child() {
                acc_detail.remove(&c);
            }
            let Some(acc) = accs.borrow().get(index).cloned() else {
                return;
            };
            acc_detail.append(
                &Label::builder()
                    .label(t("contacts.prefs_account_info"))
                    .halign(Align::Center)
                    .css_classes(["ct-row-sub"])
                    .build(),
            );
            let en = checkbox::new(t("contacts.prefs_enable_account"), acc.enabled);
            {
                let accs = accs.clone();
                let emit = emit.clone();
                en.connect_toggled(move |b| {
                    if let Some(a) = accs.borrow_mut().get_mut(index) {
                        a.enabled = b.is_active();
                        emit();
                    }
                });
            }
            acc_detail.append(&en);

            let desc_row = GtkBox::new(Orientation::Horizontal, 8);
            desc_row.append(&Label::builder().label(t("contacts.prefs_description")).width_request(90).xalign(1.0).build());
            desc_row.append(&Label::builder().label(&acc.name).xalign(0.0).build());
            acc_detail.append(&desc_row);

            let usr_row = GtkBox::new(Orientation::Horizontal, 8);
            usr_row.append(&Label::builder().label(t("contacts.prefs_user")).width_request(90).xalign(1.0).build());
            usr_row.append(&Label::builder().label(&acc.username).xalign(0.0).build());
            acc_detail.append(&usr_row);

            let fetch_row = GtkBox::new(Orientation::Horizontal, 8);
            fetch_row.append(&Label::builder().label(t("contacts.prefs_fetch")).width_request(90).xalign(1.0).build());
            let f_idx = FETCH_INTERVALS
                .iter()
                .position(|&f| f == acc.fetch_interval)
                .unwrap_or(0) as u32;
            let f_sel = Select::wide(FETCH_INTERVALS, f_idx);
            {
                let accs = accs.clone();
                let emit = emit.clone();
                f_sel.connect_changed(move |i| {
                    if let (Some(a), Some(&v)) = (accs.borrow_mut().get_mut(index), FETCH_INTERVALS.get(i as usize)) {
                        a.fetch_interval = v.to_string();
                        emit();
                    }
                });
            }
            fetch_row.append(f_sel.widget());
            acc_detail.append(&fetch_row);
        })
    };
    render_acc_detail(0);
    {
        let render = render_acc_detail.clone();
        acc_list.connect_row_selected(move |_, row| {
            if let Some(r) = row {
                render(r.index().max(0) as usize);
            }
        });
    }
    acc_pane.append(&acc_detail);
    stack.add_named(&acc_pane, Some("accounts"));

    // ---- Pestaña 3: Plantilla ----
    let tpl_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_start(22)
        .margin_end(22)
        .margin_top(4)
        .margin_bottom(16)
        .build();

    let tpl_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["ct-prefs-card"])
        .build();

    let rebuild_tpl: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    {
        let tpl_list = tpl_list.clone();
        let st = st.clone();
        let emit = emit.clone();
        let slot = rebuild_tpl.clone();
        let f = Rc::new(move || {
            while let Some(c) = tpl_list.first_child() {
                tpl_list.remove(&c);
            }
            let fields = st.borrow().template_fields.clone();
            for field_kind in fields {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let minus = Button::builder()
                    .label("−")
                    .css_classes(["ct-minus-circle"])
                    .build();
                {
                    let st = st.clone();
                    let emit = emit.clone();
                    let slot_c = slot.clone();
                    minus.connect_clicked(move |_| {
                        st.borrow_mut().template_fields.retain(|f| *f != field_kind);
                        emit();
                        if let Some(ref cb) = *slot_c.borrow() {
                            cb();
                        }
                    });
                }
                row.append(&minus);
                row.append(
                    &Label::builder()
                        .label(t(field_kind.i18n_key()))
                        .xalign(0.0)
                        .hexpand(true)
                        .build(),
                );
                tpl_list.append(&row);
            }
        });
        f();
        *rebuild_tpl.borrow_mut() = Some(f);
    }

    let add_field_row = GtkBox::new(Orientation::Horizontal, 8);
    let menu_labels: Vec<String> = FieldKind::ALL_MENU
        .iter()
        .map(|k| t(k.i18n_key()).to_string())
        .collect();
    let menu_refs: Vec<&str> = menu_labels.iter().map(String::as_str).collect();
    let add_sel = Select::new(&menu_refs, 0);
    let add_btn = Button::builder()
        .label(t("contacts.prefs_add_field"))
        .css_classes(["ct-modal-btn"])
        .build();
    {
        let st = st.clone();
        let emit = emit.clone();
        let rebuild = rebuild_tpl.clone();
        let add_sel = add_sel.clone();
        add_btn.connect_clicked(move |_| {
            let idx = add_sel.selected() as usize;
            if let Some(&kind) = FieldKind::ALL_MENU.get(idx) {
                let mut s = st.borrow_mut();
                if !s.template_fields.contains(&kind) {
                    s.template_fields.push(kind);
                }
                drop(s);
                emit();
                if let Some(ref cb) = *rebuild.borrow() {
                    cb();
                }
            }
        });
    }
    add_field_row.append(add_sel.widget());
    add_field_row.append(&add_btn);
    tpl_pane.append(&add_field_row);

    let tpl_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&tpl_list)
        .build();
    tpl_pane.append(&tpl_scroll);
    stack.add_named(&tpl_pane, Some("template"));

    // ---- Pestaña 4: vCard ----
    let vc_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(28)
        .margin_end(28)
        .margin_top(10)
        .margin_bottom(18)
        .build();

    let fmt_row = GtkBox::new(Orientation::Horizontal, 12);
    fmt_row.append(&prefs_label(t("contacts.prefs_vcard_format")));
    let v_radios = GtkBox::new(Orientation::Vertical, 4);
    let r_v3 = CheckButton::with_label("3.0");
    let r_v21 = CheckButton::with_label("2.1");
    r_v21.set_group(Some(&r_v3));
    if st.borrow().vcard_version_3 {
        r_v3.set_active(true);
    } else {
        r_v21.set_active(true);
    }
    v_radios.append(&r_v3);
    v_radios.append(&r_v21);
    fmt_row.append(&v_radios);
    vc_pane.append(&fmt_row);

    let enc_row = GtkBox::new(Orientation::Horizontal, 12);
    enc_row.append(&prefs_label(t("contacts.prefs_vcard_encoding")));
    let e_idx = VCARD_ENCODINGS
        .iter()
        .position(|&e| e == st.borrow().vcard_21_encoding)
        .unwrap_or(0) as u32;
    let enc_sel = Select::wide(VCARD_ENCODINGS, e_idx);
    enc_sel.widget().set_sensitive(!st.borrow().vcard_version_3);
    {
        let st = st.clone();
        let emit = emit.clone();
        enc_sel.connect_changed(move |i| {
            if let Some(&enc) = VCARD_ENCODINGS.get(i as usize) {
                st.borrow_mut().vcard_21_encoding = enc.to_string();
                emit();
            }
        });
    }
    {
        let st = st.clone();
        let emit = emit.clone();
        let enc_w = enc_sel.widget().clone();
        r_v3.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().vcard_version_3 = true;
                enc_w.set_sensitive(false);
                emit();
            }
        });
    }
    {
        let st = st.clone();
        let emit = emit.clone();
        let enc_w = enc_sel.widget().clone();
        r_v21.connect_toggled(move |b| {
            if b.is_active() {
                st.borrow_mut().vcard_version_3 = false;
                enc_w.set_sensitive(true);
                emit();
            }
        });
    }
    enc_row.append(enc_sel.widget());
    vc_pane.append(&enc_row);

    let vc_chks = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_start(176)
        .build();
    let priv_me = checkbox::new(t("contacts.prefs_private_me"), st.borrow().private_me_card);
    {
        let st = st.clone();
        let emit = emit.clone();
        priv_me.connect_toggled(move |b| {
            st.borrow_mut().private_me_card = b.is_active();
            emit();
        });
    }
    let exp_notes = checkbox::new(t("contacts.prefs_export_notes"), st.borrow().export_notes_vcard);
    {
        let st = st.clone();
        let emit = emit.clone();
        exp_notes.connect_toggled(move |b| {
            st.borrow_mut().export_notes_vcard = b.is_active();
            emit();
        });
    }
    let exp_photos = checkbox::new(t("contacts.prefs_export_photos"), st.borrow().export_photos_vcard);
    {
        let st = st.clone();
        let emit = emit.clone();
        exp_photos.connect_toggled(move |b| {
            st.borrow_mut().export_photos_vcard = b.is_active();
            emit();
        });
    }
    vc_chks.append(&priv_me);
    vc_chks.append(&exp_notes);
    vc_chks.append(&exp_photos);
    vc_pane.append(&vc_chks);

    stack.add_named(&vc_pane, Some("vcard"));

    let init_name = match initial_tab {
        SettingsTab::General => "general",
        SettingsTab::Accounts => "accounts",
        SettingsTab::Template => "template",
        SettingsTab::VCard => "vcard",
    };
    stack.set_visible_child_name(init_name);
    root.append(&stack);

    modal::keys(&win, None);
    host.scrim.present(&win);
}

fn prefs_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(1.0)
        .width_request(164)
        .css_classes(["ct-prefs-lbl"])
        .build()
}

/// Modal simple para crear o renombrar una lista manual.
pub fn show_list_name_modal(
    host: &ModalHost,
    title: &str,
    initial_name: &str,
    on_confirm: Rc<dyn Fn(String)>,
) {
    let (win, root) = make_modal_window(host, title, 380, 160);
    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(6)
        .margin_bottom(18)
        .build();

    let row = GtkBox::new(Orientation::Horizontal, 10);
    row.append(&Label::builder().label(t("contacts.list_name_label")).build());
    let entry = Entry::builder()
        .text(initial_name)
        .placeholder_text(t("contacts.new_list_default"))
        .hexpand(true)
        .build();
    let wrapped = field::wrap(&entry, None);
    row.append(&wrapped);
    body.append(&row);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel = Button::builder()
        .label(t("common.cancel"))
        .css_classes(["ct-modal-btn"])
        .build();
    let ok = Button::builder()
        .label(t("common.ok"))
        .css_classes(["ct-modal-btn", "suggested"])
        .build();
    {
        let w = win.clone();
        cancel.connect_clicked(move |_| w.close());
    }
    {
        let w = win.clone();
        let entry_c = entry.clone();
        ok.connect_clicked(move |_| {
            let name = entry_c.text().trim().to_string();
            if !name.is_empty() {
                on_confirm(name);
            }
            w.close();
        });
    }
    footer.append(&cancel);
    footer.append(&ok);
    body.append(&footer);
    root.append(&body);

    modal::keys(&win, Some(&ok));
    host.scrim.present(&win);
    entry.grab_focus();
}

/// Modal para crear o editar una Lista Inteligente con reglas dinámicas.
pub fn show_smart_list_modal(
    host: &ModalHost,
    existing: Option<SmartList>,
    on_save: Rc<dyn Fn(SmartList)>,
) {
    let title = if existing.is_some() {
        t("contacts.edit_smart_list")
    } else {
        t("contacts.new_smart_list")
    };
    let initial = existing.unwrap_or_else(|| SmartList {
        id: new_id("sml"),
        name: t("contacts.new_smart_list_default").to_string(),
        match_all: true,
        rules: vec![SmartRule {
            field: SmartField::Company,
            op: SmartOp::Contains,
            value: String::new(),
        }],
    });
    let state = Rc::new(RefCell::new(initial));
    let (win, root) = make_modal_window(host, title, 560, 320);

    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(6)
        .margin_bottom(18)
        .build();

    let name_row = GtkBox::new(Orientation::Horizontal, 10);
    name_row.append(&Label::builder().label(t("contacts.list_name_label")).build());
    let name_e = Entry::builder()
        .text(&state.borrow().name)
        .hexpand(true)
        .build();
    {
        let st = state.clone();
        name_e.connect_changed(move |e| st.borrow_mut().name = e.text().to_string());
    }
    name_row.append(&field::wrap(&name_e, None));
    body.append(&name_row);

    let match_row = GtkBox::new(Orientation::Horizontal, 8);
    match_row.append(&Label::builder().label(t("contacts.smart_match_prefix")).build());
    let match_opts = [t("contacts.smart_match_all"), t("contacts.smart_match_any")];
    let match_sel = Select::new(&match_opts, if state.borrow().match_all { 0 } else { 1 });
    {
        let st = state.clone();
        match_sel.connect_changed(move |i| st.borrow_mut().match_all = i == 0);
    }
    match_row.append(match_sel.widget());
    match_row.append(&Label::builder().label(t("contacts.smart_match_suffix")).build());
    body.append(&match_row);

    let rules_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["ct-prefs-card"])
        .build();

    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    {
        let rules_box = rules_box.clone();
        let st = state.clone();
        let slot = rebuild.clone();
        let f = Rc::new(move || {
            while let Some(c) = rules_box.first_child() {
                rules_box.remove(&c);
            }
            let count = st.borrow().rules.len();
            let field_labels: Vec<String> = SmartField::ALL
                .iter()
                .map(|f| t(f.i18n_key()).to_string())
                .collect();
            let field_refs: Vec<&str> = field_labels.iter().map(String::as_str).collect();
            let op_labels: Vec<String> = SmartOp::ALL
                .iter()
                .map(|o| t(o.i18n_key()).to_string())
                .collect();
            let op_refs: Vec<&str> = op_labels.iter().map(String::as_str).collect();

            for idx in 0..count {
                let rule = st.borrow().rules[idx].clone();
                let row = GtkBox::new(Orientation::Horizontal, 6);
                let f_idx = SmartField::ALL
                    .iter()
                    .position(|&x| x == rule.field)
                    .unwrap_or(0) as u32;
                let f_sel = Select::new(&field_refs, f_idx);
                {
                    let st = st.clone();
                    f_sel.connect_changed(move |i| {
                        if let (Some(r), Some(&fld)) =
                            (st.borrow_mut().rules.get_mut(idx), SmartField::ALL.get(i as usize))
                        {
                            r.field = fld;
                        }
                    });
                }
                row.append(f_sel.widget());

                let o_idx = SmartOp::ALL
                    .iter()
                    .position(|&x| x == rule.op)
                    .unwrap_or(0) as u32;
                let o_sel = Select::new(&op_refs, o_idx);
                let val_e = Entry::builder()
                    .text(&rule.value)
                    .hexpand(true)
                    .sensitive(rule.op.needs_value())
                    .build();
                {
                    let st = st.clone();
                    let val_c = val_e.clone();
                    o_sel.connect_changed(move |i| {
                        if let (Some(r), Some(&op)) =
                            (st.borrow_mut().rules.get_mut(idx), SmartOp::ALL.get(i as usize))
                        {
                            r.op = op;
                            val_c.set_sensitive(op.needs_value());
                        }
                    });
                }
                {
                    let st = st.clone();
                    val_e.connect_changed(move |e| {
                        if let Some(r) = st.borrow_mut().rules.get_mut(idx) {
                            r.value = e.text().to_string();
                        }
                    });
                }
                row.append(o_sel.widget());
                row.append(&field::wrap(&val_e, None));

                if count > 1 {
                    let minus = Button::builder()
                        .label("−")
                        .css_classes(["ct-minus-circle"])
                        .build();
                    let st = st.clone();
                    let slot_c = slot.clone();
                    minus.connect_clicked(move |_| {
                        if st.borrow().rules.len() > 1 {
                            st.borrow_mut().rules.remove(idx);
                            if let Some(ref cb) = *slot_c.borrow() {
                                cb();
                            }
                        }
                    });
                    row.append(&minus);
                }

                let plus = Button::builder()
                    .label("+")
                    .css_classes(["ct-plus-circle"])
                    .build();
                {
                    let st = st.clone();
                    let slot_c = slot.clone();
                    plus.connect_clicked(move |_| {
                        st.borrow_mut().rules.push(SmartRule {
                            field: SmartField::AnyField,
                            op: SmartOp::Contains,
                            value: String::new(),
                        });
                        if let Some(ref cb) = *slot_c.borrow() {
                            cb();
                        }
                    });
                }
                row.append(&plus);
                rules_box.append(&row);
            }
        });
        f();
        *rebuild.borrow_mut() = Some(f);
    }

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&rules_box)
        .build();
    body.append(&scroll);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel = Button::builder()
        .label(t("common.cancel"))
        .css_classes(["ct-modal-btn"])
        .build();
    let ok = Button::builder()
        .label(t("common.ok"))
        .css_classes(["ct-modal-btn", "suggested"])
        .build();
    {
        let w = win.clone();
        cancel.connect_clicked(move |_| w.close());
    }
    {
        let w = win.clone();
        let st = state.clone();
        ok.connect_clicked(move |_| {
            let mut sl = st.borrow().clone();
            if sl.name.trim().is_empty() {
                sl.name = t("contacts.new_smart_list_default").to_string();
            }
            on_save(sl);
            w.close();
        });
    }
    footer.append(&cancel);
    footer.append(&ok);
    body.append(&footer);
    root.append(&body);

    modal::keys(&win, Some(&ok));
    host.scrim.present(&win);
}

/// Modal de «Buscar duplicados...» con vista previa de grupos y fusión en un clic.
pub fn show_duplicates_modal(
    host: &ModalHost,
    book: &ContactsBook,
    groups: Vec<DuplicateGroup>,
    on_merge_all: Rc<dyn Fn(Vec<DuplicateGroup>)>,
) {
    let (win, root) = make_modal_window(host, t("contacts.find_duplicates_title"), 440, 260);
    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_start(20)
        .margin_end(20)
        .margin_top(6)
        .margin_bottom(18)
        .build();

    if groups.is_empty() {
        body.append(
            &Label::builder()
                .label(t("contacts.no_duplicates"))
                .wrap(true)
                .xalign(0.0)
                .vexpand(true)
                .build(),
        );
        let ok = Button::builder()
            .label(t("common.ok"))
            .halign(Align::End)
            .css_classes(["ct-modal-btn", "suggested"])
            .build();
        let w = win.clone();
        ok.connect_clicked(move |_| w.close());
        body.append(&ok);
        root.append(&body);
        modal::keys(&win, Some(&ok));
        host.scrim.present(&win);
        return;
    }

    let summary = tf(
        "contacts.duplicates_found",
        &[("count", &groups.len().to_string())],
    );
    body.append(&Label::builder().label(&summary).wrap(true).xalign(0.0).build());

    let list_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["ct-prefs-card"])
        .build();
    for g in &groups {
        let names: Vec<String> = g
            .contact_ids
            .iter()
            .filter_map(|id| book.contact(id))
            .map(|c| c.display_name(&book.settings, t("contacts.unnamed")))
            .collect();
        let line = format!("• {} ({})", names.join(" / "), g.reason);
        list_box.append(&Label::builder().label(&line).xalign(0.0).wrap(true).build());
    }
    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&list_box)
        .build();
    body.append(&scroll);

    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::End)
        .build();
    let cancel = Button::builder()
        .label(t("common.cancel"))
        .css_classes(["ct-modal-btn"])
        .build();
    let merge = Button::builder()
        .label(t("contacts.merge_duplicates"))
        .css_classes(["ct-modal-btn", "suggested"])
        .build();
    {
        let w = win.clone();
        cancel.connect_clicked(move |_| w.close());
    }
    {
        let w = win.clone();
        merge.connect_clicked(move |_| {
            on_merge_all(groups.clone());
            w.close();
        });
    }
    footer.append(&cancel);
    footer.append(&merge);
    body.append(&footer);
    root.append(&body);

    modal::keys(&win, Some(&merge));
    host.scrim.present(&win);
}

/// Abre una tarjeta en una ventana independiente («Abrir en una ventana diferente»).
pub fn show_detached_card_window(
    parent: &ApplicationWindow,
    contact: &Contact,
    settings: &ContactsSettings,
    cb: PosterCallbacks,
) {
    let title = contact.display_name(settings, t("contacts.unnamed"));
    let win = Window::builder()
        .title(&title)
        .default_width(380)
        .default_height(560)
        .css_classes(["malus-contacts-window"])
        .build();
    if let Some(app) = parent.application() {
        win.set_application(Some(&app));
    }
    win.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

    let poster = build_poster_view(contact, settings, cb, false);
    // Semáforo en la cabecera canónica compartida con el resto de apps
    let lights_bar = lights::window_header(0);
    lights_bar.set_halign(Align::Start);
    lights_bar.set_valign(Align::Start);
    poster.add_overlay(&lights_bar);
    win.set_child(Some(&poster));
    modal::keys(&win, None);
    win.present();
}

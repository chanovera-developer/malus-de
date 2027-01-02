//! Modales nativos animados (Configuración de 4 pestañas, Lista, Lista inteligente, Duplicados y Tarjeta separada).

use super::avatar::{build_avatar, AvatarStyle};
use super::editor::{
    inline_menu_picker, make_chevron_glyph, PickerExtra, PickerLook, ADDRESS_LABELS, ADDR_LABELS, DATE_LABELS, EMAIL_LABELS,
    IM_SERVICES, PHONE_LABELS, RELATION_LABELS, SOCIAL_SERVICES, URL_LABELS,
};
use super::poster::{build_poster_view, PosterCallbacks};
use super::prefs_ui::{self, Resizer};
use contacts_core::countries::{layout_of, AddressPart, Country, COUNTRIES};
use contacts_core::model::{
    new_id, Contact, ContactsAccount, ContactsBook, ContactsSettings, DuplicateGroup, FieldKind,
    ShortNameFormat, SmartField, SmartList, SmartOp, SmartRule,
};
use gtk4::prelude::*;
use gtk4::{
    glib, Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, DrawingArea, Entry, Fixed, Grid, Image, Label,
    ListBox, Orientation, PolicyType, ScrolledWindow, Window, WindowHandle,
};
use malus_de_common::i18n::{current_language, t, tf, Language};
use malus_de_ui::checkbox;
use malus_de_ui::field;
use malus_de_ui::lights::{self, Lights};
use malus_de_ui::modal::{self, Scrim};
use malus_de_ui::select::{self, Select};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone)]
pub struct ModalHost {
    pub window: ApplicationWindow,
    pub scrim: Scrim,
    /// Avisa a la ventana de Configuración, si está abierta, de que han cambiado las cuentas.
    pub accounts_changed: Rc<RefCell<Option<Rc<dyn Fn(Vec<ContactsAccount>)>>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Accounts,
    Template,
    VCard,
}

/// Cada cuánto se obtienen los contactos: lo que se guarda y la clave de su nombre.
const FETCH_INTERVALS: &[(&str, &str)] = &[
    ("Automáticamente", "contacts.fetch_auto"),
    ("Cada minuto", "contacts.fetch_1"),
    ("Cada 5 minutos", "contacts.fetch_5"),
    ("Cada 15 minutos", "contacts.fetch_15"),
    ("Cada 30 minutos", "contacts.fetch_30"),
    ("Cada hora", "contacts.fetch_60"),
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

thread_local! {
    /// La ventana de Configuración abierta y cómo llevarla a otra sección.
    static OPEN_SETTINGS: RefCell<Option<(glib::WeakRef<Window>, Rc<dyn Fn(SettingsTab)>)>> = const { RefCell::new(None) };
}

/// Nombre de un país en el idioma de la interfaz.
fn country_name(c: &Country) -> &'static str {
    if current_language() == Language::En { c.en } else { c.es }
}

/// Los países por orden alfabético en el idioma de la interfaz.
fn countries_sorted() -> Vec<&'static Country> {
    let mut all: Vec<_> = COUNTRIES.iter().collect();
    if current_language() == Language::En {
        all.sort_by_key(|c| c.en);
    }
    all
}

/// Ventana de Configuración: General, Cuentas, Plantilla y vCard, cada una con su tamaño.
///
/// Es un modal de la ventana de Contactos. Al pasar de sección cambia de tamaño con la esquina
/// superior izquierda quieta y después el compositor la desliza al centro de su ventana
/// (`TransientResize`). `on_apply` recibe lo cambiado.
pub fn show_settings_window(
    host: &ModalHost,
    initial_tab: SettingsTab,
    settings: ContactsSettings,
    accounts: Vec<ContactsAccount>,
    on_apply: Rc<dyn Fn(ContactsSettings, Vec<ContactsAccount>)>,
) {
    let open = OPEN_SETTINGS.with_borrow(|o| o.as_ref().and_then(|(w, go)| Some((w.upgrade()?, go.clone()))));
    if let Some((win, go)) = open {
        go(initial_tab);
        win.present();
        return;
    }

    let st = Rc::new(RefCell::new(settings));
    let accs = Rc::new(RefCell::new(accounts));

    let win = Window::builder()
        .transient_for(&host.window)
        .modal(true)
        .destroy_with_parent(true)
        .decorated(false)
        .resizable(false)
        .css_classes(["ct-modal-window", "ct-prefs-window"])
        .build();
    if let Some(app) = host.window.application() {
        win.set_application(Some(&app));
    }
    let root = GtkBox::new(Orientation::Vertical, 0);
    let scrim = Scrim::new();
    let overlay = gtk4::Overlay::builder().child(&root).build();
    overlay.add_overlay(scrim.widget());
    win.set_child(Some(&overlay));
    prefs_ui::register_scrim(&win, &scrim);

    // Cabecera: semáforo y título, secciones y línea.
    let header = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .height_request(prefs_ui::HEADER_H)
        .css_classes(["ct-prefs-header"])
        .build();
    let title = Label::builder().css_classes(["ct-prefs-title"]).build();
    let title_bar = gtk4::CenterBox::builder().height_request(32).build();
    title_bar.set_center_widget(Some(&title));
    let lights_box = lights::traffic_lights(Lights::CloseWithDimmed);
    title_bar.set_start_widget(Some(&lights_box));
    header.append(&title_bar);
    let tab_bar = GtkBox::builder().halign(Align::Center).build();
    header.append(&tab_bar);
    root.append(&WindowHandle::builder().child(&header).build());
    let resizer = Resizer::new(&win, &title, &root);

    let tabs = [
        (SettingsTab::General, "general", t("contacts.prefs_general")),
        (SettingsTab::Accounts, "accounts", t("contacts.prefs_accounts")),
        (SettingsTab::Template, "template", t("contacts.prefs_template")),
        (SettingsTab::VCard, "vcard", t("contacts.prefs_vcard")),
    ];
    let tab_btns: Vec<(SettingsTab, Button)> = tabs
        .iter()
        .map(|&(kind, _, label)| {
            let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).valign(Align::Center).build();
            col.append(&prefs_ui::tab_icon(kind));
            col.append(&Label::builder().label(label).css_classes(["ct-prefs-tab-lbl"]).build());
            let btn = Button::builder().child(&col).css_classes(["ct-prefs-tab"]).build();
            btn.set_size_request(56, 49);
            btn.set_focus_on_click(false);
            tab_bar.append(&btn);
            (kind, btn)
        })
        .collect();
    let current = Cell::new(None::<SettingsTab>);
    let go: Rc<dyn Fn(SettingsTab)> = {
        let btns: Vec<_> = tab_btns.iter().map(|(k, b)| (*k, b.downgrade())).collect();
        let resizer = Rc::downgrade(&resizer);
        Rc::new(move |tab| {
            let before = current.replace(Some(tab));
            if before == Some(tab) {
                return;
            }
            for (kind, btn) in &btns {
                let Some(btn) = btn.upgrade() else { continue };
                if *kind == tab {
                    btn.add_css_class("active");
                } else {
                    btn.remove_css_class("active");
                }
            }
            let Some(resizer) = resizer.upgrade() else { return };
            if let Some(&(_, name, title)) = tabs.iter().find(|(k, ..)| *k == tab) {
                resizer.show(name, title, prefs_ui::window_size(tab), before.is_some());
            }
        })
    };
    for (kind, btn) in &tab_btns {
        let (kind, go) = (*kind, go.clone());
        btn.connect_clicked(move |_| go(kind));
    }

    let emit = {
        let st = st.clone();
        let accs = accs.clone();
        Rc::new(move || {
            let (settings, accounts) = (st.borrow().clone(), accs.borrow().clone());
            on_apply(settings, accounts);
        })
    };
    // Guarda un cambio de la configuración.
    macro_rules! on_change {
        ($arg:ident, $s:ident => $body:expr) => {{
            let st = st.clone();
            let emit = emit.clone();
            move |$arg| {
                {
                    let $s = &mut *st.borrow_mut();
                    $body;
                }
                emit();
            }
        }};
    }

    // ---- General ----
    let general = Fixed::new();
    const G_LABEL: i32 = 176;
    const G_X: i32 = 184;
    const G_W: i32 = 334;
    let label = |key: &str, y: f64| prefs_ui::place_label(&general, t(key), G_LABEL, y, "ct-prefs-lbl");

    label("contacts.prefs_show_name", 113.5);
    let before = CheckButton::with_label(t("contacts.prefs_before_last"));
    let after = CheckButton::with_label(t("contacts.prefs_after_last"));
    after.set_group(Some(&before));
    if st.borrow().show_first_before_last { &before } else { &after }.set_active(true);
    before.connect_toggled(on_change!(b, s => s.show_first_before_last = b.is_active()));
    prefs_ui::place(&general, &before, G_X, 113.5, 0);
    prefs_ui::place(&general, &after, G_X, 132.5, 0);

    label("contacts.prefs_sort_by", 165.5);
    let sort = Select::wide_hover(
        &[t("contacts.ph_last_name"), t("contacts.ph_first_name")],
        u32::from(!st.borrow().sort_by_last),
    );
    sort.connect_changed(on_change!(i, s => s.sort_by_last = i == 0));
    prefs_ui::place(&general, sort.widget(), G_X, 165.5, G_W);

    label("contacts.prefs_short_name", 204.5);
    let format = st.borrow().short_name_format;
    let short = Select::wide_hover(
        &[
            t("contacts.short_full"),
            t("contacts.short_first_last_init"),
            t("contacts.short_first_init_last"),
            t("contacts.short_first_only"),
            t("contacts.short_last_only"),
        ],
        ShortNameFormat::ALL.iter().position(|&f| f == format).unwrap_or(3) as u32,
    );
    short.connect_changed(on_change!(i, s => if let Some(&f) = ShortNameFormat::ALL.get(i as usize) {
        s.short_name_format = f;
    }));
    prefs_ui::place(&general, short.widget(), G_X, 204.5, G_W);

    let nicknames = checkbox::small(t("contacts.prefs_prefer_nicknames"), st.borrow().prefer_nicknames);
    nicknames.connect_toggled(on_change!(b, s => s.prefer_nicknames = b.is_active()));
    prefs_ui::place(&general, &nicknames, G_X, 239.5, 0);
    let suggestions = checkbox::small(t("contacts.prefs_suggestions"), st.borrow().show_suggestions);
    suggestions.connect_toggled(on_change!(b, s => s.show_suggestions = b.is_active()));
    prefs_ui::place(&general, &suggestions, G_X, 270.5, 0);

    // La plantilla muestra las direcciones con este formato: se rehace al cambiarlo.
    let rebuild_tpl: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    label("contacts.prefs_address_format", 305.5);
    let countries = Rc::new(countries_sorted());
    let country_names: Vec<&str> = countries.iter().map(|c| country_name(c)).collect();
    let chosen = countries.iter().position(|c| c.es == st.borrow().address_country).unwrap_or(0) as u32;
    let country = Select::wide_hover(&country_names, chosen);
    {
        let save = on_change!(name, s => s.address_country = name);
        let rebuild = rebuild_tpl.clone();
        let countries = countries.clone();
        country.connect_changed(move |i| {
            let Some(c) = countries.get(i as usize) else { return };
            save(c.es.to_string());
            let rebuild = rebuild.borrow().clone();
            if let Some(rebuild) = rebuild {
                rebuild();
            }
        });
    }
    prefs_ui::place(&general, country.widget(), G_X, 305.5, G_W);

    label("contacts.prefs_default_account", 344.5);
    let default_account = Select::wide_hover(&[], 0);
    {
        let accs = accs.clone();
        default_account.connect_changed(on_change!(i, s => if let Some(a) = accs.borrow().get(i as usize) {
            s.default_account = a.id.clone();
        }));
    }
    prefs_ui::place(&general, default_account.widget(), G_X, 344.5, G_W);
    prefs_ui::place_help(&general, t("contacts.help_general"), 543, 344.5);
    resizer.add("general", &general);

    // ---- Cuentas ----
    const ACC_SIDEBAR_W: i32 = 176;
    const ACC_CARD_X: f64 = 192.0;
    const ACC_CARD_W: i32 = 322;
    let pane = Fixed::new();
    let y0 = f64::from(prefs_ui::HEADER_H);
    let list = ListBox::builder().css_classes(["ct-acc-list"]).build();
    let list_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    // Barra lateral de borde a borde, desde la línea de la cabecera hasta el pie de la ventana.
    let sidebar = GtkBox::builder().orientation(Orientation::Vertical).css_classes(["ct-acc-sidebar"]).build();
    sidebar.set_size_request(ACC_SIDEBAR_W, prefs_ui::window_size(SettingsTab::Accounts).1 - prefs_ui::HEADER_H);
    sidebar.append(&list_scroll);
    pane.put(&sidebar, 0.0, 0.0);

    let tools = GtkBox::builder().spacing(2).css_classes(["ct-acc-tools"]).build();
    sidebar.append(&tools);
    let visited_settings = Rc::new(Cell::new(false));
    {
        // De vuelta de Ajustes, busca las cuentas que se hayan agregado o quitado.
        let visited = visited_settings.clone();
        let app = host.window.application();
        win.connect_is_active_notify(move |w| {
            if w.is_active() && visited.take() {
                if let Some(app) = &app {
                    app.activate_action("discover-accounts", None);
                }
            }
        });
    }
    let tool = |icon: &str, tip: &str| {
        let image = Image::builder().icon_name(icon).pixel_size(14).build();
        let b = Button::builder().child(&image).tooltip_text(tip).css_classes(["ct-acc-tool"]).build();
        b.set_focus_on_click(false);
        // Las cuentas las guarda Ajustes, para todo el sistema: se agregan y se quitan ahí.
        let visited = visited_settings.clone();
        b.connect_clicked(move |_| {
            visited.set(true);
            if let Err(err) = std::process::Command::new("malus-de-settings").args(["--panel", "accounts"]).spawn() {
                tracing::warn!("No se pudo abrir Cuentas de Internet: {err}");
            }
        });
        tools.append(&b);
        b
    };
    tool("list-add-symbolic", t("contacts.account_add_tip"));
    let remove = tool("list-remove-symbolic", t("contacts.account_remove_tip"));

    let card = GtkBox::builder().css_classes(["ct-acc-card"]).build();
    card.set_size_request(ACC_CARD_W, 308);
    pane.put(&card, ACC_CARD_X, 125.0 - y0);
    let badge = Label::builder().label(t("contacts.prefs_account_info")).css_classes(["ct-acc-badge"]).build();
    let badge_row = GtkBox::builder().build();
    badge_row.set_size_request(ACC_CARD_W, 20);
    badge.set_hexpand(true);
    badge.set_halign(Align::Center);
    badge_row.append(&badge);
    pane.put(&badge_row, ACC_CARD_X, 115.0 - y0);

    const A_LABEL: i32 = 302;
    const A_X: i32 = 310;
    let enabled = checkbox::small(t("contacts.prefs_enable_account"), false);
    prefs_ui::small_text(&enabled);
    prefs_ui::place(&pane, &enabled, A_X, 170.0, 0);
    prefs_ui::place_label(&pane, t("contacts.prefs_description"), A_LABEL, 191.5, "ct-acc-text");
    prefs_ui::place_label(&pane, t("contacts.prefs_user"), A_LABEL, 213.5, "ct-acc-text");
    prefs_ui::place_label(&pane, t("contacts.prefs_fetch"), A_LABEL, 268.0, "ct-acc-text");
    let value = |y: f64| {
        let l = Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .css_classes(["ct-acc-text"])
            .build();
        prefs_ui::place(&pane, &l, A_X, y, 198);
        l
    };
    let description = value(191.5);
    let user = value(213.5);
    let fetch_names: Vec<&str> = FETCH_INTERVALS.iter().map(|(_, key)| t(key)).collect();
    let fetch = Select::wide_hover(&fetch_names, 0).with_separator_before(1);
    prefs_ui::small_text(fetch.widget());
    prefs_ui::place(&pane, fetch.widget(), A_X, 268.0, 192);
    prefs_ui::place_help(&pane, t("contacts.help_accounts"), 507, 450.0);
    resizer.add("accounts", &pane);

    // La cuenta elegida, por su identificador: la lista puede cambiar con la ventana abierta.
    let chosen = Rc::new(RefCell::new(String::new()));
    let filling = Rc::new(Cell::new(false));
    let show_account: Rc<dyn Fn()> = {
        let (accs, chosen, filling) = (accs.clone(), chosen.clone(), filling.clone());
        let (enabled, fetch) = (enabled.clone(), fetch.clone());
        Rc::new(move || {
            let Some(acc) = accs.borrow().iter().find(|a| a.id == *chosen.borrow()).cloned() else { return };
            filling.set(true);
            enabled.set_active(acc.enabled);
            filling.set(false);
            description.set_label(&acc.name);
            user.set_label(&acc.username);
            fetch.set_selected_silent(
                FETCH_INTERVALS.iter().position(|(v, _)| *v == acc.fetch_interval).unwrap_or(0) as u32,
            );
            // La de este equipo no se descarga de ningún sitio ni se puede quitar.
            let online = acc.id != "local";
            fetch.set_sensitive(online);
            remove.set_sensitive(online);
        })
    };
    let change_account = {
        let (accs, chosen, emit) = (accs.clone(), chosen.clone(), emit.clone());
        Rc::new(move |f: &dyn Fn(&mut ContactsAccount)| {
            if let Some(a) = accs.borrow_mut().iter_mut().find(|a| a.id == *chosen.borrow()) {
                f(a);
            }
            emit();
        })
    };
    {
        let (change, filling) = (change_account.clone(), filling.clone());
        enabled.connect_toggled(move |b| {
            if !filling.get() {
                let on = b.is_active();
                change(&|a| a.enabled = on);
            }
        });
    }
    fetch.connect_changed(move |i| {
        if let Some((name, _)) = FETCH_INTERVALS.get(i as usize) {
            change_account(&|a| a.fetch_interval = (*name).to_string());
        }
    });
    {
        let (chosen, show, filling) = (chosen.clone(), show_account.clone(), filling.clone());
        list.connect_row_selected(move |_, row| {
            if let Some(row) = row.filter(|_| !filling.get()) {
                *chosen.borrow_mut() = row.widget_name().to_string();
                show();
            }
        });
    }
    // Rehace lo que depende de la lista de cuentas; vale también si llegan nuevas de Ajustes.
    let fill_accounts: Rc<dyn Fn()> = {
        let (accs, st) = (accs.clone(), st.clone());
        Rc::new(move || {
            filling.set(true);
            while let Some(row) = list.row_at_index(0) {
                list.remove(&row);
            }
            let all = accs.borrow().clone();
            if !all.iter().any(|a| a.id == *chosen.borrow()) {
                *chosen.borrow_mut() = all.first().map(|a| a.id.clone()).unwrap_or_default();
            }
            for a in &all {
                let row = account_row(a);
                list.append(&row);
                if a.id == *chosen.borrow() {
                    list.select_row(Some(&row));
                }
            }
            filling.set(false);
            let default = all.iter().position(|a| a.id == st.borrow().default_account).unwrap_or(0);
            default_account.set_items(all.iter().map(|a| a.name.clone()).collect(), default as u32);
            show_account();
        })
    };
    fill_accounts();
    {
        let accs = accs.clone();
        *host.accounts_changed.borrow_mut() = Some(Rc::new(move |new| {
            if *accs.borrow() != new {
                *accs.borrow_mut() = new;
                fill_accounts();
            }
        }));
    }

    // ---- Pestaña 3: Plantilla (fiel a macOS Contactos) ----
    let tpl_pane = GtkBox::new(Orientation::Vertical, 0);

    let tpl_card_body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(20)
        .margin_bottom(16)
        .margin_start(21)
        .margin_end(16)
        .build();

    {
        let tpl_card_body = tpl_card_body.clone();
        let st = st.clone();
        let emit = emit.clone();
        let slot = rebuild_tpl.clone();
        let resizer = Rc::downgrade(&resizer);
        let f = Rc::new(move || {
            while let Some(c) = tpl_card_body.first_child() {
                tpl_card_body.remove(&c);
            }
            let snap = st.borrow().clone();

            // Cabecera de la tarjeta de plantilla: avatar silueta + Nombre Apellidos / Empresa
            // Una sola rejilla para cabecera y campos: el avatar y las etiquetas comparten borde
            // derecho, y el nombre y los valores comparten borde izquierdo.
            let grid = Grid::builder().column_spacing(9).row_spacing(5).build();
            let avatar = build_avatar(&Contact::default(), 64, AvatarStyle::Template);
            avatar.set_halign(Align::End);
            avatar.set_valign(Align::Start);
            avatar.set_margin_bottom(24);
            grid.attach(&avatar, 0, 0, 2, 1);

            let name_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .valign(Align::Center)
                .margin_bottom(24)
                .hexpand(true)
                .build();

            let mut name_parts: Vec<&str> = Vec::new();
            if snap.template_fields.contains(&FieldKind::Prefix) {
                name_parts.push("Título");
            }
            name_parts.push("Nombre");
            if snap.template_fields.contains(&FieldKind::MiddleName) {
                name_parts.push("Segundo nombre");
            }
            name_parts.push("Apellidos");
            if snap.template_fields.contains(&FieldKind::Suffix) {
                name_parts.push("Sufijo");
            }
            name_col.append(
                &Label::builder()
                    .label(name_parts.join("  "))
                    .xalign(0.0)
                    .css_classes(["ct-tpl-name-placeholder"])
                    .build(),
            );

            // Campos extra de cabecera añadidos desde «Agregar campo»
            for (idx, &kind) in snap.template_fields.iter().enumerate() {
                if matches!(
                    kind,
                    FieldKind::PhoneticName | FieldKind::Nickname | FieldKind::MaidenName
                ) {
                    let extra_row = GtkBox::new(Orientation::Horizontal, 6);
                    let minus = tpl_round_button(false);
                    {
                        let st = st.clone();
                        let emit = emit.clone();
                        let slot_c = slot.clone();
                        minus.connect_clicked(move |_| {
                            st.borrow_mut().remove_template_field_at(idx);
                            emit();
                            if let Some(ref cb) = *slot_c.borrow() {
                                cb();
                            }
                        });
                    }
                    extra_row.append(&minus);
                    extra_row.append(
                        &Label::builder()
                            .label(t(kind.i18n_key()))
                            .xalign(0.0)
                            .css_classes(["ct-tpl-sub-placeholder"])
                            .build(),
                    );
                    name_col.append(&extra_row);
                }
            }

            let mut org_parts: Vec<&str> = vec!["Empresa"];
            if snap.template_fields.contains(&FieldKind::Department) {
                org_parts.push("Departamento");
            }
            if snap.template_fields.contains(&FieldKind::JobTitle) {
                org_parts.push("Cargo");
            }
            name_col.append(
                &Label::builder()
                    .label(org_parts.join("  "))
                    .xalign(0.0)
                    .css_classes(["ct-tpl-sub-placeholder"])
                    .build(),
            );
            if snap.template_fields.contains(&FieldKind::PhoneticCompany) {
                name_col.append(
                    &Label::builder()
                        .label(t("contacts.field_phonetic_company"))
                        .xalign(0.0)
                        .css_classes(["ct-tpl-sub-placeholder"])
                        .build(),
                );
            }

            // Fila de chips de borrado rápido para campos de nombre/empresa integrados en línea
            let inline_header_extras: Vec<(usize, FieldKind)> = snap
                .template_fields
                .iter()
                .enumerate()
                .filter(|(_, k)| {
                    matches!(
                        k,
                        FieldKind::Prefix
                            | FieldKind::MiddleName
                            | FieldKind::Suffix
                            | FieldKind::JobTitle
                            | FieldKind::Department
                            | FieldKind::PhoneticCompany
                    )
                })
                .map(|(i, k)| (i, *k))
                .collect();
            for (idx, kind) in inline_header_extras {
                let extra_row = GtkBox::new(Orientation::Horizontal, 6);
                let minus = tpl_round_button(false);
                {
                    let st = st.clone();
                    let emit = emit.clone();
                    let slot_c = slot.clone();
                    minus.connect_clicked(move |_| {
                        st.borrow_mut().remove_template_field_at(idx);
                        emit();
                        if let Some(ref cb) = *slot_c.borrow() {
                            cb();
                        }
                    });
                }
                extra_row.append(&minus);
                extra_row.append(
                    &Label::builder()
                        .label(t(kind.i18n_key()))
                        .xalign(0.0)
                        .css_classes(["ct-tpl-sub-placeholder"])
                        .build(),
                );
                name_col.append(&extra_row);
            }

            grid.attach(&name_col, 2, 0, 1, 1);

            // Filas de campos del cuerpo en las 3 columnas: [−/+] | [etiqueta] | [placeholder]
            let mut row_i = 1i32;

            for (idx, &field_kind) in snap.template_fields.iter().enumerate() {
                if field_kind.is_header_field() {
                    continue;
                }

                // Columna 0: botón rojo − y (solo en campos repetibles) botón verde +
                let btns = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(7)
                    .halign(Align::Start)
                    .height_request(TPL_LINE)
                    .valign(if field_kind == FieldKind::Address {
                        Align::Start
                    } else {
                        Align::Center
                    })
                    .width_request(36)
                    .build();

                let minus = tpl_round_button(false);
                {
                    let st = st.clone();
                    let emit = emit.clone();
                    let slot_c = slot.clone();
                    minus.connect_clicked(move |_| {
                        st.borrow_mut().remove_template_field_at(idx);
                        emit();
                        if let Some(ref cb) = *slot_c.borrow() {
                            cb();
                        }
                    });
                }
                btns.append(&minus);

                if field_kind.is_repeatable() {
                    let plus = tpl_round_button(true);
                    {
                        let st = st.clone();
                        let emit = emit.clone();
                        let slot_c = slot.clone();
                        plus.connect_clicked(move |_| {
                            st.borrow_mut().insert_template_field_after(idx, field_kind);
                            emit();
                            if let Some(ref cb) = *slot_c.borrow() {
                                cb();
                            }
                        });
                    }
                    btns.append(&plus);
                }
                grid.attach(&btns, 0, row_i, 1, 1);

                // Columna 1: selector azul de etiqueta o etiqueta atenuada alineada a la derecha
                let label_opts: Option<&'static [&'static str]> = match field_kind {
                    FieldKind::Phone => Some(PHONE_LABELS),
                    FieldKind::Email => Some(EMAIL_LABELS),
                    FieldKind::Url => Some(URL_LABELS),
                    FieldKind::Address => Some(ADDRESS_LABELS),
                    FieldKind::InstantMessage => Some(ADDR_LABELS),
                    FieldKind::Date => Some(DATE_LABELS),
                    FieldKind::Relation => Some(RELATION_LABELS),
                    FieldKind::Twitter | FieldKind::SocialProfile => Some(ADDR_LABELS),
                    _ => None,
                };

                let label_cell = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .height_request(TPL_LINE)
                    .valign(if field_kind == FieldKind::Address {
                        Align::Start
                    } else {
                        Align::Center
                    })
                    .width_request(117)
                    // Sin esto, el `hexpand` de su contenido ensancharía la columna entera.
                    .hexpand(false)
                    .build();

                if let Some(opts) = label_opts {
                    let cur_lbl = snap.template_label_at(idx);
                    let st_c = st.clone();
                    let emit_c = emit.clone();
                    let picker = inline_menu_picker(
                        &cur_lbl,
                        opts,
                        None,
                        true,
                        PickerLook::BlueLabel,
                        (field_kind == FieldKind::Address).then(|| {
                            let (st, emit, slot) = (st.clone(), emit.clone(), slot.clone());
                            address_format_menu(st, idx, Rc::new(move || {
                                emit();
                                let rebuild = slot.borrow().clone();
                                if let Some(rebuild) = rebuild {
                                    rebuild();
                                }
                            }))
                        }),
                        move |chosen| {
                            st_c.borrow_mut().set_template_label_at(idx, chosen);
                            emit_c();
                        },
                    );
                    picker.set_hexpand(true);
                    label_cell.append(&picker);
                } else {
                    let muted_lbl = match field_kind {
                        FieldKind::Pronouns => "pronombres",
                        FieldKind::Birthday => "cumpleaños",
                        FieldKind::LunarBirthday => "cumpleaños lunar",
                        FieldKind::Ringtone => "tono de llamada",
                        FieldKind::TextTone => "tono de texto",
                        FieldKind::VerificationCode => "verificación",
                        _ => t(field_kind.i18n_key()),
                    };
                    label_cell.append(
                        &Label::builder()
                            .label(muted_lbl)
                            .xalign(1.0)
                            .hexpand(true)
                            .css_classes(["ct-tpl-muted-lbl"])
                            .build(),
                    );
                }
                grid.attach(&label_cell, 1, row_i, 1, 1);

                // Columna 2: vista previa del valor placeholder (y selector de servicio en MI)
                let val_cell = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(6)
                    .halign(Align::Start)
                    .valign(Align::Center)
                    .hexpand(true)
                    .build();

                match field_kind {
                    FieldKind::Address => {
                        let addr_col = GtkBox::new(Orientation::Vertical, 0);
                        for line in layout_of(snap.template_country_at(idx)).lines() {
                            let names: Vec<&str> = line.iter().map(|&part| address_part_name(part)).collect();
                            addr_col.append(
                                &Label::builder()
                                    .label(names.join("   "))
                                    .xalign(0.0)
                                    .height_request(TPL_LINE)
                                    .css_classes(["ct-tpl-placeholder"])
                                    .build(),
                            );
                        }
                        val_cell.append(&addr_col);
                    }
                    FieldKind::InstantMessage | FieldKind::SocialProfile | FieldKind::Twitter => {
                        val_cell.append(
                            &Label::builder()
                                .label("Nombre de usuario")
                                .xalign(0.0)
                                .css_classes(["ct-tpl-placeholder"])
                                .build(),
                        );
                        let svc_opts = if field_kind == FieldKind::InstantMessage {
                            IM_SERVICES
                        } else {
                            SOCIAL_SERVICES
                        };
                        let cur_svc = snap.template_service_at(idx);
                        let st_c = st.clone();
                        let emit_c = emit.clone();
                        let svc_picker = inline_menu_picker(
                            &cur_svc,
                            svc_opts,
                            None,
                            false,
                            PickerLook::Value,
                            None,
                            move |chosen| {
                                st_c.borrow_mut().set_template_service_at(idx, chosen);
                                emit_c();
                            },
                        );
                        val_cell.append(&svc_picker);
                    }
                    _ => {
                        let ph = match field_kind {
                            FieldKind::Phone => "Teléfono",
                            FieldKind::Email => "Correo",
                            FieldKind::Pronouns => "Seleccionar pronombres",
                            FieldKind::Url => "URL",
                            FieldKind::Birthday | FieldKind::LunarBirthday | FieldKind::Date => {
                                "día/mes/año"
                            }
                            FieldKind::Relation => "Nombre",
                            FieldKind::Ringtone => "Reflejo",
                            FieldKind::TextTone => "Nota",
                            FieldKind::VerificationCode => "Código de verificación",
                            _ => t(field_kind.i18n_key()),
                        };
                        val_cell.append(
                            &Label::builder()
                                .label(ph)
                                .xalign(0.0)
                                .css_classes(["ct-tpl-placeholder"])
                                .build(),
                        );
                    }
                }
                grid.attach(&val_cell, 2, row_i, 1, 1);
                row_i += 1;
            }

            tpl_card_body.append(&grid);
            if let Some(resizer) = resizer.upgrade() {
                resizer.refit("template");
            }
        });
        f();
        *rebuild_tpl.borrow_mut() = Some(f);
    }

    // Botón desplegable «Agregar campo ⌄» arriba a la izquierda (igual que macOS Contactos)
    let add_lbl = Label::builder()
        .label(t("contacts.prefs_add_field"))
        .xalign(0.0)
        .build();
    let add_chev = make_chevron_glyph(true);
    let add_inner = GtkBox::new(Orientation::Horizontal, 6);
    add_inner.append(&add_lbl);
    add_inner.append(&add_chev);
    let add_menu_btn = Button::builder()
        .child(&add_inner)
        .halign(Align::Start)
        .css_classes(["ct-tpl-add-btn"])
        .build();
    add_menu_btn.set_focus_on_click(false);
    {
        let st = st.clone();
        let emit = emit.clone();
        let rebuild = rebuild_tpl.clone();
        add_menu_btn.connect_clicked(move |anchor| {
            let menu = select::Menu::new(false);
            let active_fields = st.borrow().template_fields.clone();

            let top_group: &[(FieldKind, &str)] = &[
                (FieldKind::PhoneticName, "Nombre/Apellidos (fonética)"),
                (FieldKind::Prefix, "Título"),
                (FieldKind::MiddleName, "Segundo nombre"),
                (FieldKind::Suffix, "Sufijo"),
                (FieldKind::Nickname, "Apodo"),
                (FieldKind::PhoneticCompany, "Empresa (fonética)"),
                (FieldKind::JobTitle, "Cargo"),
                (FieldKind::Department, "Departamento"),
            ];
            let bottom_group: &[(FieldKind, &str)] = &[
                (FieldKind::MaidenName, "Nombre de soltera"),
                (FieldKind::Phone, "Teléfono"),
                (FieldKind::Email, "Correo electrónico"),
                (FieldKind::Pronouns, "Pronombre"),
                (FieldKind::Url, "Dirección URL"),
                (FieldKind::Birthday, "Cumpleaños"),
                (FieldKind::LunarBirthday, "Cumpleaños lunar"),
                (FieldKind::Date, "Fechas"),
                (FieldKind::Relation, "Relaciones"),
                (FieldKind::InstantMessage, "Mensajería instantánea"),
                (FieldKind::Twitter, "Twitter"),
                (FieldKind::SocialProfile, "Perfil"),
                (FieldKind::Address, "Dirección"),
            ];

            for &(kind, label) in top_group {
                let present = active_fields.contains(&kind);
                let st_c = st.clone();
                let emit_c = emit.clone();
                let reb_c = rebuild.clone();
                let row = menu.append_option(label, None, present, move || {
                    st_c.borrow_mut().add_template_field(kind);
                    emit_c();
                    if let Some(ref cb) = *reb_c.borrow() {
                        cb();
                    }
                });
                if present {
                    row.set_sensitive(false);
                }
            }
            menu.append_separator();
            for &(kind, label) in bottom_group {
                let present = active_fields.contains(&kind);
                let st_c = st.clone();
                let emit_c = emit.clone();
                let reb_c = rebuild.clone();
                let row = menu.append_option(label, None, present, move || {
                    st_c.borrow_mut().add_template_field(kind);
                    emit_c();
                    if let Some(ref cb) = *reb_c.borrow() {
                        cb();
                    }
                });
                if present {
                    row.set_sensitive(false);
                }
            }
            menu.popup_left(anchor);
        });
    }
    add_lbl.set_hexpand(true);
    // Encima y debajo de la ficha: «Agregar campo» y la ayuda.
    const TPL_TOP: i32 = 39;
    const TPL_BOTTOM: i32 = 41;
    let above = Fixed::new();
    above.set_size_request(-1, TPL_TOP);
    prefs_ui::place(&above, &add_menu_btn, 8, 108.0, 140);
    tpl_pane.append(&above);
    let tpl_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .vexpand(true)
        .margin_start(10)
        .margin_end(10)
        .css_classes(["ct-tpl-card"])
        .child(&tpl_card_body)
        .build();
    tpl_pane.append(&tpl_scroll);
    let below = Fixed::new();
    below.set_size_request(-1, TPL_BOTTOM);
    prefs_ui::place_help(&below, t("contacts.help_template"), 504, f64::from(prefs_ui::HEADER_H) + 18.0);
    tpl_pane.append(&below);
    {
        // La ventana mide lo que la ficha: solo se desplaza si no cabe en la pantalla.
        let host_win = host.window.clone();
        resizer.fit("template", move || {
            let (w, min_h) = prefs_ui::window_size(SettingsTab::Template);
            let (_, card_h, _, _) = tpl_card_body.measure(Orientation::Vertical, w - 20);
            let want = prefs_ui::HEADER_H + TPL_TOP + card_h + TPL_BOTTOM;
            let screen = host_win
                .surface()
                .and_then(|s| s.display().monitor_at_surface(&s))
                .map_or(i32::MAX, |m| m.geometry().height() - SCREEN_MARGIN);
            tpl_scroll.set_vscrollbar_policy(if want > screen { PolicyType::Automatic } else { PolicyType::External });
            (w, want.min(screen).max(min_h))
        });
    }
    resizer.add("template", &tpl_pane);

    // ---- vCard ----
    let vcard = Fixed::new();
    const V_LABEL: i32 = 149;
    const V_X: i32 = 157;
    prefs_ui::place_label(&vcard, t("contacts.prefs_vcard_format"), V_LABEL, 115.0, "ct-prefs-lbl");
    let v3 = CheckButton::with_label("3.0");
    let v21 = CheckButton::with_label("2.1");
    v21.set_group(Some(&v3));
    if st.borrow().vcard_version_3 { &v3 } else { &v21 }.set_active(true);
    prefs_ui::place(&vcard, &v3, V_X, 115.0, 0);
    prefs_ui::place(&vcard, &v21, V_X, 134.0, 0);

    prefs_ui::place_label(&vcard, t("contacts.prefs_vcard_encoding"), V_LABEL, 160.0, "ct-prefs-lbl");
    let encoding = Select::wide_hover(
        VCARD_ENCODINGS,
        VCARD_ENCODINGS.iter().position(|&e| e == st.borrow().vcard_21_encoding).unwrap_or(0) as u32,
    );
    encoding.set_sensitive(!st.borrow().vcard_version_3);
    encoding.connect_changed(on_change!(i, s => if let Some(&e) = VCARD_ENCODINGS.get(i as usize) {
        s.vcard_21_encoding = e.to_string();
    }));
    prefs_ui::place(&vcard, encoding.widget(), V_X, 160.0, 270);
    {
        let save = on_change!(on, s => s.vcard_version_3 = on);
        let encoding = encoding.widget().clone();
        v3.connect_toggled(move |b| {
            encoding.set_sensitive(!b.is_active());
            save(b.is_active());
        });
    }

    let private_me = checkbox::small(t("contacts.prefs_private_me"), st.borrow().private_me_card);
    private_me.connect_toggled(on_change!(b, s => s.private_me_card = b.is_active()));
    prefs_ui::place(&vcard, &private_me, V_X, 198.0, 0);
    let notes = checkbox::small(t("contacts.prefs_export_notes"), st.borrow().export_notes_vcard);
    notes.connect_toggled(on_change!(b, s => s.export_notes_vcard = b.is_active()));
    prefs_ui::place(&vcard, &notes, V_X, 222.0, 0);
    let photos = checkbox::small(t("contacts.prefs_export_photos"), st.borrow().export_photos_vcard);
    photos.connect_toggled(on_change!(b, s => s.export_photos_vcard = b.is_active()));
    prefs_ui::place(&vcard, &photos, V_X, 246.0, 0);
    prefs_ui::place_help(&vcard, t("contacts.help_vcard"), 517, 242.0);
    resizer.add("vcard", &vcard);

    go(initial_tab);
    OPEN_SETTINGS.with_borrow_mut(|o| *o = Some((win.downgrade(), go)));
    // El que anima tiene la ventana y la ventana a él: al cerrarse se sueltan. `destroy` no vale
    // para esto, porque solo llega cuando ya nadie la tiene.
    let resizer = RefCell::new(Some(resizer));
    let slot = host.accounts_changed.clone();
    win.connect_unrealize(move |_| {
        resizer.borrow_mut().take();
        slot.borrow_mut().take();
        OPEN_SETTINGS.with_borrow_mut(Option::take);
    });
    modal::keys(&win, None);
    host.scrim.present(&win);
    gtk4::prelude::GtkWindowExt::set_focus(&win, None::<&gtk4::Widget>);
}

/// Fila de la lista de Cuentas: icono, nombre y tipo.
fn account_row(a: &ContactsAccount) -> gtk4::ListBoxRow {
    let logo = match a.kind.as_str() {
        "Google" => "goa-account-google",
        "Microsoft 365" => "goa-account-ms365",
        "Microsoft Exchange" => "goa-account-exchange",
        "Nextcloud CardDAV" => "goa-account-owncloud",
        _ => "",
    };
    let themed = !logo.is_empty()
        && gtk4::gdk::Display::default().is_some_and(|d| gtk4::IconTheme::for_display(&d).has_icon(logo));
    let icon: gtk4::Widget = if themed {
        Image::builder().icon_name(logo).pixel_size(24).build().upcast()
    } else {
        let (symbol, top, bottom) = match a.id.as_str() {
            "local" => ("computer-symbolic", (0.56, 0.57, 0.60), (0.43, 0.44, 0.48)),
            _ => ("weather-overcast-symbolic", (0.24, 0.72, 0.98), (0.10, 0.54, 0.88)),
        };
        malus_de_ui::badge::badge(24, symbol, 14, 7.0, top, bottom).upcast()
    };
    icon.set_valign(Align::Center);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).valign(Align::Center).build();
    for (text, css) in [(&a.name, "ct-acc-name"), (&a.kind, "ct-acc-kind")] {
        texts.append(
            &Label::builder()
                .label(text)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes([css])
                .build(),
        );
    }
    let content = GtkBox::builder().spacing(8).margin_start(7).margin_end(7).build();
    content.append(&icon);
    content.append(&texts);
    let row = gtk4::ListBoxRow::builder().child(&content).height_request(40).build();
    row.set_widget_name(&a.id);
    row
}

/// Lo que se deja libre de la pantalla (barra, Dock y aire) cuando la plantilla es muy larga.
const SCREEN_MARGIN: i32 = 130;

/// Alto de una línea de la ficha de plantilla.
const TPL_LINE: i32 = 20;

/// Botón redondo de la plantilla: rojo con «−» o verde con «+», con el signo dibujado en Cairo
/// para que quede centrado y fino con cualquier tipografía.
fn tpl_round_button(plus: bool) -> Button {
    let glyph = DrawingArea::builder()
        .content_width(13)
        .content_height(13)
        .can_target(false)
        .build();
    glyph.set_draw_func(move |_, cr, w, h| {
        let (cx, cy) = (f64::from(w) * 0.5, f64::from(h) * 0.5);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(1.2);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.move_to(cx - 2.9, cy);
        cr.line_to(cx + 2.9, cy);
        if plus {
            cr.move_to(cx, cy - 2.9);
            cr.line_to(cx, cy + 2.9);
        }
        let _ = cr.stroke();
    });
    let btn = Button::builder()
        .child(&glyph)
        .valign(Align::Center)
        .css_classes([if plus { "ct-plus-circle" } else { "ct-minus-circle" }])
        .build();
    btn.set_focus_on_click(false);
    btn
}

/// Nombre de un campo de la dirección, el mismo que lleva vacío en el editor.
pub(super) fn address_part_name(part: AddressPart) -> &'static str {
    t(match part {
        AddressPart::Street => "contacts.ph_street",
        AddressPart::PostalCode => "contacts.ph_postal_code",
        AddressPart::City => "contacts.ph_city",
        AddressPart::State => "contacts.ph_state",
        AddressPart::Country => "contacts.ph_country",
    })
}

/// Submenú «Cambiar formato de la dirección» de la fila `idx` de la plantilla.
fn address_format_menu(st: Rc<RefCell<ContactsSettings>>, idx: usize, done: Rc<dyn Fn()>) -> PickerExtra {
    Rc::new(move |menu| {
        let (st, done) = (st.clone(), done.clone());
        menu.append_submenu(t("contacts.change_address_format"), move |sub| {
            let now = st.borrow().template_country_at(idx).to_string();
            for c in countries_sorted() {
                let (st, done) = (st.clone(), done.clone());
                sub.append_option(country_name(c), None, c.es == now, move || {
                    st.borrow_mut().set_template_country_at(idx, c.es.to_string());
                    // `done` rehace la ficha y con ella el botón del que cuelga el menú: después
                    // de que el menú, al cerrarse, se haya soltado de él.
                    let done = done.clone();
                    glib::idle_add_local_once(move || done());
                });
            }
        });
    })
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

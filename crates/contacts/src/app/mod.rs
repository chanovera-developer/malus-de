//! Ventana principal y controlador de Contactos (`dev.malus.Contacts`).

mod avatar;
mod editor;
mod glass_fx;
mod menu;
mod modals;
mod poster;
mod prefs_ui;

use self::avatar::{build_avatar, encode_image_file, AvatarStyle};
use self::editor::{build_editor_view, prepare_draft, EditorCallbacks};
use self::menu::{MenuExport, MenuState};
use self::modals::{
    show_detached_card_window, show_duplicates_modal, show_list_name_modal, show_settings_window,
    show_smart_list_modal, ModalHost, SettingsTab,
};
use self::poster::{build_poster_view, PosterCallbacks};

use contacts_core::model::{
    now_unix, Contact, ContactList, ContactsAccount, ContactsBook, FieldKind, SidebarFilter,
    UndoStack,
};
use contacts_core::{store, sync, vcard};
use gtk4::gdk;
use gtk4::gio::SimpleAction;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, GestureClick, Image,
    Label, ListBox, ListBoxRow, Orientation, Overlay, PolicyType, Revealer,
    RevealerTransitionType, ScrolledWindow, SearchEntry, Separator, WindowHandle,
};
use libadwaita as adw;
use malus_de_common::config::DisplaysConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_ui::about::{self, About};
use malus_de_ui::bubble::Bubble;
use malus_de_ui::fixed_width::FixedWidthLayout;
use malus_de_ui::frosted_header::{FrostedHeaderKind, FrostedHeaderOverlay};
use malus_de_ui::glass::{self, GlassPill};
use malus_de_ui::lights;
use malus_de_ui::modal::Scrim;
use malus_de_ui::paint;
use malus_de_ui::shape;
use malus_de_ui::toast::Toast;
use malus_de_ui::tokens::{concentric_radius, Rgba};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const APP_ID: &str = "dev.malus.Contacts";
const CONTACTS_LOGO_SVG: &str = include_str!("../../../../data/icons/contacts-logo.svg");
const SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
const LIST_WIDTH: i32 = 312;
const SIDE_HEADER_H: i32 = lights::HEADER_HEIGHT;
const LIST_HEADER_H: i32 = lights::HEADER_HEIGHT + 44;

/// Estado central en memoria de la sesión de Contactos.
struct AppState {
    book: ContactsBook,
    undo: UndoStack,
    filter: SidebarFilter,
    query: String,
    selected_id: Option<String>,
    editing: bool,
    draft: Option<Contact>,
    extra_edit_fields: Vec<FieldKind>,
}

impl AppState {
    fn selected_contact(&self) -> Option<&Contact> {
        self.selected_id
            .as_deref()
            .and_then(|id| self.book.contact(id))
    }

    fn visible_ids(&self) -> Vec<String> {
        self.book
            .visible_contacts(&self.filter, &self.query)
            .into_iter()
            .map(|c| c.id.clone())
            .collect()
    }
}

#[derive(Clone)]
struct AppCtx {
    app: Application,
    window: ApplicationWindow,
    host: ModalHost,
    toast: Toast,
    menu: Rc<MenuExport>,
    state: Rc<RefCell<AppState>>,
    sidebar_rev: Revealer,
    collapsed_controls: GtkBox,
    sidebar_list: ListBox,
    contacts_list: ListBox,
    search_entry: SearchEntry,
    detail_box: GtkBox,
    suppress_list_select: Rc<Cell<bool>>,
    suppress_side_select: Rc<Cell<bool>>,
    syncing: Rc<Cell<bool>>,
    /// Cuándo se sincronizó cada cuenta por última vez, en segundos Unix.
    last_sync: Rc<RefCell<HashMap<String, u64>>>,
}

pub fn run() -> gtk4::glib::ExitCode {
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        if let Err(err) = adw::init() {
            tracing::warn!("libadwaita init aviso: {err:?}");
        }
        // ColorScheme::Default sigue en vivo los cambios Claro/Oscuro del sistema.
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::Default);
        install_css(app);
    });
    app.connect_activate(|app| {
        if let Some(win) = app.active_window() {
            win.present();
            return;
        }
        build_main_window(app);
    });
    app.run()
}

thread_local! {
    static ACCENT_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static GLASS_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static APPEARANCE_MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> = const { RefCell::new(None) };
}

fn apply_contacts_appearance(app: &Application) {
    let accent_css =
        malus_de_common::config::accent_color_css(malus_de_common::config::load_accent_color_index());
    ACCENT_PROVIDER.with(|cell| {
        if let Some(p) = cell.borrow().as_ref() {
            p.load_from_string(&accent_css);
        }
    });

    let scale = malus_de_common::config::current_liquid_glass_scale();
    let side_a = malus_de_common::config::sidebar_glass_alpha(scale);
    let side_tint = malus_de_common::config::sidebar_tint_background_image_css(
        malus_de_common::config::load_tint_windows_with_wallpaper(),
    );
    let content_tint = malus_de_common::config::content_pane_tint_background_image_css(
        malus_de_common::config::load_tint_content_pane(),
    );
    let glass_css = format!(
        ".ct-sidebar {{ background-color: alpha(@window_bg_color, {side_a:.3}); background-image: {side_tint}; }}\n\
         .ct-list-pane, .ct-editor-pane {{ background-image: {content_tint}; }}"
    );
    GLASS_PROVIDER.with(|cell| {
        if let Some(p) = cell.borrow().as_ref() {
            p.load_from_string(&glass_css);
        }
    });

    paint::accent_changed();
    fn redraw_tree(w: &gtk4::Widget) {
        w.queue_draw();
        let mut child = w.first_child();
        while let Some(c) = child {
            redraw_tree(&c);
            child = c.next_sibling();
        }
    }
    for win in app.windows() {
        glass::redraw_pills_in(win.upcast_ref());
        redraw_tree(win.upcast_ref());
    }
}

fn install_css(app: &Application) {
    malus_de_ui::sidebar_window::install_css();
    let provider = CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    let glass_provider = CssProvider::new();
    let accent_provider = CssProvider::new();

    if let Some(display) = gdk::Display::default() {
        malus_de_ui::sidebar_style::install_sidebar_size_sync(&display);
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &glass_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 3,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &accent_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 4,
        );
    }

    ACCENT_PROVIDER.with(|cell| *cell.borrow_mut() = Some(accent_provider));
    GLASS_PROVIDER.with(|cell| *cell.borrow_mut() = Some(glass_provider));
    apply_contacts_appearance(app);

    // Reaccionar al cambio de tema Claro/Oscuro del sistema
    let app_dark = app.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| {
        apply_contacts_appearance(&app_dark);
    });

    // Vigilar cambios en appearance-settings.toml (color de énfasis, transparencia y tintado)
    let cfg_file = gtk4::gio::File::for_path(malus_de_common::config::appearance_settings_path());
    if let Ok(monitor) = cfg_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        let app_mon = app.clone();
        monitor.connect_changed(move |_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_contacts_appearance(&app_mon);
        });
        APPEARANCE_MONITOR.with(|cell| *cell.borrow_mut() = Some(monitor));
    }
}

fn build_main_window(app: &Application) {
    let book = store::load();
    let show_sidebar = book.settings.show_sidebar;
    let first_id = book
        .visible_contacts(&SidebarFilter::All, "")
        .first()
        .map(|c| c.id.clone());

    let state = Rc::new(RefCell::new(AppState {
        book,
        undo: UndoStack::default(),
        filter: SidebarFilter::All,
        query: String::new(),
        selected_id: first_id,
        editing: false,
        draft: None,
        extra_edit_fields: Vec::new(),
    }));

    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("contacts.app_name"))
        .default_width(980)
        .default_height(620)
        .width_request(700)
        .height_request(440)
        .css_classes(["malus-sidebar-window", "malus-contacts-window"])
        .build();
    window.set_titlebar(Some(&GtkBox::builder().visible(false).build()));

    let scrim = Scrim::new();
    let toast = Toast::new();
    let host = ModalHost {
        window: window.clone(),
        scrim: scrim.clone(),
        accounts_changed: Rc::default(),
    };
    prefs_ui::register_scrim(&window, &scrim);
    let menu = Rc::new(MenuExport::start(app, MenuState::default()));

    // ---- Columna 1: Barra lateral de cuentas y listas (cristal esmerilado con distorsión) ----
    let side_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .vexpand(true)
        .css_classes(["macos-sidebar", "malus-sw-sidebar", "ct-sidebar"])
        .build();
    side_box.set_overflow(gtk4::Overflow::Hidden);
    side_box.set_layout_manager(Some(FixedWidthLayout::new(SIDEBAR_WIDTH)));

    let side_head = lights::window_header(8);
    side_head.append(&GtkBox::builder().hexpand(true).build());
    let side_toggle_btn = make_sidebar_toggle_button();
    let side_pill = GlassPill::new_box();
    side_pill.set_valign(Align::Center);
    side_pill.append(&side_toggle_btn);
    side_head.append(&side_pill);

    let sidebar_list = ListBox::builder()
        .css_classes(["ct-side-list"])
        .selection_mode(gtk4::SelectionMode::Single)
        .margin_top(SIDE_HEADER_H)
        .build();
    let side_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&sidebar_list)
        .build();
    let side_frosted = FrostedHeaderOverlay::new(
        &side_scroll,
        &WindowHandle::builder().child(&side_head).build(),
        24.0,
        4.0,
        FrostedHeaderKind::GlassSidebar,
    );
    side_frosted.set_vexpand(true);
    side_box.append(&side_frosted);

    let sidebar_rev = Revealer::builder()
        .hexpand(false)
        .transition_type(RevealerTransitionType::SlideRight)
        .transition_duration(220)
        .reveal_child(show_sidebar)
        .visible(show_sidebar)
        .child(&side_box)
        .build();
    sidebar_rev.connect_child_revealed_notify(|r| {
        if !r.is_child_revealed() && !r.reveals_child() {
            r.set_visible(false);
        }
    });

    // ---- Columna 2: Lista de contactos con cabecera esmerilada flotante sobre las fichas ----
    let list_pane = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(false)
        .vexpand(true)
        .css_classes(["ct-list-pane"])
        .build();
    list_pane.set_layout_manager(Some(FixedWidthLayout::new(LIST_WIDTH)));

    let collapsed_controls = GtkBox::builder()
        .spacing(8)
        .visible(!show_sidebar)
        .build();
    collapsed_controls.append(&lights::header_controls());
    let collapsed_toggle_btn = make_sidebar_toggle_button();
    let collapsed_pill = GlassPill::new_box();
    collapsed_pill.set_valign(Align::Center);
    collapsed_pill.append(&collapsed_toggle_btn);
    collapsed_controls.append(&collapsed_pill);

    let add_btn = Button::builder()
        .child(&Image::builder().icon_name("list-add-symbolic").pixel_size(15).build())
        .tooltip_text(t("contacts.add_menu_tip"))
        .has_frame(false)
        .valign(Align::Center)
        .css_classes(["ct-tool-btn"])
        .build();
    add_btn.set_focus_on_click(false);
    let add_pill = GlassPill::new_box();
    add_pill.set_valign(Align::Center);
    add_pill.append(&add_btn);

    let list_head_row = lights::header_bar(8);
    list_head_row.append(&collapsed_controls);
    list_head_row.append(&GtkBox::builder().hexpand(true).build());
    list_head_row.append(&add_pill);

    let search_entry = SearchEntry::builder()
        .placeholder_text(t("common.search"))
        .hexpand(true)
        .css_classes(["ct-search", "mui-glass-input"])
        .build();
    let search_pill = GlassPill::new_box();
    search_pill.set_hexpand(true);
    search_pill.set_height_request(34);
    search_pill.append(&search_entry);

    let search_wrap = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["ct-list-search-row"])
        .build();
    search_wrap.append(&search_pill);

    let list_header_block = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["ct-list-header-block"])
        .build();
    list_header_block.append(&WindowHandle::builder().child(&list_head_row).build());
    list_header_block.append(&search_wrap);

    let contacts_list = ListBox::builder()
        .css_classes(["ct-contacts-list"])
        .selection_mode(gtk4::SelectionMode::Single)
        .margin_top(LIST_HEADER_H)
        .build();
    let list_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .child(&contacts_list)
        .build();

    let list_frosted = FrostedHeaderOverlay::new(
        &list_scroll,
        &list_header_block,
        26.0,
        8.0,
        FrostedHeaderKind::Content,
    );
    list_frosted.set_vexpand(true);
    list_pane.append(&list_frosted);

    // ---- Columna 3: Tarjeta de contacto (Póster / Edición) ----
    let detail_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .build();

    let hbox = GtkBox::new(Orientation::Horizontal, 0);
    hbox.append(&sidebar_rev);
    hbox.append(&list_pane);
    hbox.append(&detail_box);

    let root_overlay = Overlay::builder().child(&hbox).build();
    root_overlay.add_overlay(scrim.widget());
    root_overlay.add_overlay(toast.widget());
    window.set_child(Some(&root_overlay));

    let ctx = AppCtx {
        app: app.clone(),
        window: window.clone(),
        host,
        toast,
        menu,
        state,
        sidebar_rev,
        collapsed_controls,
        sidebar_list,
        contacts_list,
        search_entry,
        detail_box,
        suppress_list_select: Rc::new(Cell::new(false)),
        suppress_side_select: Rc::new(Cell::new(false)),
        syncing: Rc::new(Cell::new(false)),
        last_sync: Rc::default(),
    };

    // Botón `+` despliega el menú de Nuevo contacto / Nueva lista / Agregar campo a tarjeta
    {
        let c = ctx.clone();
        add_btn.connect_clicked(move |btn| open_add_popover(&c, btn));
    }

    // Búsqueda en vivo
    {
        let c = ctx.clone();
        ctx.search_entry.connect_search_changed(move |entry| {
            c.state.borrow_mut().query = entry.text().to_string();
            refresh_contacts_list(&c);
            refresh_detail(&c);
        });
    }

    // Selección en lista de contactos
    {
        let c = ctx.clone();
        ctx.contacts_list.connect_row_selected(move |_, row| {
            if c.suppress_list_select.get() {
                return;
            }
            let Some(row) = row else { return };
            let id = row.widget_name().to_string();
            if id.is_empty() || id.starts_with("sec:") {
                return;
            }
            commit_draft_if_editing(&c);
            {
                let mut st = c.state.borrow_mut();
                st.selected_id = Some(id);
                st.editing = false;
                st.draft = None;
                st.extra_edit_fields.clear();
            }
            refresh_detail(&c);
            sync_menu(&c);
        });
    }

    // Doble clic en contacto -> entrar a Editar
    {
        let c = ctx.clone();
        let dbl = GestureClick::new();
        dbl.set_button(1);
        dbl.connect_pressed(move |_, n_press, _, _| {
            if n_press == 2 && !c.state.borrow().editing {
                start_editing(&c, None);
            }
        });
        ctx.contacts_list.add_controller(dbl);
    }

    // Selección en barra lateral de listas
    {
        let c = ctx.clone();
        ctx.sidebar_list.connect_row_selected(move |_, row| {
            if c.suppress_side_select.get() {
                return;
            }
            let Some(row) = row else { return };
            let tag = row.widget_name().to_string();
            let new_filter = if tag == "all" {
                SidebarFilter::All
            } else if tag == "other_known" {
                SidebarFilter::OtherKnown
            } else if let Some(acc) = tag.strip_prefix("acc:") {
                SidebarFilter::Account(acc.to_string())
            } else if let Some(lid) = tag.strip_prefix("lst:") {
                SidebarFilter::List(lid.to_string())
            } else if let Some(sid) = tag.strip_prefix("sml:") {
                SidebarFilter::SmartList(sid.to_string())
            } else if tag == "last_import" {
                SidebarFilter::LastImport
            } else {
                return;
            };
            commit_draft_if_editing(&c);
            {
                let mut st = c.state.borrow_mut();
                st.filter = new_filter;
                st.editing = false;
                st.draft = None;
            }
            refresh_contacts_list(&c);
            refresh_detail(&c);
            sync_menu(&c);
        });
    }

    register_actions(&ctx);
    register_shortcuts(&ctx);

    refresh_all(&ctx);
    window.present();
    trigger_accounts_sync(&ctx, SyncMode::Startup);

    // Mientras la ventana exista, cada cuenta se vuelve a obtener con el intervalo elegido.
    let c = ctx.clone();
    gtk4::glib::timeout_add_seconds_local(SYNC_CHECK_SECS, move || {
        if !c.window.is_realized() {
            return gtk4::glib::ControlFlow::Break;
        }
        trigger_accounts_sync(&c, SyncMode::Due);
        gtk4::glib::ControlFlow::Continue
    });
}

/// Cada cuánto se mira si a alguna cuenta le toca sincronizarse.
const SYNC_CHECK_SECS: u32 = 15;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncMode {
    /// Al abrir: todas las cuentas activas; avisa solo si falla.
    Startup,
    /// La pide el usuario: todas las activas, y dice cómo ha ido.
    Asked,
    /// De fondo: las activas a las que les toca por su intervalo, sin avisos.
    Due,
    /// De fondo, para encontrar las cuentas agregadas o quitadas en Ajustes.
    Discover,
}

fn trigger_accounts_sync(ctx: &AppCtx, mode: SyncMode) {
    let now = now_unix();
    let skip: HashSet<String> = {
        let st = ctx.state.borrow();
        // De fondo, nunca a mitad de una edición: espera a que termine.
        if mode == SyncMode::Due && st.editing {
            return;
        }
        let last = ctx.last_sync.borrow();
        let wanted = |a: &ContactsAccount| match mode {
            SyncMode::Startup | SyncMode::Asked => a.enabled,
            SyncMode::Due | SyncMode::Discover => a.is_due(last.get(&a.id).copied(), now),
        };
        if mode == SyncMode::Due && !st.book.accounts.iter().any(wanted) {
            return;
        }
        st.book.accounts.iter().filter(|a| !wanted(a)).map(|a| a.id.clone()).collect()
    };
    if ctx.syncing.replace(true) {
        return;
    }
    let show_feedback = mode == SyncMode::Asked;
    {
        // Cuenta el intento, no el acierto: una cuenta que falla no se reintenta sin parar.
        let st = ctx.state.borrow();
        let tried = st.book.accounts.iter().filter(|a| !skip.contains(&a.id)).map(|a| (a.id.clone(), now));
        ctx.last_sync.borrow_mut().extend(tried);
    }
    let (tx, rx) = async_channel::bounded::<sync::SyncReport>(1);
    let _ = std::thread::Builder::new()
        .name("contacts-goa-sync".into())
        .spawn(move || {
            let report = sync::sync_goa_accounts(&skip);
            let _ = tx.send_blocking(report);
        });

    let c = ctx.clone();
    gtk4::glib::spawn_future_local(async move {
        let report = rx.recv().await.unwrap_or_default();
        c.syncing.set(false);

        if !report.goa_available {
            if show_feedback {
                c.toast.show(t("contacts.toast_no_online_accounts"));
            }
            return;
        }

        let mut total_synced = 0usize;
        let mut first_error: Option<String> = None;
        let changed;
        let active_goa_ids: HashSet<String> = report
            .outcomes
            .iter()
            .map(|o| o.account.id.clone())
            .collect();

        {
            let mut guard = c.state.borrow_mut();
            let st = &mut *guard;
            let before = (st.book.contacts.clone(), st.book.accounts.clone());

            // Quitar cuentas GOA que hayan sido eliminadas en Ajustes del sistema
            st.book
                .accounts
                .retain(|a| a.id == "local" || !a.id.starts_with("goa:") || active_goa_ids.contains(&a.id));

            for outcome in report.outcomes {
                if let Some(existing) = st
                    .book
                    .accounts
                    .iter_mut()
                    .find(|a| a.id == outcome.account.id)
                {
                    existing.name = outcome.account.name.clone();
                    existing.kind = outcome.account.kind.clone();
                    existing.username = outcome.account.username.clone();
                    if !outcome.account.enabled {
                        existing.enabled = false;
                    }
                } else {
                    // Cuenta recién encontrada: se acaba de descargar por primera vez.
                    c.last_sync.borrow_mut().insert(outcome.account.id.clone(), now);
                    st.book.accounts.push(outcome.account.clone());
                }

                if let Some(contacts) = outcome.contacts {
                    let count = st
                        .book
                        .merge_remote_account_contacts(&outcome.account.id, contacts, outcome.complete);
                    total_synced += count;
                } else if let Some(err) = outcome.error {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }

            if st.selected_id.is_none() {
                st.selected_id = st
                    .book
                    .visible_contacts(&st.filter, &st.query)
                    .first()
                    .map(|ct| ct.id.clone());
            }
            changed = before != (st.book.contacts.clone(), st.book.accounts.clone());
        }

        // Sin novedades no se toca nada: la lista no salta mientras el usuario la recorre.
        if changed {
            persist(&c);
            if c.state.borrow().editing {
                // Rehacer la ficha perdería lo que se está escribiendo en ella.
                refresh_sidebar(&c);
                refresh_contacts_list(&c);
            } else {
                refresh_all(&c);
            }
        }
        let accounts = c.state.borrow().book.accounts.clone();
        let changed = c.host.accounts_changed.borrow().clone();
        if let Some(changed) = changed {
            changed(accounts);
        }

        if let Some(err) = first_error {
            if show_feedback || (mode == SyncMode::Startup && total_synced == 0) {
                c.toast.show(&tf("contacts.toast_sync_error", &[("msg", &err)]));
            }
        } else if show_feedback {
            if active_goa_ids.is_empty() {
                c.toast.show(t("contacts.toast_no_online_accounts"));
            } else {
                c.toast.show(&tf(
                    "contacts.toast_synced_accounts",
                    &[("count", &total_synced.to_string())],
                ));
            }
        }
    });
}

fn make_sidebar_toggle_button() -> Button {
    let b = Button::builder()
        .child(&Image::builder().icon_name("sidebar-show-symbolic").pixel_size(15).build())
        .tooltip_text(t("contacts.menu_show_lists"))
        .has_frame(false)
        .valign(Align::Center)
        .action_name("app.toggle-sidebar")
        .css_classes(["ct-tool-btn"])
        .build();
    b.set_focus_on_click(false);
    b
}

fn persist(ctx: &AppCtx) {
    if let Err(err) = store::save(&ctx.state.borrow().book) {
        tracing::error!("No se pudo guardar contacts.json: {err}");
    }
}

fn push_undo(ctx: &AppCtx, label: &str) {
    let mut st = ctx.state.borrow_mut();
    let snap = st.book.clone();
    st.undo.push(label, snap);
}

fn refresh_all(ctx: &AppCtx) {
    refresh_sidebar(ctx);
    refresh_contacts_list(ctx);
    refresh_detail(ctx);
    sync_menu(ctx);
}

/// Envuelve una fila de la barra lateral con fondo squircle (`n = 4.2`) en hover y selección.
fn build_squircle_sidebar_row(
    tag: &str,
    title: &str,
    bold: bool,
    count: Option<usize>,
) -> ListBoxRow {
    let inner = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .css_classes(["ct-side-row-inner"])
        .build();
    let lbl = Label::builder()
        .label(title)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(if bold {
            vec!["ct-side-row-label", "bold"]
        } else {
            vec!["ct-side-row-label"]
        })
        .build();
    inner.append(&lbl);
    if let Some(n) = count {
        if n > 0 {
            inner.append(
                &Label::builder()
                    .label(n.to_string())
                    .css_classes(["ct-side-row-count"])
                    .build(),
            );
        }
    }

    let bg = gtk4::DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(false)
        .build();
    let ov = Overlay::builder().child(&bg).hexpand(true).build();
    ov.add_overlay(&inner);
    ov.set_measure_overlay(&inner, true);

    let row = ListBoxRow::builder().child(&ov).build();
    row.set_widget_name(tag);

    let row_w = row.downgrade();
    bg.set_draw_func(move |area, cr, w, h| {
        let Some(r_widget) = row_w.upgrade() else { return };
        let (wf, hf) = (f64::from(w), f64::from(h));
        if wf < 2.0 || hf < 2.0 {
            return;
        }
        let flags = r_widget.state_flags();
        let selected = flags.contains(gtk4::StateFlags::SELECTED);
        let hover = flags.contains(gtk4::StateFlags::PRELIGHT);
        if !selected && !hover {
            return;
        }
        let win_r = DisplaysConfig::current_window_corner_radius();
        let rad = concentric_radius(win_r, 12.0, hf).max(8.0).min(hf * 0.5);
        let fg = paint::foreground(area);
        let fill = if selected {
            fg.with_alpha(if glass::widget_is_dark(area) { 0.16 } else { 0.11 })
        } else {
            fg.with_alpha(if glass::widget_is_dark(area) { 0.08 } else { 0.055 })
        };
        shape::squircle(cr, 0.0, 0.0, wf, hf, rad);
        shape::fill(cr, fill);
    });
    let bg_ref = bg.clone();
    row.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());
    row
}

fn refresh_sidebar(ctx: &AppCtx) {
    ctx.suppress_side_select.set(true);
    while let Some(c) = ctx.sidebar_list.first_child() {
        ctx.sidebar_list.remove(&c);
    }
    let st = ctx.state.borrow();
    let active_filter = st.filter.clone();
    let mut to_select: Option<ListBoxRow> = None;

    let mut push_row = |tag: &str, title: &str, bold: bool, count: Option<usize>, matches: bool| -> ListBoxRow {
        let row = build_squircle_sidebar_row(tag, title, bold, count);
        ctx.sidebar_list.append(&row);
        if matches {
            to_select = Some(row.clone());
        }
        row
    };

    let add_section = |title: &str| {
        let lbl = Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["ct-side-section"])
            .build();
        let row = ListBoxRow::builder()
            .child(&lbl)
            .selectable(false)
            .activatable(false)
            .build();
        ctx.sidebar_list.append(&row);
    };

    // 1. Todos (fila superior destacada, idéntica a macOS Tahoe)
    push_row(
        "all",
        t("contacts.all_contacts"),
        true,
        None,
        active_filter == SidebarFilter::All,
    );

    // 2. Cuentas de Internet configuradas (iCloud, Google, CardDAV, Nextcloud, Exchange…)
    for acc in st.book.accounts.iter().filter(|a| a.id != "local" && a.enabled) {
        add_section(&acc.name);
        let label = tf("contacts.all_in_account", &[("account", &acc.name)]);
        let cnt = st
            .book
            .visible_contacts(&SidebarFilter::Account(acc.id.clone()), "")
            .len();
        push_row(
            &format!("acc:{}", acc.id),
            &label,
            false,
            Some(cnt),
            active_filter == SidebarFilter::Account(acc.id.clone()),
        );
    }

    // 3. En mi equipo (contactos locales + listas manuales)
    add_section(t("contacts.on_my_device"));
    let local_cnt = st
        .book
        .visible_contacts(&SidebarFilter::Account("local".to_string()), "")
        .len();
    push_row(
        "acc:local",
        t("contacts.all_on_my_device"),
        false,
        Some(local_cnt),
        active_filter == SidebarFilter::Account("local".to_string()),
    );
    for lst in &st.book.lists {
        let cnt = st
            .book
            .visible_contacts(&SidebarFilter::List(lst.id.clone()), "")
            .len();
        let row = push_row(
            &format!("lst:{}", lst.id),
            &lst.name,
            false,
            Some(cnt),
            active_filter == SidebarFilter::List(lst.id.clone()),
        );
        attach_list_context_menu(ctx, &row, lst.id.clone(), false);
    }

    // 4. Otros conocidos
    add_section(t("contacts.other_known"));
    let other_cnt = st
        .book
        .visible_contacts(&SidebarFilter::OtherKnown, "")
        .len();
    push_row(
        "other_known",
        t("contacts.other_known"),
        false,
        Some(other_cnt),
        active_filter == SidebarFilter::OtherKnown,
    );

    // 5. Listas inteligentes (si el usuario ha creado alguna)
    if !st.book.smart_lists.is_empty() {
        add_section(t("contacts.section_smart_lists"));
        for sl in &st.book.smart_lists {
            let cnt = st
                .book
                .visible_contacts(&SidebarFilter::SmartList(sl.id.clone()), "")
                .len();
            let row = push_row(
                &format!("sml:{}", sl.id),
                &sl.name,
                false,
                Some(cnt),
                active_filter == SidebarFilter::SmartList(sl.id.clone()),
            );
            attach_list_context_menu(ctx, &row, sl.id.clone(), true);
        }
    }

    // 6. Última importación
    if st.book.settings.show_last_import {
        let cnt = st
            .book
            .visible_contacts(&SidebarFilter::LastImport, "")
            .len();
        push_row(
            "last_import",
            t("contacts.last_import"),
            false,
            Some(cnt),
            active_filter == SidebarFilter::LastImport,
        );
    }

    drop(st);
    if let Some(r) = to_select {
        ctx.sidebar_list.select_row(Some(&r));
    }
    ctx.suppress_side_select.set(false);
}

fn refresh_contacts_list(ctx: &AppCtx) {
    ctx.suppress_list_select.set(true);
    while let Some(c) = ctx.contacts_list.first_child() {
        ctx.contacts_list.remove(&c);
    }

    let (items, settings, selected_id) = {
        let st = ctx.state.borrow();
        let vis: Vec<Contact> = st
            .book
            .visible_contacts(&st.filter, &st.query)
            .into_iter()
            .cloned()
            .collect();
        (vis, st.book.settings.clone(), st.selected_id.clone())
    };

    if items.is_empty() {
        let empty = Label::builder()
            .label(t("contacts.no_contacts"))
            .margin_top(48)
            .halign(Align::Center)
            .css_classes(["ct-empty-hint"])
            .build();
        let row = ListBoxRow::builder()
            .child(&empty)
            .selectable(false)
            .activatable(false)
            .build();
        ctx.contacts_list.append(&row);
        ctx.suppress_list_select.set(false);
        return;
    }

    // Garantizar que haya selección válida si el anterior desapareció del filtro
    let effective_selected = if selected_id
        .as_deref()
        .is_some_and(|id| items.iter().any(|c| c.id == id))
    {
        selected_id
    } else {
        let first = items.first().map(|c| c.id.clone());
        ctx.state.borrow_mut().selected_id = first.clone();
        first
    };

    let mut current_letter: Option<char> = None;
    let mut row_to_select: Option<ListBoxRow> = None;

    for (idx, contact) in items.iter().enumerate() {
        let letter = contact.section_letter(&settings);
        if current_letter != Some(letter) {
            current_letter = Some(letter);
            let hdr = Label::builder()
                .label(letter.to_string())
                .xalign(0.0)
                .css_classes(["ct-sec-header"])
                .build();
            let srow = ListBoxRow::builder()
                .child(&hdr)
                .selectable(false)
                .activatable(false)
                .css_classes(["ct-sec-row"])
                .build();
            srow.set_widget_name(&format!("sec:{letter}"));
            ctx.contacts_list.append(&srow);
        }

        let outer = GtkBox::new(Orientation::Vertical, 0);
        let row_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .css_classes(["ct-contact-row"])
            .build();

        let av = build_avatar(contact, 34, AvatarStyle::ListRow);
        row_box.append(&av);

        let texts = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .valign(Align::Center)
            .hexpand(true)
            .build();
        let name_row = GtkBox::new(Orientation::Horizontal, 6);
        let name_lbl = Label::builder()
            .label(contact.display_name(&settings, t("contacts.unnamed")))
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .css_classes(["ct-row-name"])
            .build();
        name_row.append(&name_lbl);
        if contact.is_me {
            name_row.append(
                &Label::builder()
                    .label(t("contacts.me_short"))
                    .valign(Align::Center)
                    .css_classes(["ct-row-me-tag"])
                    .build(),
            );
        }
        texts.append(&name_row);

        let sub = contact.list_subtitle();
        if !sub.is_empty() {
            texts.append(
                &Label::builder()
                    .label(&sub)
                    .xalign(0.0)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["ct-row-sub"])
                    .build(),
            );
        }
        row_box.append(&texts);

        // Fondo squircle Cairo enlazado al radio de la ventana y alineado con el buscador y `+`
        let bg = gtk4::DrawingArea::builder()
            .can_target(false)
            .hexpand(true)
            .vexpand(false)
            .build();
        paint::repaint_on_accent_change(&bg);
        let pill_ov = Overlay::builder().child(&bg).hexpand(true).build();
        pill_ov.add_overlay(&row_box);
        pill_ov.set_measure_overlay(&row_box, true);
        outer.append(&pill_ov);

        // Separador sutil entre filas de la misma sección
        let next_same_section = items
            .get(idx + 1)
            .is_some_and(|n| n.section_letter(&settings) == letter);
        if next_same_section {
            outer.append(&Separator::builder().css_classes(["ct-contact-row-sep"]).build());
        }

        let row = ListBoxRow::builder().child(&outer).build();
        row.set_widget_name(&contact.id);

        let row_w = row.downgrade();
        bg.set_draw_func(move |area, cr, w, h| {
            let Some(r_widget) = row_w.upgrade() else { return };
            let (wf, hf) = (f64::from(w), f64::from(h));
            if wf < 2.0 || hf < 2.0 {
                return;
            }
            let flags = r_widget.state_flags();
            let selected = flags.contains(gtk4::StateFlags::SELECTED);
            let hover = flags.contains(gtk4::StateFlags::PRELIGHT);
            if !selected && !hover {
                return;
            }
            let win_r = DisplaysConfig::current_window_corner_radius();
            let rad = concentric_radius(win_r, 12.0, hf).max(10.0).min(hf * 0.5);
            let fill = if selected {
                let acc = paint::theme_accent(area);
                Rgba::new(acc.r, acc.g, acc.b, 1.0)
            } else {
                paint::foreground(area).with_alpha(if glass::widget_is_dark(area) { 0.08 } else { 0.055 })
            };
            shape::squircle(cr, 0.0, 0.0, wf, hf, rad);
            shape::fill(cr, fill);
        });
        let bg_ref = bg.clone();
        row.connect_state_flags_changed(move |_, _| bg_ref.queue_draw());

        attach_contact_context_menu(ctx, &row, contact.id.clone());
        ctx.contacts_list.append(&row);

        if effective_selected.as_deref() == Some(contact.id.as_str()) {
            row_to_select = Some(row);
        }
    }

    if let Some(r) = row_to_select {
        ctx.contacts_list.select_row(Some(&r));
    }
    ctx.suppress_list_select.set(false);
}

fn refresh_detail(ctx: &AppCtx) {
    while let Some(c) = ctx.detail_box.first_child() {
        ctx.detail_box.remove(&c);
    }

    let (editing, contact_opt, settings, extra_fields) = {
        let st = ctx.state.borrow();
        let c = if st.editing {
            st.draft.clone().or_else(|| st.selected_contact().cloned())
        } else {
            st.selected_contact().cloned()
        };
        (
            st.editing,
            c,
            st.book.settings.clone(),
            st.extra_edit_fields.clone(),
        )
    };

    let Some(contact) = contact_opt else {
        let empty_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .valign(Align::Center)
            .halign(Align::Center)
            .vexpand(true)
            .hexpand(true)
            .spacing(10)
            .build();
        empty_box.append(
            &Label::builder()
                .label(t("contacts.no_selection"))
                .css_classes(["ct-empty-hint"])
                .build(),
        );
        ctx.detail_box.append(&empty_box);
        return;
    };

    if editing {
        let cb = EditorCallbacks {
            on_commit: {
                let c = ctx.clone();
                Rc::new(move |finished| {
                    apply_edited_contact(&c, finished);
                })
            },
            on_pick_photo: {
                let c = ctx.clone();
                Rc::new(move |draft_now| {
                    c.state.borrow_mut().draft = Some(draft_now);
                    choose_custom_image(&c);
                })
            },
            on_draft_changed: {
                let c = ctx.clone();
                Rc::new(move |new_draft| {
                    c.state.borrow_mut().draft = Some(new_draft);
                    refresh_detail(&c);
                })
            },
        };
        let editor_widget = build_editor_view(contact, &settings, &extra_fields, cb);
        ctx.detail_box.append(&editor_widget);
    } else {
        let cb = make_poster_callbacks(ctx, contact.id.clone());
        let poster_widget = build_poster_view(&contact, &settings, cb, true);
        ctx.detail_box.append(&poster_widget);
    }
}

fn make_poster_callbacks(ctx: &AppCtx, contact_id: String) -> PosterCallbacks {
    PosterCallbacks {
        on_edit: {
            let c = ctx.clone();
            Rc::new(move || start_editing(&c, None))
        },
        on_copy: {
            let c = ctx.clone();
            Rc::new(move |val, msg| copy_to_clipboard(&c, &val, &msg))
        },
        on_open_uri: {
            let c = ctx.clone();
            Rc::new(move |uri, fallback_copy| {
                if gtk4::gio::AppInfo::launch_default_for_uri(&uri, gtk4::gio::AppLaunchContext::NONE).is_err() {
                    copy_to_clipboard(&c, &fallback_copy, t("contacts.copied_toast"));
                }
            })
        },
        on_share: {
            let c = ctx.clone();
            let id = contact_id.clone();
            Rc::new(move || share_contact_vcard(&c, &id))
        },
        on_toggle_allowed: {
            let c = ctx.clone();
            let id = contact_id.clone();
            Rc::new(move || {
                push_undo(&c, t("contacts.undo_edit_card"));
                let enabled = {
                    let mut st = c.state.borrow_mut();
                    if let Some(ct) = st.book.contact_mut(&id) {
                        ct.allowed_contact = !ct.allowed_contact;
                        ct.updated_at = now_unix();
                        ct.allowed_contact
                    } else {
                        return;
                    }
                };
                persist(&c);
                refresh_detail(&c);
                c.toast.show(if enabled {
                    t("contacts.toast_allowed_added")
                } else {
                    t("contacts.toast_allowed_removed")
                });
            })
        },
        on_toggle_blocked: {
            let c = ctx.clone();
            let id = contact_id.clone();
            Rc::new(move || {
                push_undo(&c, t("contacts.undo_edit_card"));
                let blocked = {
                    let mut st = c.state.borrow_mut();
                    if let Some(ct) = st.book.contact_mut(&id) {
                        ct.blocked = !ct.blocked;
                        ct.updated_at = now_unix();
                        ct.blocked
                    } else {
                        return;
                    }
                };
                persist(&c);
                refresh_detail(&c);
                c.toast.show(if blocked {
                    t("contacts.toast_blocked")
                } else {
                    t("contacts.toast_unblocked")
                });
            })
        },
        on_notes_changed: {
            let c = ctx.clone();
            let id = contact_id;
            Rc::new(move |new_notes| {
                let changed = {
                    let mut st = c.state.borrow_mut();
                    if let Some(ct) = st.book.contact_mut(&id) {
                        if ct.notes != new_notes {
                            ct.notes = new_notes;
                            ct.updated_at = now_unix();
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if changed {
                    persist(&c);
                }
            })
        },
    }
}

fn start_editing(ctx: &AppCtx, extra_field: Option<FieldKind>) {
    let changed = {
        let mut st = ctx.state.borrow_mut();
        let Some(base) = st
            .draft
            .clone()
            .or_else(|| st.selected_contact().cloned())
        else {
            return;
        };
        let draft = prepare_draft(&base, &st.book.settings, extra_field);
        if let Some(k) = extra_field {
            if !st.extra_edit_fields.contains(&k) {
                st.extra_edit_fields.push(k);
            }
        }
        st.draft = Some(draft);
        st.editing = true;
        true
    };
    if changed {
        refresh_detail(ctx);
        sync_menu(ctx);
    }
}

fn apply_edited_contact(ctx: &AppCtx, mut finished: Contact) {
    finished.prune_empty_entries();
    finished.updated_at = now_unix();
    let id = finished.id.clone();

    if finished.is_blank() {
        // Si la tarjeta recién creada quedó completamente vacía, la retiramos limpiamente.
        {
            let mut st = ctx.state.borrow_mut();
            st.book.remove_contact(&id);
            st.editing = false;
            st.draft = None;
            st.extra_edit_fields.clear();
            st.selected_id = st.visible_ids().first().cloned();
        }
        persist(ctx);
        refresh_all(ctx);
        return;
    }

    push_undo(ctx, t("contacts.undo_edit_card"));
    {
        let mut st = ctx.state.borrow_mut();
        if let Some(existing) = st.book.contact_mut(&id) {
            *existing = finished;
        } else {
            st.book.contacts.push(finished);
        }
        st.selected_id = Some(id);
        st.editing = false;
        st.draft = None;
        st.extra_edit_fields.clear();
    }
    persist(ctx);
    refresh_all(ctx);
}

fn commit_draft_if_editing(ctx: &AppCtx) {
    let draft_opt = {
        let st = ctx.state.borrow();
        if st.editing {
            st.draft.clone()
        } else {
            None
        }
    };
    if let Some(draft) = draft_opt {
        apply_edited_contact(ctx, draft);
    }
}

fn create_new_contact(ctx: &AppCtx) {
    commit_draft_if_editing(ctx);
    push_undo(ctx, t("contacts.undo_new_card"));
    let new_id = {
        let mut st = ctx.state.borrow_mut();
        let mut c = Contact::default();
        c.account_id = st.book.settings.default_account.clone();
        let id = c.id.clone();
        let draft = prepare_draft(&c, &st.book.settings, None);
        st.book.contacts.push(c);
        if let SidebarFilter::List(ref list_id) = st.filter.clone() {
            if let Some(l) = st.book.lists.iter_mut().find(|l| l.id == *list_id) {
                l.member_ids.push(id.clone());
            }
        }
        st.selected_id = Some(id.clone());
        st.editing = true;
        st.draft = Some(draft);
        st.extra_edit_fields.clear();
        id
    };
    let _ = new_id;
    persist(ctx);
    refresh_all(ctx);
}

fn delete_contact_by_id(ctx: &AppCtx, id: &str) {
    push_undo(ctx, t("contacts.undo_delete_card"));
    {
        let mut st = ctx.state.borrow_mut();
        let vis = st.visible_ids();
        let pos = vis.iter().position(|x| x == id).unwrap_or(0);
        st.book.remove_contact(id);
        let new_vis = st.visible_ids();
        st.selected_id = new_vis
            .get(pos)
            .or_else(|| new_vis.last())
            .cloned();
        st.editing = false;
        st.draft = None;
        st.extra_edit_fields.clear();
    }
    persist(ctx);
    refresh_all(ctx);
}

fn copy_to_clipboard(ctx: &AppCtx, text: &str, toast_msg: &str) {
    if let Some(display) = gdk::Display::default() {
        display.clipboard().set_text(text);
        ctx.toast.show(toast_msg);
    }
}

fn share_contact_vcard(ctx: &AppCtx, id: &str) {
    let vcf = {
        let st = ctx.state.borrow();
        st.book
            .contact(id)
            .map(|c| vcard::export_single_vcard(c, &st.book.settings))
    };
    if let Some(vcf) = vcf {
        copy_to_clipboard(ctx, &vcf, t("contacts.toast_vcard_copied"));
    }
}

fn open_add_popover(ctx: &AppCtx, anchor: &Button) {
    let bubble = Bubble::menu();
    bubble.popover.set_parent(anchor);
    let pop = bubble.popover.clone();

    let add_item = |label: &str, enabled: bool, on_click: Box<dyn Fn()>| {
        let b = malus_de_ui::button::menu_row(label);
        b.set_sensitive(enabled);
        let p = pop.clone();
        b.connect_clicked(move |_| {
            p.popdown();
            on_click();
        });
        bubble.body.append(&b);
    };

    {
        let c = ctx.clone();
        add_item(t("contacts.new_contact"), true, Box::new(move || create_new_contact(&c)));
    }
    {
        let c = ctx.clone();
        add_item(t("contacts.menu_new_list"), true, Box::new(move || prompt_new_list(&c, Vec::new())));
    }

    bubble.body.append(&Separator::new(Orientation::Horizontal));
    bubble.body.append(
        &Label::builder()
            .label(t("contacts.add_field_header"))
            .xalign(0.0)
            .css_classes(["ct-menu-section"])
            .build(),
    );

    let has_sel = ctx.state.borrow().selected_contact().is_some();
    let quick_fields = [
        FieldKind::Phone,
        FieldKind::Email,
        FieldKind::Pronouns,
        FieldKind::Birthday,
        FieldKind::Address,
        FieldKind::SocialProfile,
    ];
    for kind in quick_fields {
        let c = ctx.clone();
        add_item(
            t(kind.i18n_key()),
            has_sel,
            Box::new(move || start_editing(&c, Some(kind))),
        );
    }

    // Sub-opción «Más campos» (abre Plantilla o agrega campos menos frecuentes)
    bubble.body.append(&Separator::new(Orientation::Horizontal));
    let more_fields = [
        FieldKind::Nickname,
        FieldKind::JobTitle,
        FieldKind::Department,
        FieldKind::Url,
        FieldKind::InstantMessage,
        FieldKind::Relation,
    ];
    for kind in more_fields {
        let c = ctx.clone();
        add_item(
            t(kind.i18n_key()),
            has_sel,
            Box::new(move || start_editing(&c, Some(kind))),
        );
    }

    bubble.popover.connect_closed(|p| p.unparent());
    bubble.popover.popup();
}

fn attach_contact_context_menu(ctx: &AppCtx, row: &ListBoxRow, contact_id: String) {
    let click = GestureClick::new();
    click.set_button(3);
    let c = ctx.clone();
    let row_w = row.downgrade();
    click.connect_pressed(move |_, _, x, y| {
        let Some(row) = row_w.upgrade() else { return };
        let bubble = Bubble::menu();
        bubble.popover.set_parent(&row);
        bubble
            .popover
            .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let pop = bubble.popover.clone();

        let add_row = |label: &str, f: Box<dyn Fn()>| {
            let b = malus_de_ui::button::menu_row(label);
            let p = pop.clone();
            b.connect_clicked(move |_| {
                p.popdown();
                f();
            });
            bubble.body.append(&b);
        };

        {
            let cc = c.clone();
            let id = contact_id.clone();
            add_row(t("contacts.ctx_share"), Box::new(move || share_contact_vcard(&cc, &id)));
        }
        {
            let cc = c.clone();
            let id = contact_id.clone();
            add_row(
                t("contacts.menu_export_vcard"),
                Box::new(move || export_vcard_dialog(&cc, Some(id.clone()))),
            );
        }
        {
            let cc = c.clone();
            let id = contact_id.clone();
            add_row(
                t("contacts.menu_edit_card"),
                Box::new(move || {
                    cc.state.borrow_mut().selected_id = Some(id.clone());
                    refresh_contacts_list(&cc);
                    start_editing(&cc, None);
                }),
            );
        }

        // Agregar a lista manual si existen listas
        let lists: Vec<(String, String)> = c
            .state
            .borrow()
            .book
            .lists
            .iter()
            .map(|l| (l.id.clone(), l.name.clone()))
            .collect();
        if !lists.is_empty() {
            bubble.body.append(&Separator::new(Orientation::Horizontal));
            for (lid, lname) in lists {
                let cc = c.clone();
                let cid = contact_id.clone();
                let lbl = tf("contacts.ctx_add_to_list", &[("list", &lname)]);
                add_row(
                    &lbl,
                    Box::new(move || {
                        push_undo(&cc, t("contacts.undo_edit_list"));
                        {
                            let mut st = cc.state.borrow_mut();
                            if let Some(l) = st.book.lists.iter_mut().find(|x| x.id == lid) {
                                if !l.member_ids.contains(&cid) {
                                    l.member_ids.push(cid.clone());
                                }
                            }
                        }
                        persist(&cc);
                        refresh_sidebar(&cc);
                    }),
                );
            }
        }

        bubble.body.append(&Separator::new(Orientation::Horizontal));
        {
            let cc = c.clone();
            let id = contact_id.clone();
            add_row(
                t("contacts.menu_delete_card"),
                Box::new(move || delete_contact_by_id(&cc, &id)),
            );
        }

        bubble.popover.connect_closed(|p| p.unparent());
        bubble.popover.popup();
    });
    row.add_controller(click);
}

fn attach_list_context_menu(ctx: &AppCtx, row: &ListBoxRow, list_id: String, is_smart: bool) {
    let click = GestureClick::new();
    click.set_button(3);
    let c = ctx.clone();
    let row_w = row.downgrade();
    click.connect_pressed(move |_, _, x, y| {
        let Some(row) = row_w.upgrade() else { return };
        let bubble = Bubble::menu();
        bubble.popover.set_parent(&row);
        bubble
            .popover
            .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let pop = bubble.popover.clone();

        let add_row = |label: &str, f: Box<dyn Fn()>| {
            let b = malus_de_ui::button::menu_row(label);
            let p = pop.clone();
            b.connect_clicked(move |_| {
                p.popdown();
                f();
            });
            bubble.body.append(&b);
        };

        if is_smart {
            let cc = c.clone();
            let id = list_id.clone();
            add_row(
                t("contacts.menu_edit_smart_list"),
                Box::new(move || {
                    let existing = cc
                        .state
                        .borrow()
                        .book
                        .smart_lists
                        .iter()
                        .find(|s| s.id == id)
                        .cloned();
                    if let Some(sl) = existing {
                        open_smart_list_editor(&cc, Some(sl));
                    }
                }),
            );
        } else {
            let cc = c.clone();
            let id = list_id.clone();
            add_row(
                t("contacts.menu_rename_list"),
                Box::new(move || prompt_rename_list(&cc, &id)),
            );
        }

        {
            let cc = c.clone();
            let id = list_id.clone();
            add_row(
                t("contacts.delete_list"),
                Box::new(move || {
                    push_undo(&cc, t("contacts.undo_delete_list"));
                    {
                        let mut st = cc.state.borrow_mut();
                        if is_smart {
                            st.book.smart_lists.retain(|s| s.id != id);
                        } else {
                            st.book.lists.retain(|l| l.id != id);
                        }
                        st.filter = SidebarFilter::All;
                    }
                    persist(&cc);
                    refresh_all(&cc);
                }),
            );
        }

        bubble.popover.connect_closed(|p| p.unparent());
        bubble.popover.popup();
    });
    row.add_controller(click);
}

fn prompt_new_list(ctx: &AppCtx, initial_members: Vec<String>) {
    let c = ctx.clone();
    show_list_name_modal(
        &ctx.host,
        t("contacts.menu_new_list"),
        "",
        Rc::new(move |name| {
            push_undo(&c, t("contacts.undo_new_list"));
            let new_list = ContactList::new(name, initial_members.clone());
            let id = new_list.id.clone();
            {
                let mut st = c.state.borrow_mut();
                st.book.lists.push(new_list);
                st.book.settings.show_sidebar = true;
                st.filter = SidebarFilter::List(id);
            }
            set_sidebar_visible(&c, true);
            persist(&c);
            refresh_all(&c);
        }),
    );
}

fn prompt_rename_list(ctx: &AppCtx, list_id: &str) {
    let current = ctx
        .state
        .borrow()
        .book
        .lists
        .iter()
        .find(|l| l.id == list_id)
        .map(|l| l.name.clone())
        .unwrap_or_default();
    let c = ctx.clone();
    let lid = list_id.to_string();
    show_list_name_modal(
        &ctx.host,
        t("contacts.menu_rename_list"),
        &current,
        Rc::new(move |name| {
            push_undo(&c, t("contacts.undo_edit_list"));
            if let Some(l) = c.state.borrow_mut().book.lists.iter_mut().find(|l| l.id == lid) {
                l.name = name;
            }
            persist(&c);
            refresh_sidebar(&c);
        }),
    );
}

fn open_smart_list_editor(ctx: &AppCtx, existing: Option<contacts_core::model::SmartList>) {
    let c = ctx.clone();
    show_smart_list_modal(
        &ctx.host,
        existing,
        Rc::new(move |sl| {
            push_undo(&c, t("contacts.undo_edit_list"));
            let id = sl.id.clone();
            {
                let mut st = c.state.borrow_mut();
                if let Some(ex) = st.book.smart_lists.iter_mut().find(|x| x.id == id) {
                    *ex = sl;
                } else {
                    st.book.smart_lists.push(sl);
                }
                st.book.settings.show_sidebar = true;
                st.filter = SidebarFilter::SmartList(id);
            }
            set_sidebar_visible(&c, true);
            persist(&c);
            refresh_all(&c);
        }),
    );
}

fn set_sidebar_visible(ctx: &AppCtx, visible: bool) {
    if visible {
        ctx.sidebar_rev.set_visible(true);
    }
    ctx.sidebar_rev.set_reveal_child(visible);
    ctx.collapsed_controls.set_visible(!visible);
    ctx.state.borrow_mut().book.settings.show_sidebar = visible;
    persist(ctx);
    sync_menu(ctx);
}

fn choose_custom_image(ctx: &AppCtx) {
    let dialog = gtk4::FileDialog::builder()
        .title(t("contacts.choose_custom_image"))
        .build();
    let filter = gtk4::FileFilter::new();
    filter.add_pixbuf_formats();
    filter.set_name(Some(t("contacts.filter_images")));
    let filters = gtk4::gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);
    dialog.set_filters(Some(&filters));

    let c = ctx.clone();
    dialog.open(Some(&ctx.window), gtk4::gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        match encode_image_file(&path) {
            Ok(b64) => {
                push_undo(&c, t("contacts.undo_edit_card"));
                {
                    let mut st = c.state.borrow_mut();
                    if let Some(ref mut d) = st.draft {
                        d.photo_b64 = Some(b64.clone());
                    }
                    if let Some(id) = st.selected_id.clone() {
                        if let Some(ct) = st.book.contact_mut(&id) {
                            ct.photo_b64 = Some(b64);
                            ct.updated_at = now_unix();
                        }
                    }
                }
                persist(&c);
                refresh_contacts_list(&c);
                refresh_detail(&c);
            }
            Err(err) => {
                tracing::warn!("Error al cargar foto de contacto: {err}");
                c.toast.show(t("contacts.toast_image_error"));
            }
        }
    });
}

fn import_dialog(ctx: &AppCtx) {
    let dialog = gtk4::FileDialog::builder()
        .title(t("contacts.menu_import"))
        .build();
    let filter = gtk4::FileFilter::new();
    filter.add_pattern("*.vcf");
    filter.add_pattern("*.vcard");
    filter.add_pattern("*.json");
    filter.set_name(Some("vCard (.vcf) / Archivo Contactos (.json)"));
    let filters = gtk4::gio::ListStore::new::<gtk4::FileFilter>();
    filters.append(&filter);
    dialog.set_filters(Some(&filters));

    let c = ctx.clone();
    dialog.open(Some(&ctx.window), gtk4::gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return;
        };
        let batch = now_unix();
        let imported: Vec<Contact> = if path.extension().and_then(|e| e.to_str()) == Some("json") {
            serde_json::from_str::<ContactsBook>(&raw)
                .map(|b| {
                    b.contacts
                        .into_iter()
                        .map(|mut ct| {
                            ct.last_import_batch = Some(batch);
                            ct
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            vcard::parse_vcards(&raw, Some(batch))
        };

        if imported.is_empty() {
            c.toast.show(t("contacts.toast_import_empty"));
            return;
        }
        let count = imported.len();
        push_undo(&c, t("contacts.menu_import"));
        {
            let mut st = c.state.borrow_mut();
            let first = imported[0].id.clone();
            st.book.contacts.extend(imported);
            st.book.last_import_batch = Some(batch);
            st.book.settings.show_last_import = true;
            st.selected_id = Some(first);
        }
        persist(&c);
        refresh_all(&c);
        c.toast.show(&tf("contacts.toast_imported", &[("count", &count.to_string())]));
    });
}

fn export_vcard_dialog(ctx: &AppCtx, only_id: Option<String>) {
    let (default_name, vcf) = {
        let st = ctx.state.borrow();
        if let Some(ref id) = only_id {
            let Some(ct) = st.book.contact(id) else { return };
            let name = ct.display_name(&st.book.settings, "contacto");
            (format!("{name}.vcf"), vcard::export_single_vcard(ct, &st.book.settings))
        } else if let Some(ct) = st.selected_contact() {
            let name = ct.display_name(&st.book.settings, "contacto");
            (format!("{name}.vcf"), vcard::export_single_vcard(ct, &st.book.settings))
        } else {
            let all: Vec<&Contact> = st.book.contacts.iter().collect();
            ("Contactos.vcf".to_string(), vcard::export_vcards(&all, &st.book.settings))
        }
    };

    let dialog = gtk4::FileDialog::builder()
        .title(t("contacts.menu_export_vcard"))
        .initial_name(&default_name)
        .build();
    let c = ctx.clone();
    dialog.save(Some(&ctx.window), gtk4::gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        if std::fs::write(&path, &vcf).is_ok() {
            c.toast.show(t("contacts.toast_exported"));
        }
    });
}

fn export_archive_dialog(ctx: &AppCtx) {
    let book = ctx.state.borrow().book.clone();
    let dialog = gtk4::FileDialog::builder()
        .title(t("contacts.menu_export_archive"))
        .initial_name("Contactos-Respaldo.json")
        .build();
    let c = ctx.clone();
    dialog.save(Some(&ctx.window), gtk4::gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        if store::save_to(&path, &book).is_ok() {
            c.toast.show(t("contacts.toast_exported"));
        }
    });
}

fn export_pdf_dialog(ctx: &AppCtx) {
    let (contacts, settings) = {
        let st = ctx.state.borrow();
        let vis: Vec<Contact> = st
            .book
            .visible_contacts(&st.filter, &st.query)
            .into_iter()
            .cloned()
            .collect();
        (vis, st.book.settings.clone())
    };
    let dialog = gtk4::FileDialog::builder()
        .title(t("contacts.menu_export_pdf"))
        .initial_name("Contactos.pdf")
        .build();
    let c = ctx.clone();
    dialog.save(Some(&ctx.window), gtk4::gio::Cancellable::NONE, move |res| {
        let Ok(file) = res else { return };
        let Some(path) = file.path() else { return };
        let refs: Vec<&Contact> = contacts.iter().collect();
        if vcard::export_pdf(&path, &refs, &settings, t("contacts.unnamed")).is_ok() {
            c.toast.show(t("contacts.toast_exported"));
        }
    });
}

fn open_prefs(ctx: &AppCtx, tab: SettingsTab) {
    let (settings, accounts) = {
        let st = ctx.state.borrow();
        (st.book.settings.clone(), st.book.accounts.clone())
    };
    let c = ctx.clone();
    show_settings_window(
        &ctx.host,
        tab,
        settings,
        accounts,
        Rc::new(move |new_settings, new_accounts| {
            {
                let mut st = c.state.borrow_mut();
                // Con Configuración abierta puede terminar una sincronización: de las cuentas solo se
                // toma lo que se edita allí, y se respeta lo que solo cambia la ventana principal.
                let live = &st.book.settings;
                let (show_sidebar, show_last_import) = (live.show_sidebar, live.show_last_import);
                st.book.settings = contacts_core::model::ContactsSettings { show_sidebar, show_last_import, ..new_settings };
                for new in new_accounts {
                    if let Some(a) = st.book.accounts.iter_mut().find(|a| a.id == new.id) {
                        a.enabled = new.enabled;
                        a.fetch_interval = new.fetch_interval;
                    }
                }
            }
            persist(&c);
            refresh_all(&c);
            // Una cuenta recién activada, o con un intervalo más corto, puede tocar ya.
            trigger_accounts_sync(&c, SyncMode::Due);
        }),
    );
}

fn sync_menu(ctx: &AppCtx) {
    let st = ctx.state.borrow();
    let mut disabled = HashSet::new();
    let has_sel = st.selected_contact().is_some();
    let has_me = st.book.me_card().is_some();
    let in_manual_list = matches!(st.filter, SidebarFilter::List(_));
    let in_smart_list = matches!(st.filter, SidebarFilter::SmartList(_));

    if st.undo.undo_label().is_none() {
        disabled.insert("undo".into());
    }
    if st.undo.redo_label().is_none() {
        disabled.insert("redo".into());
    }
    if !has_sel {
        for act in [
            "delete-card",
            "toggle-edit",
            "toggle-company",
            "toggle-last-before-first",
            "make-my-card",
            "clear-image",
            "choose-image",
            "open-separate-window",
            "new-list-from-selection",
        ] {
            disabled.insert(act.into());
        }
    }
    if !in_manual_list {
        disabled.insert("remove-from-list".into());
        disabled.insert("rename-list".into());
    }
    if !in_smart_list {
        disabled.insert("edit-smart-list".into());
    }
    if !has_me {
        disabled.insert("go-my-card".into());
        disabled.insert("share-my-card-mail".into());
        disabled.insert("copy-my-card".into());
    }
    if st.selected_contact().is_none_or(|c| c.photo_b64.is_none()) {
        disabled.insert("clear-image".into());
    }

    let sel = st.selected_contact();
    let mstate = MenuState {
        disabled,
        sidebar_visible: st.book.settings.show_sidebar,
        show_last_import: st.book.settings.show_last_import,
        is_editing: st.editing,
        is_company: sel.is_some_and(|c| c.is_company),
        last_before_first: sel
            .and_then(|c| c.show_last_before_first_override)
            .unwrap_or(!st.book.settings.show_first_before_last),
        undo_label: st.undo.undo_label().map(str::to_string),
        redo_label: st.undo.redo_label().map(str::to_string),
    };
    ctx.menu.update(&mstate);
}

fn register_actions(ctx: &AppCtx) {
    fn add_act(ctx: &AppCtx, name: &str, f: impl Fn(&AppCtx) + 'static) {
        let act = SimpleAction::new(name, None);
        let c = ctx.clone();
        act.connect_activate(move |_, _| f(&c));
        ctx.app.add_action(&act);
    }
    macro_rules! add {
        ($name:expr, $handler:expr) => {
            add_act(ctx, $name, $handler)
        };
    }

    add!("about", |c| {
        about::show(
            c.window.upcast_ref(),
            &About {
                app_id: APP_ID,
                title: &tf("contacts.menu_about", &[("app", t("contacts.app_name"))]),
                name: t("contacts.app_name"),
                version: env!("CARGO_PKG_VERSION"),
                copyright: t("common.copyright"),
                logo: CONTACTS_LOGO_SVG,
            },
        );
    });
    add!("settings", |c| open_prefs(c, SettingsTab::General));
    add!("prefs-accounts", |c| open_prefs(c, SettingsTab::Accounts));
    add!("prefs-template", |c| open_prefs(c, SettingsTab::Template));
    add!("add-account", |_| {
        let _ = std::process::Command::new("malus-de-settings").spawn();
    });
    add!("hide", |c| c.window.minimize());
    add!("hide-others", |_| {});
    add!("close", |c| c.window.close());
    add!("quit", |c| c.app.quit());
    add!("minimize", |c| c.window.minimize());
    add!("zoom", |c| {
        if c.window.is_maximized() {
            c.window.unmaximize();
        } else {
            c.window.maximize();
        }
    });
    add!("fullscreen", |c| {
        if c.window.is_fullscreen() {
            c.window.unfullscreen();
        } else {
            c.window.fullscreen();
        }
    });

    add!("new-card", |c| create_new_contact(c));
    add!("new-list", |c| prompt_new_list(c, Vec::new()));
    add!("new-list-from-selection", |c| {
        let sel = c.state.borrow().selected_id.clone().into_iter().collect();
        prompt_new_list(c, sel);
    });
    add!("new-smart-list", |c| open_smart_list_editor(c, None));
    add!("edit-smart-list", |c| {
        let sl = {
            let st = c.state.borrow();
            if let SidebarFilter::SmartList(ref id) = st.filter {
                st.book.smart_lists.iter().find(|s| s.id == *id).cloned()
            } else {
                None
            }
        };
        if let Some(s) = sl {
            open_smart_list_editor(c, Some(s));
        }
    });
    add!("rename-list", |c| {
        let lid = if let SidebarFilter::List(ref id) = c.state.borrow().filter {
            Some(id.clone())
        } else {
            None
        };
        if let Some(id) = lid {
            prompt_rename_list(c, &id);
        }
    });

    add!("import", |c| import_dialog(c));
    add!("discover-accounts", |c| trigger_accounts_sync(c, SyncMode::Discover));
    add!("sync-accounts", |c| trigger_accounts_sync(c, SyncMode::Asked));
    add!("export-vcard", |c| export_vcard_dialog(c, None));
    add!("export-archive", |c| export_archive_dialog(c));
    add!("export-pdf", |c| export_pdf_dialog(c));

    add!("undo", |c| {
        let prev = {
            let mut st = c.state.borrow_mut();
            let cur = st.book.clone();
            st.undo.undo(cur)
        };
        if let Some(book) = prev {
            {
                let mut st = c.state.borrow_mut();
                st.book = book;
                st.editing = false;
                st.draft = None;
            }
            persist(c);
            refresh_all(c);
        }
    });
    add!("redo", |c| {
        let next = {
            let mut st = c.state.borrow_mut();
            let cur = st.book.clone();
            st.undo.redo(cur)
        };
        if let Some(book) = next {
            {
                let mut st = c.state.borrow_mut();
                st.book = book;
                st.editing = false;
                st.draft = None;
            }
            persist(c);
            refresh_all(c);
        }
    });

    add!("edit-cut", |c| {
        if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&c.window) {
            let _ = w.activate_action("clipboard.cut", None);
        }
    });
    add!("edit-copy", |c| {
        if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&c.window) {
            if w.is::<gtk4::Editable>() || w.is::<gtk4::TextView>() {
                let _ = w.activate_action("clipboard.copy", None);
                return;
            }
        }
        if let Some(id) = c.state.borrow().selected_id.clone() {
            share_contact_vcard(c, &id);
        }
    });
    add!("edit-paste", |c| {
        if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&c.window) {
            let _ = w.activate_action("clipboard.paste", None);
        }
    });
    add!("select-all", |c| {
        if let Some(w) = gtk4::prelude::GtkWindowExt::focus(&c.window) {
            let _ = w.activate_action("selection.select-all", None);
        }
    });

    add!("delete-card", |c| {
        if let Some(id) = c.state.borrow().selected_id.clone() {
            delete_contact_by_id(c, &id);
        }
    });
    add!("remove-from-list", |c| {
        let pair = {
            let st = c.state.borrow();
            match (&st.filter, &st.selected_id) {
                (SidebarFilter::List(lid), Some(cid)) => Some((lid.clone(), cid.clone())),
                _ => None,
            }
        };
        if let Some((lid, cid)) = pair {
            push_undo(c, t("contacts.undo_edit_list"));
            if let Some(l) = c.state.borrow_mut().book.lists.iter_mut().find(|x| x.id == lid) {
                l.member_ids.retain(|m| m != &cid);
            }
            persist(c);
            refresh_all(c);
        }
    });

    add!("toggle-edit", |c| {
        let editing = c.state.borrow().editing;
        if editing {
            commit_draft_if_editing(c);
        } else {
            start_editing(c, None);
        }
    });
    add!("focus-search", |c| {
        c.search_entry.grab_focus();
    });
    add!("toggle-sidebar", |c| {
        let cur = c.state.borrow().book.settings.show_sidebar;
        set_sidebar_visible(c, !cur);
    });
    add!("toggle-last-import", |c| {
        let now_show = {
            let mut st = c.state.borrow_mut();
            st.book.settings.show_last_import = !st.book.settings.show_last_import;
            if st.book.settings.show_last_import {
                st.book.settings.show_sidebar = true;
                st.filter = SidebarFilter::LastImport;
            } else if st.filter == SidebarFilter::LastImport {
                st.filter = SidebarFilter::All;
            }
            st.book.settings.show_last_import
        };
        if now_show {
            set_sidebar_visible(c, true);
        }
        persist(c);
        refresh_all(c);
    });

    add!("next-card", |c| step_card(c, 1));
    add!("prev-card", |c| step_card(c, -1));

    add!("find-duplicates", |c| {
        let (book_snap, groups) = {
            let st = c.state.borrow();
            (st.book.clone(), st.book.find_duplicates())
        };
        let cc = c.clone();
        show_duplicates_modal(
            &c.host,
            &book_snap,
            groups,
            Rc::new(move |grps| {
                push_undo(&cc, t("contacts.merge_duplicates"));
                let mut merged_count = 0usize;
                {
                    let mut st = cc.state.borrow_mut();
                    for g in grps {
                        if st.book.merge_contacts(&g.contact_ids).is_some() {
                            merged_count += 1;
                        }
                    }
                }
                persist(&cc);
                refresh_all(&cc);
                cc.toast.show(&tf(
                    "contacts.toast_merged",
                    &[("count", &merged_count.to_string())],
                ));
            }),
        );
    });

    add!("toggle-company", |c| {
        push_undo(c, t("contacts.undo_edit_card"));
        {
            let mut st = c.state.borrow_mut();
            if let Some(ref mut d) = st.draft {
                d.is_company = !d.is_company;
            }
            if let Some(id) = st.selected_id.clone() {
                if let Some(ct) = st.book.contact_mut(&id) {
                    ct.is_company = !ct.is_company;
                    ct.updated_at = now_unix();
                }
            }
        }
        persist(c);
        refresh_all(c);
    });

    add!("toggle-last-before-first", |c| {
        push_undo(c, t("contacts.undo_edit_card"));
        {
            let mut st = c.state.borrow_mut();
            let default_last_first = !st.book.settings.show_first_before_last;
            if let Some(id) = st.selected_id.clone() {
                if let Some(ct) = st.book.contact_mut(&id) {
                    let cur = ct
                        .show_last_before_first_override
                        .unwrap_or(default_last_first);
                    ct.show_last_before_first_override = Some(!cur);
                }
            }
        }
        persist(c);
        refresh_all(c);
    });

    add!("make-my-card", |c| {
        let Some(id) = c.state.borrow().selected_id.clone() else {
            return;
        };
        push_undo(c, t("contacts.menu_make_my_card"));
        c.state.borrow_mut().book.set_me_card(&id);
        persist(c);
        refresh_all(c);
        c.toast.show(t("contacts.toast_my_card_set"));
    });

    add!("go-my-card", |c| {
        let me_id = c.state.borrow().book.me_card().map(|ct| ct.id.clone());
        if let Some(id) = me_id {
            commit_draft_if_editing(c);
            {
                let mut st = c.state.borrow_mut();
                st.filter = SidebarFilter::All;
                st.query.clear();
                st.selected_id = Some(id);
            }
            c.search_entry.set_text("");
            refresh_all(c);
        }
    });

    add!("copy-my-card", |c| {
        let me_id = c.state.borrow().book.me_card().map(|ct| ct.id.clone());
        if let Some(id) = me_id {
            share_contact_vcard(c, &id);
        }
    });

    add!("share-my-card-mail", |c| {
        let me = c.state.borrow().book.me_card().cloned();
        if let Some(ct) = me {
            let vcf = vcard::export_single_vcard(&ct, &c.state.borrow().book.settings);
            copy_to_clipboard(c, &vcf, t("contacts.toast_vcard_copied"));
            let _ = gtk4::gio::AppInfo::launch_default_for_uri(
                "mailto:",
                gtk4::gio::AppLaunchContext::NONE,
            );
        }
    });

    add!("choose-image", |c| choose_custom_image(c));
    add!("clear-image", |c| {
        push_undo(c, t("contacts.undo_edit_card"));
        {
            let mut st = c.state.borrow_mut();
            if let Some(ref mut d) = st.draft {
                d.photo_b64 = None;
            }
            if let Some(id) = st.selected_id.clone() {
                if let Some(ct) = st.book.contact_mut(&id) {
                    ct.photo_b64 = None;
                    ct.updated_at = now_unix();
                }
            }
        }
        persist(c);
        refresh_contacts_list(c);
        refresh_detail(c);
        sync_menu(c);
    });

    add!("open-separate-window", |c| {
        let (ct_opt, settings) = {
            let st = c.state.borrow();
            (st.selected_contact().cloned(), st.book.settings.clone())
        };
        if let Some(ct) = ct_opt {
            let cb = make_poster_callbacks(c, ct.id.clone());
            show_detached_card_window(&c.window, &ct, &settings, cb);
        }
    });

    // Acciones dinámicas «Agregar campo» (Tarjeta › Agregar campo › …)
    for (idx, &kind) in FieldKind::ALL_MENU.iter().enumerate() {
        let name = format!("add-field-{idx}");
        add!(&name, move |c| start_editing(c, Some(kind)));
    }
}

fn step_card(ctx: &AppCtx, delta: isize) {
    commit_draft_if_editing(ctx);
    let next_id = {
        let st = ctx.state.borrow();
        let vis = st.visible_ids();
        if vis.is_empty() {
            return;
        }
        let cur = st
            .selected_id
            .as_deref()
            .and_then(|id| vis.iter().position(|x| x == id))
            .unwrap_or(0);
        let next = (cur as isize + delta).rem_euclid(vis.len() as isize) as usize;
        vis[next].clone()
    };
    ctx.state.borrow_mut().selected_id = Some(next_id);
    refresh_contacts_list(ctx);
    refresh_detail(ctx);
    sync_menu(ctx);
}

fn register_shortcuts(ctx: &AppCtx) {
    let app = &ctx.app;
    let bind = |act: &str, accels: &[&str]| {
        app.set_accels_for_action(&format!("app.{act}"), accels);
    };
    bind("new-card", &["<Primary>n", "<Meta>n"]);
    bind("new-list", &["<Shift><Primary>n", "<Shift><Meta>n"]);
    bind("new-smart-list", &["<Alt><Primary>n", "<Alt><Meta>n"]);
    bind("import", &["<Primary>o", "<Meta>o"]);
    bind("sync-accounts", &["<Shift><Primary>r", "<Shift><Meta>r"]);
    bind("export-pdf", &["<Primary>p", "<Meta>p"]);
    bind("settings", &["<Primary>comma", "<Meta>comma"]);
    bind("toggle-edit", &["<Primary>l", "<Meta>l"]);
    bind("focus-search", &["<Primary>f", "<Meta>f"]);
    bind("toggle-sidebar", &["<Control><Meta>s", "<Control><Shift>s"]);
    bind("toggle-last-import", &["<Alt><Primary>l", "<Alt><Meta>l"]);
    bind("next-card", &["<Primary>bracketright", "<Meta>bracketright"]);
    bind("prev-card", &["<Primary>bracketleft", "<Meta>bracketleft"]);
    bind("go-my-card", &["<Shift><Primary>m", "<Shift><Meta>m"]);
    bind("choose-image", &["<Alt><Primary>i", "<Alt><Meta>i"]);
    bind("undo", &["<Primary>z", "<Meta>z"]);
    bind("redo", &["<Shift><Primary>z", "<Shift><Meta>z"]);
    bind("close", &["<Primary>w", "<Meta>w"]);
    bind("quit", &["<Primary>q", "<Meta>q"]);

    // Escape cierra el modo edición guardando cambios (igual que OK)
    let key_ctl = gtk4::EventControllerKey::new();
    let c = ctx.clone();
    key_ctl.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape && c.state.borrow().editing {
            commit_draft_if_editing(&c);
            return gtk4::glib::Propagation::Stop;
        }
        gtk4::glib::Propagation::Proceed
    });
    ctx.window.add_controller(key_ctl);
}

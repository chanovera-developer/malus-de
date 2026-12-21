use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, EventControllerKey, Image, Justification, Label, MenuButton,
    Orientation, PackType, Popover, Scale, SearchEntry, Separator, Switch, Window, WindowControls,
    WindowHandle,
};
use libadwaita as adw;
use libadwaita::prelude::*;
use malus_de_common::i18n::{t, t_for, tf, Language};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use tracing::{info, warn};

/// Colores de etiquetas de Branches / macOS Finder (Rojo, Naranja, Amarillo, Verde, Azul, Púrpura, Gris).
const TAG_DOT_COLORS: [(f64, f64, f64); 7] = [
    (1.00, 0.37, 0.34), // Rojo
    (1.00, 0.62, 0.04), // Naranja
    (1.00, 0.84, 0.04), // Amarillo
    (0.19, 0.82, 0.35), // Verde
    (0.04, 0.52, 1.00), // Azul
    (0.75, 0.35, 0.95), // Púrpura
    (0.56, 0.56, 0.58), // Gris
];

const TAG_DOT_IDS: [&str; 7] = ["red", "orange", "yellow", "green", "blue", "purple", "gray"];

/// Estado vivo de la ventana activa de Branches sincronizado por IPC con la barra de menús.
#[derive(Debug, Clone)]
pub struct BranchesLiveState {
    pub view_mode: String,
    pub sort_by: String,
    pub use_groups: bool,
    pub sidebar_visible: bool,
    pub path_bar_visible: bool,
    pub status_bar_visible: bool,
    pub tab_bar_visible: bool,
    pub toolbar_visible: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub has_selection: bool,
    pub has_clipboard: bool,
    pub can_undo: bool,
    pub tab_count: usize,
    pub is_fullscreen: bool,
    pub view_options_visible: bool,
}

impl Default for BranchesLiveState {
    fn default() -> Self {
        let cfg = malus_de_common::config::BranchesConfig::load();
        Self {
            view_mode: "icons".to_string(),
            sort_by: "name".to_string(),
            use_groups: false,
            sidebar_visible: cfg.show_sidebar,
            path_bar_visible: cfg.show_path_bar,
            status_bar_visible: cfg.show_status_bar,
            tab_bar_visible: cfg.show_tab_bar,
            toolbar_visible: cfg.show_toolbar,
            can_go_back: false,
            can_go_forward: false,
            has_selection: false,
            has_clipboard: false,
            can_undo: false,
            tab_count: 1,
            is_fullscreen: false,
            view_options_visible: false,
        }
    }
}

thread_local! {
    static BRANCHES_LIVE_STATE: RefCell<BranchesLiveState> =
        RefCell::new(BranchesLiveState::default());
    static BRANCHES_MENU_REFRESHERS: RefCell<Vec<Box<dyn Fn(&BranchesLiveState)>>> =
        RefCell::new(Vec::new());
    static LAST_LOCAL_TOGGLE_AT: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
}

fn current_live_branches_state() -> BranchesLiveState {
    BRANCHES_LIVE_STATE.with(|cell| cell.borrow().clone())
}

fn register_branches_state_refresher<F: Fn(&BranchesLiveState) + 'static>(f: F) {
    let state = current_live_branches_state();
    f(&state);
    BRANCHES_MENU_REFRESHERS.with(|cell| {
        cell.borrow_mut().push(Box::new(f));
    });
}

fn mutate_live_branches_state(mutate: impl FnOnce(&mut BranchesLiveState)) {
    LAST_LOCAL_TOGGLE_AT.with(|cell| cell.set(Some(std::time::Instant::now())));
    let snapshot = BRANCHES_LIVE_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        mutate(&mut st);
        st.clone()
    });
    BRANCHES_MENU_REFRESHERS.with(|cell| {
        for refresher in cell.borrow().iter() {
            refresher(&snapshot);
        }
    });
}

fn sync_bar_visibility_from_config() {
    let recently_toggled = LAST_LOCAL_TOGGLE_AT.with(|cell| {
        cell.get()
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500))
    });
    if recently_toggled {
        return;
    }
    let cfg = malus_de_common::config::BranchesConfig::load();
    let snapshot = BRANCHES_LIVE_STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        st.sidebar_visible = cfg.show_sidebar;
        st.path_bar_visible = cfg.show_path_bar;
        st.status_bar_visible = cfg.show_status_bar;
        st.toolbar_visible = cfg.show_toolbar;
        st.tab_bar_visible = cfg.show_tab_bar || st.tab_count > 1;
        st.clone()
    });
    BRANCHES_MENU_REFRESHERS.with(|cell| {
        for refresher in cell.borrow().iter() {
            refresher(&snapshot);
        }
    });
}

fn send_branches_action(action: &str, arg: Option<&str>) {
    let msg = malus_de_common::ipc::IpcMessage::BranchesMenuAction {
        action: action.to_string(),
        arg: arg.map(String::from),
    };
    if let Err(err) = malus_de_common::ipc::send_ipc_message(&msg) {
        warn!("No se pudo enviar acción '{action}' a Branches: {err}");
    }
}

pub fn request_live_branches_state_sync() {
    send_branches_action("sync_state", None);
}

pub fn update_live_branches_state(state: BranchesLiveState) {
    BRANCHES_LIVE_STATE.with(|cell| {
        *cell.borrow_mut() = state.clone();
    });
    BRANCHES_MENU_REFRESHERS.with(|cell| {
        for refresher in cell.borrow().iter() {
            refresher(&state);
        }
    });
}

const BRANCHES_LOGO_SVG: &str = include_str!("../../../../data/icons/branches-logo.svg");

fn build_branches_about_icon() -> Image {
    let stream =
        gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(BRANCHES_LOGO_SVG.as_bytes()));
    if let Ok(pixbuf) =
        gtk4::gdk_pixbuf::Pixbuf::from_stream_at_scale(&stream, 192, 192, true, gio::Cancellable::NONE)
    {
        let texture = gdk::Texture::for_pixbuf(&pixbuf);
        return Image::builder()
            .paintable(&texture)
            .pixel_size(88)
            .halign(Align::Center)
            .css_classes(["branches-about-icon"])
            .build();
    }

    Image::builder()
        .icon_name("system-file-manager")
        .pixel_size(96)
        .halign(Align::Center)
        .css_classes(["branches-about-icon"])
        .build()
}

/// Determina si la ventana activa pertenece a la aplicación Branches.
pub fn is_branches_app(app_id: Option<&str>, title: Option<&str>) -> bool {
    if let Some(id) = app_id.map(str::trim).filter(|s| !s.is_empty()) {
        let lower = id.to_ascii_lowercase();
        if lower == "dev.malus.branches"
            || lower.starts_with("dev.malus.branches.")
            || lower == "malus-de-branches"
            || lower == "branches"
        {
            return true;
        }
        return false;
    }

    title
        .map(str::trim)
        .is_some_and(|t| t.eq_ignore_ascii_case("branches"))
}

/// Títulos de las categorías de la barra de menús de Branches (Finder1..Finder7).
pub fn branches_category_titles(es: bool) -> [&'static str; 6] {
    let lang = if es { Language::Es } else { Language::En };
    [
        t_for(lang, "branches_menu.cat_file"),
        t_for(lang, "branches_menu.cat_edit"),
        t_for(lang, "branches_menu.cat_view"),
        t_for(lang, "branches_menu.cat_go"),
        t_for(lang, "branches_menu.cat_window"),
        t_for(lang, "branches_menu.cat_help"),
    ]
}

/// Etiquetas esperadas en el menú de aplicación «Branches» (Finder1.png).
pub fn branches_app_menu_labels(es: bool) -> [&'static str; 7] {
    let lang = if es { Language::Es } else { Language::En };
    [
        t_for(lang, "branches_menu.app_about"),
        t_for(lang, "branches_menu.app_settings"),
        t_for(lang, "branches_menu.app_empty_trash"),
        t_for(lang, "branches_menu.app_services"),
        t_for(lang, "branches_menu.app_hide"),
        t_for(lang, "branches_menu.app_hide_others"),
        t_for(lang, "branches_menu.app_show_all"),
    ]
}

fn create_divider() -> Separator {
    let sep = Separator::new(Orientation::Horizontal);
    sep.add_css_class("menu-separator");
    sep
}

fn create_menu_item(
    icon_name: Option<&str>,
    label_text: &str,
    shortcut: Option<&str>,
    has_submenu: bool,
    enabled: bool,
) -> Button {
    let (btn, _) = crate::ui::system_menu::create_menu_item_widget(
        icon_name,
        label_text,
        shortcut,
        has_submenu,
    );
    btn.set_sensitive(enabled);
    btn
}

fn create_menu_item_with_label(
    icon_name: Option<&str>,
    label_text: &str,
    shortcut: Option<&str>,
    has_submenu: bool,
    enabled: bool,
) -> (Button, Label) {
    let (btn, lbl) = crate::ui::system_menu::create_menu_item_widget(
        icon_name,
        label_text,
        shortcut,
        has_submenu,
    );
    btn.set_sensitive(enabled);
    (btn, lbl)
}

fn create_check_menu_item_dynamic(
    checked: bool,
    icon_name: Option<&str>,
    label_text: &str,
    shortcut: Option<&str>,
    enabled: bool,
) -> (Button, Image) {
    let btn = Button::builder()
        .css_classes(["popover-menu-item"])
        .has_frame(false)
        .sensitive(enabled)
        .build();

    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();

    let check = Image::builder()
        .icon_name("object-select-symbolic")
        .pixel_size(12)
        .width_request(14)
        .valign(Align::Center)
        .opacity(if checked { 1.0 } else { 0.0 })
        .css_classes(["menu-item-icon"])
        .build();
    row.append(&check);

    if let Some(icon_id) = icon_name {
        let icon = Image::builder()
            .icon_name(icon_id)
            .pixel_size(14)
            .valign(Align::Center)
            .css_classes(["menu-item-icon"])
            .build();
        row.append(&icon);
    }

    let label = Label::builder()
        .label(label_text)
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["menu-row-label"])
        .build();
    row.append(&label);

    if let Some(sc) = shortcut {
        let sc_label = Label::builder()
            .label(sc)
            .xalign(1.0)
            .halign(Align::End)
            .css_classes(["menu-shortcut-hint"])
            .build();
        row.append(&sc_label);
    }

    btn.set_child(Some(&row));
    malus_de_ui::button::style_menu_row(&btn, 10, 4);
    (btn, check)
}

fn create_trailing_glyph_menu_item(
    icon_name: Option<&str>,
    label_text: &str,
    trailing_glyph: &str,
    enabled: bool,
) -> Button {
    create_menu_item(icon_name, label_text, Some(trailing_glyph), false, enabled)
}

fn attach_cascading_submenu(
    parent_popover: &Popover,
    menu_vbox: &GtkBox,
    trigger_btn: &Button,
    submenu_content: &GtkBox,
    tracked_submenus: &Rc<RefCell<Vec<Popover>>>,
) -> Popover {
    submenu_content.set_vexpand(false);
    submenu_content.set_valign(Align::Start);

    let sub_pop = Popover::builder()
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Right)
        .css_classes(["malus-popover-menu"])
        .build();
    sub_pop.set_offset(4, 0);
    sub_pop.set_vexpand(false);
    sub_pop.set_valign(Align::Start);
    malus_de_ui::popover::set_content(&sub_pop, submenu_content);
    sub_pop.set_offset(4, 0);
    sub_pop.set_parent(menu_vbox);
    crate::ui::theme::register_popover(&sub_pop);

    tracked_submenus.borrow_mut().push(sub_pop.clone());

    let open_submenu: Rc<dyn Fn()> = {
        let sub_w = sub_pop.downgrade();
        let btn_w = trigger_btn.downgrade();
        let vbox_w = menu_vbox.downgrade();
        let parent_w = parent_popover.downgrade();
        let subs = tracked_submenus.clone();
        Rc::new(move || {
            let (Some(sp), Some(b), Some(vb), Some(parent)) = (
                sub_w.upgrade(),
                btn_w.upgrade(),
                vbox_w.upgrade(),
                parent_w.upgrade(),
            ) else {
                return;
            };
            if !parent.is_visible() || !b.is_sensitive() {
                return;
            }
            for other in subs.borrow().iter() {
                if *other != sp && other.is_visible() {
                    other.popdown();
                }
            }
            if let Some(bounds) = b.compute_bounds(&vb) {
                let rect = gdk::Rectangle::new(
                    bounds.x().round() as i32,
                    bounds.y().round() as i32,
                    bounds.width().round().max(1.0) as i32,
                    bounds.height().round().max(1.0) as i32,
                );
                sp.set_pointing_to(Some(&rect));
            }
            if !sp.is_visible() {
                sp.popup();
            }
        })
    };

    {
        let open_click = open_submenu.clone();
        trigger_btn.connect_clicked(move |_| {
            open_click();
        });
    }

    let motion = gtk4::EventControllerMotion::new();
    {
        let open_hover = open_submenu;
        motion.connect_enter(move |_, _, _| {
            open_hover();
        });
    }
    trigger_btn.add_controller(motion);

    let sub_close = sub_pop.downgrade();
    parent_popover.connect_closed(move |_| {
        if let Some(sp) = sub_close.upgrade() {
            if sp.is_visible() {
                sp.popdown();
            }
        }
    });

    sub_pop
}

fn close_submenus_on_hover(row_btn: &Button, tracked_submenus: &Rc<RefCell<Vec<Popover>>>) {
    let subs = tracked_submenus.clone();
    let motion = gtk4::EventControllerMotion::new();
    motion.connect_enter(move |_, _, _| {
        for sub in subs.borrow().iter() {
            if sub.is_visible() {
                sub.popdown();
            }
        }
    });
    row_btn.add_controller(motion);
}

fn popdown_lifo(sub_popover: &Popover, parent_popover: &Popover) {
    if sub_popover.is_visible() {
        sub_popover.popdown();
    }
    if parent_popover.is_visible() {
        parent_popover.popdown();
    }
}

fn resolve_sibling_binary(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn spawn_branches(args: &[&str]) {
    let exe = resolve_sibling_binary("malus-de-branches");
    let wayland_display =
        std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
    let mut command = Command::new(&exe);
    malus_de_common::config::set_cursor_environment(&mut command);
    if let Err(err) = command
        .args(args)
        .env("WAYLAND_DISPLAY", &wayland_display)
        .env("GDK_BACKEND", "wayland")
        .env("GSK_RENDERER", "cairo")
        .spawn()
    {
        warn!("No se pudo lanzar malus-de-branches {:?}: {}", args, err);
    }
}

pub(crate) fn spawn_settings_panel(panel: &str) {
    let exe = resolve_sibling_binary("malus-de-settings");
    let wayland_display =
        std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
    let mut command = Command::new(&exe);
    malus_de_common::config::set_cursor_environment(&mut command);
    if let Err(err) = command
        .args(["--panel", panel])
        .env("WAYLAND_DISPLAY", &wayland_display)
        .env("GDK_BACKEND", "wayland")
        .env("GSK_RENDERER", "cairo")
        .spawn()
    {
        warn!("No se pudo lanzar malus-de-settings (--panel {}): {}", panel, err);
    }
}

fn resolve_user_dir(home: &Path, xdg_key: &str, es_name: &str, en_name: &str) -> PathBuf {
    let xdg_cfg = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".config"));
    for candidate in [
        xdg_cfg.join("user-dirs.dirs"),
        home.join(".config/user-dirs.dirs"),
    ] {
        if let Ok(content) = std::fs::read_to_string(&candidate) {
            for line in content.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix(&format!("{xdg_key}=")) {
                    let unquoted = rest.trim().trim_matches('"');
                    let resolved = if let Some(rel) = unquoted.strip_prefix("$HOME/") {
                        home.join(rel)
                    } else if unquoted == "$HOME" {
                        home.to_path_buf()
                    } else {
                        PathBuf::from(unquoted)
                    };
                    if resolved.exists() {
                        return resolved;
                    }
                }
            }
        }
    }
    let es_path = home.join(es_name);
    if es_path.exists() {
        return es_path;
    }
    let en_path = home.join(en_name);
    if en_path.exists() {
        return en_path;
    }
    es_path
}

fn trash_base_dir() -> PathBuf {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
            PathBuf::from(home).join(".local/share")
        });
    data_home.join("Trash")
}

thread_local! {
    static BRANCHES_ABOUT_WINDOW: RefCell<Option<glib::WeakRef<Window>>> =
        const { RefCell::new(None) };
}

fn about_branches_copy() -> (String, String, String, String) {
    let version = malus_de_common::BRANCHES_VERSION;
    (
        "Branches".to_string(),
        t("branches_menu.about_tagline").to_string(),
        tf("branches_menu.about_version", &[("version", version)]),
        t("branches_menu.about_copyright").to_string(),
    )
}

fn show_about_branches_dialog() {
    let existing = BRANCHES_ABOUT_WINDOW.with(|cell| {
        cell.borrow().as_ref().and_then(|w| w.upgrade())
    });
    if let Some(win) = existing {
        win.present();
        return;
    }

    let win = Window::builder()
        .title(t("branches_menu.app_about"))
        .default_width(300)
        .default_height(316)
        .resizable(false)
        .decorated(true)
        .css_classes(["branches-about-window"])
        .build();

    let sync_theme = |w: &Window| {
        if malus_de_common::config::is_dark_mode_active() {
            w.remove_css_class("light-mode");
        } else {
            w.add_css_class("light-mode");
        }
    };
    sync_theme(&win);
    {
        let win_weak = win.downgrade();
        adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(w) = win_weak.upgrade() {
                if malus_de_common::config::is_dark_mode_active() {
                    w.remove_css_class("light-mode");
                } else {
                    w.add_css_class("light-mode");
                }
            }
        });
    }

    // Barra superior CSD con los mismos controles nativos `WindowControls` que usa Branches
    // (estilizados globalmente por `windowcontrols-common.css` de Malus DE) + 3.er círculo
    // deshabilitado de maximizar para ventanas no redimensionables.
    let titlebar_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["branches-about-titlebar"])
        .hexpand(true)
        .build();

    let start_group = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(Align::Center)
        .halign(Align::Start)
        .build();
    let controls_start = WindowControls::builder()
        .side(PackType::Start)
        .valign(Align::Center)
        .build();
    let disabled_max_start = GtkBox::builder()
        .css_classes(["branches-about-btn-disabled"])
        .valign(Align::Center)
        .sensitive(false)
        .build();
    let sync_start_vis = {
        let dg = disabled_max_start.clone();
        let sg = start_group.clone();
        move |wc: &WindowControls| {
            let show = !wc.is_empty();
            wc.set_visible(show);
            dg.set_visible(show);
            sg.set_visible(show);
        }
    };
    sync_start_vis(&controls_start);
    controls_start.connect_empty_notify(sync_start_vis);
    start_group.append(&controls_start);
    start_group.append(&disabled_max_start);

    let spacer = GtkBox::builder().hexpand(true).build();

    let end_group = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(Align::Center)
        .halign(Align::End)
        .build();
    let disabled_max_end = GtkBox::builder()
        .css_classes(["branches-about-btn-disabled"])
        .valign(Align::Center)
        .sensitive(false)
        .build();
    let controls_end = WindowControls::builder()
        .side(PackType::End)
        .valign(Align::Center)
        .build();
    let sync_end_vis = {
        let dg = disabled_max_end.clone();
        let eg = end_group.clone();
        move |wc: &WindowControls| {
            let show = !wc.is_empty();
            wc.set_visible(show);
            dg.set_visible(show);
            eg.set_visible(show);
        }
    };
    sync_end_vis(&controls_end);
    controls_end.connect_empty_notify(sync_end_vis);
    end_group.append(&disabled_max_end);
    end_group.append(&controls_end);

    titlebar_row.append(&start_group);
    titlebar_row.append(&spacer);
    titlebar_row.append(&end_group);

    let titlebar_handle = WindowHandle::builder()
        .child(&titlebar_row)
        .hexpand(true)
        .build();
    win.set_titlebar(Some(&titlebar_handle));

    // Contenido centrado fiel al diálogo «Acerca del Finder» de macOS
    let (app_name, tagline, version_str, copyright_str) = about_branches_copy();

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .hexpand(true)
        .vexpand(true)
        .css_classes(["branches-about-content"])
        .build();

    let icon = build_branches_about_icon();

    let title_lbl = Label::builder()
        .label(&app_name)
        .halign(Align::Center)
        .justify(Justification::Center)
        .css_classes(["branches-about-title"])
        .build();

    let tagline_lbl = Label::builder()
        .label(&tagline)
        .halign(Align::Center)
        .justify(Justification::Center)
        .wrap(true)
        .max_width_chars(34)
        .css_classes(["branches-about-tagline"])
        .build();

    let version_lbl = Label::builder()
        .label(&version_str)
        .halign(Align::Center)
        .justify(Justification::Center)
        .css_classes(["branches-about-version"])
        .build();

    let copyright_lbl = Label::builder()
        .label(&copyright_str)
        .halign(Align::Center)
        .justify(Justification::Center)
        .wrap(true)
        .max_width_chars(36)
        .css_classes(["branches-about-copyright"])
        .build();

    content.append(&icon);
    content.append(&title_lbl);
    content.append(&tagline_lbl);
    content.append(&version_lbl);
    content.append(&copyright_lbl);

    let drag_handle = WindowHandle::builder()
        .child(&content)
        .hexpand(true)
        .vexpand(true)
        .build();
    win.set_child(Some(&drag_handle));

    // Cerrar con Escape o Ctrl+W
    let key_ctrl = EventControllerKey::new();
    {
        let w = win.downgrade();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let is_ctrl_w = mods.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::w | gdk::Key::W);
            if key == gdk::Key::Escape || is_ctrl_w {
                if let Some(win) = w.upgrade() {
                    win.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    win.connect_close_request(|_| {
        BRANCHES_ABOUT_WINDOW.with(|cell| {
            *cell.borrow_mut() = None;
        });
        glib::Propagation::Proceed
    });

    BRANCHES_ABOUT_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(win.downgrade());
    });
    win.present();
}

thread_local! {
    static BRANCHES_SETTINGS_WINDOW: RefCell<Option<glib::WeakRef<Window>>> =
        const { RefCell::new(None) };
}

#[allow(dead_code)]
fn show_branches_settings_dialog() {
    let existing = BRANCHES_SETTINGS_WINDOW.with(|cell| {
        cell.borrow().as_ref().and_then(|w| w.upgrade())
    });
    if let Some(win) = existing {
        win.present();
        return;
    }

    let cfg = malus_de_common::config::BranchesConfig::load();

    let win = Window::builder()
        .title(t("branches_menu.settings_title"))
        .default_width(360)
        .resizable(false)
        .build();

    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();

    let add_slider = |parent: &GtkBox,
                      title: &str,
                      min: f64,
                      max: f64,
                      step: f64,
                      value: f64,
                      on_change: Box<dyn Fn(u32)>| {
        let section = GtkBox::new(Orientation::Vertical, 4);
        let header = GtkBox::new(Orientation::Horizontal, 8);
        header.append(
            &Label::builder()
                .label(title)
                .halign(Align::Start)
                .hexpand(true)
                .build(),
        );
        let val_lbl = Label::builder()
            .label(format!("{} px", value.round() as u32))
            .halign(Align::End)
            .css_classes(["dim-label"])
            .build();
        header.append(&val_lbl);

        let scale = Scale::with_range(Orientation::Horizontal, min, max, step);
        malus_de_ui::range::style(&scale);
        crate::ui::control_center::disable_scale_scroll(&scale);
        scale.set_value(value);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        let val_c = val_lbl.clone();
        scale.connect_value_changed(move |s| {
            let v = s.value().round() as u32;
            val_c.set_label(&format!("{v} px"));
            on_change(v);
        });
        section.append(&header);
        section.append(&scale);
        parent.append(&section);
    };

    add_slider(
        &vbox,
        t("branches_menu.settings_icon_size"),
        malus_de_common::config::BranchesConfig::MIN_ICON_SIZE as f64,
        malus_de_common::config::BranchesConfig::MAX_ICON_SIZE as f64,
        4.0,
        cfg.icon_size as f64,
        Box::new(|v| {
            let mut c = malus_de_common::config::BranchesConfig::load();
            c.icon_size = v;
            let _ = c.save();
        }),
    );

    add_slider(
        &vbox,
        t("branches_menu.settings_grid_spacing"),
        malus_de_common::config::BranchesConfig::MIN_GRID_SPACING as f64,
        malus_de_common::config::BranchesConfig::MAX_GRID_SPACING as f64,
        2.0,
        cfg.grid_spacing as f64,
        Box::new(|v| {
            let mut c = malus_de_common::config::BranchesConfig::load();
            c.grid_spacing = v;
            let _ = c.save();
        }),
    );

    add_slider(
        &vbox,
        t("branches_menu.settings_list_icon_size"),
        malus_de_common::config::BranchesConfig::MIN_LIST_ICON_SIZE as f64,
        malus_de_common::config::BranchesConfig::MAX_LIST_ICON_SIZE as f64,
        2.0,
        cfg.list_icon_size as f64,
        Box::new(|v| {
            let mut c = malus_de_common::config::BranchesConfig::load();
            c.list_icon_size = v;
            let _ = c.save();
        }),
    );

    let hidden_row = GtkBox::new(Orientation::Horizontal, 8);
    hidden_row.append(
        &Label::builder()
            .label(t("branches_menu.settings_show_hidden"))
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    );
    let sw_hidden = Switch::builder()
        .active(cfg.show_hidden)
        .valign(Align::Center)
        .build();
    sw_hidden.connect_state_set(|_, active| {
        let mut c = malus_de_common::config::BranchesConfig::load();
        c.show_hidden = active;
        let _ = c.save();
        glib::Propagation::Proceed
    });
    hidden_row.append(&sw_hidden);
    vbox.append(&hidden_row);

    win.set_child(Some(&vbox));
    win.connect_close_request(|_| {
        BRANCHES_SETTINGS_WINDOW.with(|cell| {
            *cell.borrow_mut() = None;
        });
        glib::Propagation::Proceed
    });
    BRANCHES_SETTINGS_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(win.downgrade());
    });
    win.present();
}

fn execute_empty_trash_now() {
    info!("🗑️ [Branches Menu] Vaciando basurero...");
    let gio_ok = Command::new("gio")
        .args(["trash", "--empty"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !gio_ok {
        let trash = trash_base_dir();
        for sub in ["files", "info"] {
            if let Ok(entries) = std::fs::read_dir(trash.join(sub)) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() && !path.is_symlink() {
                        let _ = std::fs::remove_dir_all(&path);
                    } else {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }
    }
}

fn confirm_and_empty_trash() {
    let base = trash_base_dir();
    let files_dir = base.join("files");
    let count = std::fs::read_dir(&files_dir)
        .map(|iter| iter.count())
        .unwrap_or(0);

    if count == 0 {
        info!("🗑️ [Branches Menu] El basurero ya está vacío.");
        return;
    }

    if !malus_de_common::config::BranchesConfig::load().warn_before_emptying_trash {
        execute_empty_trash_now();
        return;
    }

    let count_str = count.to_string();
    let heading = t("branches_menu.empty_trash_heading");
    let body = tf("branches_menu.empty_trash_body", &[("count", &count_str)]);

    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(&body)
        .build();
    dialog.add_response("cancel", t("branches_menu.empty_trash_cancel"));
    dialog.add_response("empty", t("branches_menu.empty_trash_confirm"));
    dialog.set_response_appearance("empty", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("empty"));
    dialog.set_close_response("cancel");

    dialog.connect_response(None, move |_, response| {
        if response == "empty" {
            execute_empty_trash_now();
        }
    });

    dialog.present(None as Option<&gtk4::Window>);
}

/// Rellena el popover del nombre de la app («Branches») según `Finder1.png`:
/// - Acerca de Branches
/// - \[glifo\] Configuración... (⌘,)
/// - \[glifo\] Vaciar basurero... (⇧⌘⌫)
/// - Servicios (submenú)
/// - Ocultar Branches (⌘H)
/// - Ocultar otros (⌥⌘H)
/// - Mostrar todo (inhabilitado)
pub fn populate_branches_app_menu(
    popover: &Popover,
    content_box: &GtkBox,
    tracked_submenus: &Rc<RefCell<Vec<Popover>>>,
) {
    let labels = branches_app_menu_labels(malus_de_common::is_spanish_locale());
    content_box.set_width_request(254);

    // 1. Acerca de Branches
    let about_btn = create_menu_item(None, labels[0], None, false, true);
    close_submenus_on_hover(&about_btn, tracked_submenus);
    {
        let pop = popover.clone();
        about_btn.connect_clicked(move |_| {
            pop.popdown();
            show_about_branches_dialog();
        });
    }
    content_box.append(&about_btn);

    content_box.append(&create_divider());

    // 2. [glifo] Configuración... (⌘,)
    let settings_btn = create_menu_item(
        Some("apple-settings-symbolic"),
        labels[1],
        Some("⌘,"),
        false,
        true,
    );
    close_submenus_on_hover(&settings_btn, tracked_submenus);
    {
        let pop = popover.clone();
        settings_btn.connect_clicked(move |_| {
            pop.popdown();
            spawn_branches(&["--settings"]);
        });
    }
    content_box.append(&settings_btn);

    content_box.append(&create_divider());

    // 3. [glifo] Vaciar basurero... (⇧⌘⌫)
    let empty_trash_btn = create_menu_item(
        Some("user-trash-symbolic"),
        labels[2],
        Some("⇧⌘⌫"),
        false,
        true,
    );
    close_submenus_on_hover(&empty_trash_btn, tracked_submenus);
    {
        let pop = popover.clone();
        empty_trash_btn.connect_clicked(move |_| {
            pop.popdown();
            confirm_and_empty_trash();
        });
    }
    content_box.append(&empty_trash_btn);

    content_box.append(&create_divider());

    // 4. Submenú Servicios
    let services_btn = create_menu_item(None, labels[3], None, true, true);
    let services_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(230)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    let no_services_btn = create_menu_item(
        None,
        t("branches_menu.no_services_apply"),
        None,
        false,
        false,
    );
    services_box.append(&no_services_btn);
    services_box.append(&create_divider());
    let services_settings_btn = create_menu_item(
        None,
        t("branches_menu.services_settings"),
        None,
        false,
        true,
    );
    services_box.append(&services_settings_btn);

    content_box.append(&services_btn);
    let services_sub = attach_cascading_submenu(
        popover,
        content_box,
        &services_btn,
        &services_box,
        tracked_submenus,
    );
    {
        let sub_c = services_sub.clone();
        let pop_c = popover.clone();
        services_settings_btn.connect_clicked(move |_| {
            popdown_lifo(&sub_c, &pop_c);
            spawn_settings_panel("keyboard");
        });
    }

    content_box.append(&create_divider());

    // 5. Ocultar Branches (⌘H)
    let hide_btn = create_menu_item(None, labels[4], Some("⌘H"), false, true);
    close_submenus_on_hover(&hide_btn, tracked_submenus);
    {
        let pop = popover.clone();
        hide_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::HideActiveWindow,
            );
        });
    }
    content_box.append(&hide_btn);

    // 6. Ocultar otros (⌥⌘H)
    let hide_others_btn = create_menu_item(None, labels[5], Some("⌥⌘H"), false, true);
    close_submenus_on_hover(&hide_others_btn, tracked_submenus);
    {
        let pop = popover.clone();
        hide_others_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::HideOtherWindows,
            );
        });
    }
    content_box.append(&hide_others_btn);

    // 7. Mostrar todo (inhabilitado)
    let show_all_btn = create_menu_item(None, labels[6], None, false, false);
    content_box.append(&show_all_btn);
}

fn create_category_menu_button(title: &str, width_request: i32) -> (MenuButton, Popover, GtkBox) {
    let label = Label::builder()
        .label(title)
        .css_classes(["global-menu-item"])
        .build();

    let menu_btn = MenuButton::builder()
        .css_classes(["topbar-btn"])
        .has_frame(false)
        .always_show_arrow(false)
        .child(&label)
        .build();

    let popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(Align::Start)
        .build();
    popover.set_offset(0, 4);
    crate::ui::theme::register_popover(&popover);

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(width_request)
        .margin_top(2)
        .margin_bottom(2)
        .build();

    malus_de_ui::popover::set_content(&popover, &menu_box);

    popover.set_offset(0, 4);
    popover.connect_show(|_| {
        sync_bar_visibility_from_config();
        request_live_branches_state_sync();
    });
    menu_btn.set_popover(Some(&popover));
    (menu_btn, popover, menu_box)
}

fn create_tag_dots_row(popover: &Popover) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .margin_start(10)
        .margin_end(10)
        .margin_top(4)
        .margin_bottom(4)
        .valign(Align::Center)
        .build();

    for (idx, (r, g, b)) in TAG_DOT_COLORS.into_iter().enumerate() {
        let dot = gtk4::DrawingArea::builder()
            .content_width(14)
            .content_height(14)
            .valign(Align::Center)
            .build();
        dot.set_draw_func(move |_, cr, w, h| {
            let cx = w as f64 / 2.0;
            let cy = h as f64 / 2.0;
            let radius = (w.min(h) as f64 / 2.0) - 1.0;
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(r, g, b, 0.85);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r * 0.72, g * 0.72, b * 0.72, 0.85);
            cr.set_line_width(0.8);
            let _ = cr.stroke();
        });
        let btn = Button::builder()
            .has_frame(false)
            .child(&dot)
            .valign(Align::Center)
            .build();
        let pop = popover.clone();
        let tag_id = TAG_DOT_IDS[idx];
        btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("toggle_tag", Some(tag_id));
        });
        row.append(&btn);
    }

    row
}

/// Construye las 6 categorías de menú de Branches en la barra superior (`Finder2.png`..`Finder7.png`):
/// Archivo, Edición, Visualización, Ir, Ventana y Ayuda.
pub fn render_branches_category_menus(menus_container: &GtkBox) {
    BRANCHES_MENU_REFRESHERS.with(|cell| {
        cell.borrow_mut().clear();
    });
    let titles = branches_category_titles(malus_de_common::is_spanish_locale());

    menus_container.append(&build_file_menu(titles[0]));
    menus_container.append(&build_edit_menu(titles[1]));
    menus_container.append(&build_view_menu(titles[2]));
    menus_container.append(&build_go_menu(titles[3]));
    menus_container.append(&build_window_menu(titles[4]));
    menus_container.append(&build_help_menu(titles[5]));
    sync_bar_visibility_from_config();
    request_live_branches_state_sync();
}

// =========================================================================
// 1. Archivo (Finder2.png)
// =========================================================================
fn build_file_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 286);

    let new_win = create_menu_item(
        None,
        t("branches_menu.file_new_window"),
        Some("⌘N"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        new_win.connect_clicked(move |_| {
            pop.popdown();
            spawn_branches(&["--new-window"]);
        });
    }
    menu_box.append(&new_win);

    let new_folder = create_menu_item(
        None,
        t("branches_menu.file_new_folder"),
        Some("⇧⌘N"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        new_folder.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("new_folder", None);
        });
    }
    menu_box.append(&new_folder);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.file_new_folder_selection"),
        Some("⌃⌘N"),
        false,
        false,
    ));

    let smart_folder = create_menu_item(
        None,
        t("branches_menu.file_new_smart_folder"),
        None,
        false,
        true,
    );
    {
        let pop = popover.clone();
        smart_folder.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("new_smart_folder", None);
        });
    }
    menu_box.append(&smart_folder);

    let new_tab = create_menu_item(
        None,
        t("branches_menu.file_new_tab"),
        Some("⌘T"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        new_tab.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("new_tab", None);
        });
    }
    menu_box.append(&new_tab);

    let open_btn = create_menu_item(
        None,
        t("branches_menu.file_open"),
        Some("⌘O"),
        false,
        false,
    );
    {
        let pop = popover.clone();
        open_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("open_selected", None);
        });
        let w = open_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&open_btn);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.file_open_with"),
        None,
        true,
        false,
    ));

    let close_win = create_menu_item(
        None,
        t("branches_menu.file_close_window"),
        Some("⌘W"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        close_win.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("close_tab", None);
        });
    }
    menu_box.append(&close_win);

    menu_box.append(&create_divider());

    let get_info_btn = create_menu_item(
        None,
        t("branches_menu.file_get_info"),
        Some("⌘I"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        get_info_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("get_info", None);
        });
    }
    menu_box.append(&get_info_btn);

    for (icon, key, shortcut, action_name) in [
        (None, "branches_menu.file_rename", None, "rename"),
        (None, "branches_menu.file_compress", None, "compress"),
        (None, "branches_menu.file_duplicate", Some("⌘D"), "duplicate"),
        (None, "branches_menu.file_make_alias", Some("⌃⌘A"), "make_alias"),
        (None, "branches_menu.file_quick_look", Some("⌘Y"), "quick_look"),
    ] {
        let btn = create_menu_item(icon, t(key), shortcut, false, false);
        let pop = popover.clone();
        btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action(action_name, None);
        });
        let w = btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
        menu_box.append(&btn);
    }

    menu_box.append(&create_divider());

    let share_btn = create_menu_item(
        Some("document-send-symbolic"),
        t("branches_menu.file_share"),
        None,
        false,
        false,
    );
    {
        let pop = popover.clone();
        share_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("share", None);
        });
        let w = share_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&share_btn);

    menu_box.append(&create_menu_item(
        Some("system-users-symbolic"),
        t("branches_menu.file_manage_shared"),
        None,
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let show_orig_btn = create_menu_item(
        None,
        t("branches_menu.file_show_original"),
        Some("⌘R"),
        false,
        false,
    );
    {
        let p = popover.clone();
        show_orig_btn.connect_clicked(move |_| {
            p.popdown();
            send_branches_action("show_original", None);
        });
        let w = show_orig_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&show_orig_btn);
    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.file_add_to_dock"),
        Some("⌃⇧⌘T"),
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let trash_btn = create_menu_item(
        Some("user-trash-symbolic"),
        t("branches_menu.file_move_to_trash"),
        Some("⌘⌫"),
        false,
        false,
    );
    {
        let pop = popover.clone();
        trash_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("move_to_trash", None);
        });
        let w = trash_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&trash_btn);

    menu_box.append(&create_menu_item(
        Some("media-eject-symbolic"),
        t("branches_menu.file_eject"),
        Some("⌘E"),
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let tag_row = create_tag_dots_row(&popover);
    {
        let w = tag_row.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(r) = w.upgrade() {
                r.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&tag_row);
    menu_box.append(&create_menu_item(
        Some("tag-symbolic"),
        t("branches_menu.file_tags"),
        None,
        false,
        false,
    ));

    menu_box.append(&create_divider());

    menu_box.append(&create_menu_item(
        Some("document-print-symbolic"),
        t("branches_menu.file_print"),
        Some("⌘P"),
        false,
        false,
    ));

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

// =========================================================================
// 2. Edición (Finder3.png)
// =========================================================================
fn build_edit_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 266);
    let submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));

    let undo_btn = create_menu_item(
        None,
        t("branches_menu.edit_undo"),
        Some("⌘Z"),
        false,
        false,
    );
    close_submenus_on_hover(&undo_btn, &submenus);
    {
        let pop = popover.clone();
        undo_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("undo", None);
        });
        let w = undo_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.can_undo);
            }
        });
    }
    menu_box.append(&undo_btn);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.edit_redo"),
        Some("⇧⌘Z"),
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let cut_btn = create_menu_item(
        None,
        t("branches_menu.edit_cut"),
        Some("⌘X"),
        false,
        false,
    );
    close_submenus_on_hover(&cut_btn, &submenus);
    {
        let pop = popover.clone();
        cut_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("cut", None);
        });
        let w = cut_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&cut_btn);

    let copy_btn = create_menu_item(
        None,
        t("branches_menu.edit_copy"),
        Some("⌘C"),
        false,
        false,
    );
    close_submenus_on_hover(&copy_btn, &submenus);
    {
        let pop = popover.clone();
        copy_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("copy", None);
        });
        let w = copy_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_selection);
            }
        });
    }
    menu_box.append(&copy_btn);

    let paste_btn = create_menu_item(
        None,
        t("branches_menu.edit_paste"),
        Some("⌘V"),
        false,
        false,
    );
    close_submenus_on_hover(&paste_btn, &submenus);
    {
        let pop = popover.clone();
        paste_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("paste", None);
        });
        let w = paste_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.has_clipboard);
            }
        });
    }
    menu_box.append(&paste_btn);

    let select_all_btn = create_menu_item(
        None,
        t("branches_menu.edit_select_all"),
        Some("⌘A"),
        false,
        true,
    );
    close_submenus_on_hover(&select_all_btn, &submenus);
    {
        let pop = popover.clone();
        select_all_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("select_all", None);
        });
    }
    menu_box.append(&select_all_btn);

    menu_box.append(&create_divider());

    let clip_btn = create_menu_item(
        None,
        t("branches_menu.edit_show_clipboard"),
        None,
        false,
        true,
    );
    close_submenus_on_hover(&clip_btn, &submenus);
    {
        let pop = popover.clone();
        clip_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::ToggleClipboardHistory,
            );
        });
    }
    menu_box.append(&clip_btn);

    menu_box.append(&create_divider());

    let find_btn = create_menu_item(
        Some("system-search-symbolic"),
        t("branches_menu.edit_find"),
        Some("⌘F"),
        false,
        true,
    );
    close_submenus_on_hover(&find_btn, &submenus);
    {
        let pop = popover.clone();
        find_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("find", None);
        });
    }
    menu_box.append(&find_btn);

    menu_box.append(&create_divider());

    let writing_btn = create_menu_item(
        None,
        t("branches_menu.edit_writing_tools"),
        None,
        true,
        true,
    );
    let writing_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(230)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    writing_box.append(&create_menu_item(
        None,
        t("branches_menu.edit_show_writing_tools"),
        None,
        false,
        false,
    ));
    menu_box.append(&writing_btn);
    attach_cascading_submenu(&popover, &menu_box, &writing_btn, &writing_box, &submenus);

    menu_box.append(&create_divider());

    let autofill_btn = create_menu_item(
        Some("input-keyboard-symbolic"),
        t("branches_menu.edit_autofill"),
        None,
        true,
        true,
    );
    let autofill_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(190)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    autofill_box.append(&create_menu_item(
        None,
        t("branches_menu.edit_contacts"),
        None,
        false,
        false,
    ));
    autofill_box.append(&create_menu_item(
        None,
        t("branches_menu.edit_passwords"),
        None,
        false,
        false,
    ));
    menu_box.append(&autofill_btn);
    attach_cascading_submenu(&popover, &menu_box, &autofill_btn, &autofill_box, &submenus);

    let dictation_btn = create_trailing_glyph_menu_item(
        Some("audio-input-microphone-symbolic"),
        t("branches_menu.edit_start_dictation"),
        "🎙",
        true,
    );
    close_submenus_on_hover(&dictation_btn, &submenus);
    menu_box.append(&dictation_btn);

    let emoji_btn = create_trailing_glyph_menu_item(
        Some("face-smile-symbolic"),
        t("branches_menu.edit_emoji_symbols"),
        "🌐",
        true,
    );
    close_submenus_on_hover(&emoji_btn, &submenus);
    {
        let pop = popover.clone();
        emoji_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::ToggleEmojiPicker,
            );
        });
    }
    menu_box.append(&emoji_btn);

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

// =========================================================================
// 3. Visualización (Finder4.png)
// =========================================================================
fn build_view_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 294);
    let submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));

    for (mode_id, icon, key, shortcut) in [
        ("icons", "view-grid-symbolic", "branches_menu.view_as_icons", "⌘1"),
        ("list", "view-list-symbolic", "branches_menu.view_as_list", "⌘2"),
        ("columns", "view-dual-symbolic", "branches_menu.view_as_columns", "⌘3"),
        ("gallery", "view-paged-symbolic", "branches_menu.view_as_gallery", "⌘4"),
    ] {
        let (btn, check) = create_check_menu_item_dynamic(false, Some(icon), t(key), Some(shortcut), true);
        close_submenus_on_hover(&btn, &submenus);
        {
            let pop = popover.clone();
            btn.connect_clicked(move |_| {
                pop.popdown();
                mutate_live_branches_state(|st| st.view_mode = mode_id.to_string());
                send_branches_action("set_view_mode", Some(mode_id));
            });
            let chk_w = check.downgrade();
            register_branches_state_refresher(move |st| {
                if let Some(chk) = chk_w.upgrade() {
                    chk.set_opacity(if st.view_mode == mode_id { 1.0 } else { 0.0 });
                }
            });
        }
        menu_box.append(&btn);
    }

    menu_box.append(&create_divider());

    let (stack_btn, stack_check) = create_check_menu_item_dynamic(
        false,
        None,
        t("branches_menu.view_use_stacks"),
        Some("⌃⌘0"),
        true,
    );
    close_submenus_on_hover(&stack_btn, &submenus);
    {
        let pop = popover.clone();
        stack_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| st.use_groups = !st.use_groups);
            send_branches_action("toggle_use_groups", None);
        });
        let chk_w = stack_check.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(chk) = chk_w.upgrade() {
                chk.set_opacity(if st.use_groups { 1.0 } else { 0.0 });
            }
        });
    }
    menu_box.append(&stack_btn);

    let sort_btn = create_menu_item(
        None,
        t("branches_menu.view_sort_by"),
        None,
        true,
        true,
    );
    let sort_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(226)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    menu_box.append(&sort_btn);
    let sort_sub = attach_cascading_submenu(&popover, &menu_box, &sort_btn, &sort_box, &submenus);
    for (sort_id, key) in [
        ("name", "branches_menu.sort_name"),
        ("kind", "branches_menu.sort_kind"),
        ("date_last_opened", "branches_menu.sort_date_opened"),
        ("date_created", "branches_menu.sort_date_created"),
        ("date_modified", "branches_menu.sort_date_modified"),
        ("size", "branches_menu.sort_size"),
        ("tags", "branches_menu.sort_tags"),
    ] {
        let (item, chk) = create_check_menu_item_dynamic(false, None, t(key), None, true);
        let sub_c = sort_sub.clone();
        let pop_c = popover.clone();
        item.connect_clicked(move |_| {
            popdown_lifo(&sub_c, &pop_c);
            mutate_live_branches_state(|st| st.sort_by = sort_id.to_string());
            send_branches_action("sort_by", Some(sort_id));
        });
        let chk_w = chk.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(c) = chk_w.upgrade() {
                c.set_opacity(if st.sort_by == sort_id { 1.0 } else { 0.0 });
            }
        });
        sort_box.append(&item);
    }

    let clean_up_btn = create_menu_item(
        None,
        t("branches_menu.view_clean_up"),
        None,
        false,
        true,
    );
    close_submenus_on_hover(&clean_up_btn, &submenus);
    {
        let pop = popover.clone();
        clean_up_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("clean_up", None);
        });
    }
    menu_box.append(&clean_up_btn);

    let clean_up_by_btn = create_menu_item(
        None,
        t("branches_menu.view_clean_up_by"),
        None,
        true,
        true,
    );
    let clean_by_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(210)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    menu_box.append(&clean_up_by_btn);
    let clean_sub = attach_cascading_submenu(
        &popover,
        &menu_box,
        &clean_up_by_btn,
        &clean_by_box,
        &submenus,
    );
    for (sort_id, key) in [
        ("name", "branches_menu.sort_name"),
        ("kind", "branches_menu.sort_kind"),
        ("date_modified", "branches_menu.sort_date_modified"),
        ("date_created", "branches_menu.sort_date_created"),
        ("size", "branches_menu.sort_size"),
        ("tags", "branches_menu.sort_tags"),
    ] {
        let item = create_menu_item(None, t(key), None, false, true);
        let sub_c = clean_sub.clone();
        let pop_c = popover.clone();
        item.connect_clicked(move |_| {
            popdown_lifo(&sub_c, &pop_c);
            send_branches_action("clean_up_by", Some(sort_id));
        });
        clean_by_box.append(&item);
    }

    menu_box.append(&create_divider());

    let (tab_bar_btn, tab_bar_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_show_tab_bar"),
        Some("⇧⌘T"),
        false,
        true,
    );
    close_submenus_on_hover(&tab_bar_btn, &submenus);
    {
        let pop = popover.clone();
        tab_bar_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| {
                if st.tab_count <= 1 {
                    st.tab_bar_visible = !st.tab_bar_visible;
                }
            });
            send_branches_action("toggle_tab_bar", None);
        });
        let lbl_w = tab_bar_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.tab_bar_visible {
                    t("branches_menu.view_hide_tab_bar")
                } else {
                    t("branches_menu.view_show_tab_bar")
                });
            }
        });
    }
    menu_box.append(&tab_bar_btn);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.view_show_all_tabs"),
        Some("⇧⌘¿"),
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let (sidebar_btn, sidebar_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_hide_sidebar"),
        Some("⌃⌘S"),
        false,
        true,
    );
    close_submenus_on_hover(&sidebar_btn, &submenus);
    {
        let pop = popover.clone();
        sidebar_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| st.sidebar_visible = !st.sidebar_visible);
            send_branches_action("toggle_sidebar", None);
        });
        let lbl_w = sidebar_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.sidebar_visible {
                    t("branches_menu.view_hide_sidebar")
                } else {
                    t("branches_menu.view_show_sidebar")
                });
            }
        });
    }
    menu_box.append(&sidebar_btn);

    let preview_btn = create_menu_item(
        None,
        t("branches_menu.view_show_preview"),
        Some("⇧⌘P"),
        false,
        true,
    );
    close_submenus_on_hover(&preview_btn, &submenus);
    {
        let pop = popover.clone();
        preview_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("quick_look", None);
        });
    }
    menu_box.append(&preview_btn);

    menu_box.append(&create_divider());

    let (toolbar_btn, toolbar_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_hide_toolbar"),
        Some("⌥⌘T"),
        false,
        true,
    );
    close_submenus_on_hover(&toolbar_btn, &submenus);
    {
        let pop = popover.clone();
        toolbar_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| st.toolbar_visible = !st.toolbar_visible);
            send_branches_action("toggle_toolbar", None);
        });
        let lbl_w = toolbar_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.toolbar_visible {
                    t("branches_menu.view_hide_toolbar")
                } else {
                    t("branches_menu.view_show_toolbar")
                });
            }
        });
    }
    menu_box.append(&toolbar_btn);

    let (path_bar_btn, path_bar_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_hide_path_bar"),
        Some("⌥⌘P"),
        false,
        true,
    );
    close_submenus_on_hover(&path_bar_btn, &submenus);
    {
        let pop = popover.clone();
        path_bar_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| st.path_bar_visible = !st.path_bar_visible);
            send_branches_action("toggle_path_bar", None);
        });
        let lbl_w = path_bar_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.path_bar_visible {
                    t("branches_menu.view_hide_path_bar")
                } else {
                    t("branches_menu.view_show_path_bar")
                });
            }
        });
    }
    menu_box.append(&path_bar_btn);

    let (status_bar_btn, status_bar_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_hide_status_bar"),
        Some("⌘'"),
        false,
        true,
    );
    close_submenus_on_hover(&status_bar_btn, &submenus);
    {
        let pop = popover.clone();
        status_bar_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| st.status_bar_visible = !st.status_bar_visible);
            send_branches_action("toggle_status_bar", None);
        });
        let lbl_w = status_bar_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.status_bar_visible {
                    t("branches_menu.view_hide_status_bar")
                } else {
                    t("branches_menu.view_show_status_bar")
                });
            }
        });
    }
    menu_box.append(&status_bar_btn);

    let terminal_btn = create_menu_item(
        None,
        t("branches_menu.view_toggle_terminal"),
        Some("⌃`"),
        false,
        true,
    );
    close_submenus_on_hover(&terminal_btn, &submenus);
    {
        let pop = popover.clone();
        terminal_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("toggle_terminal", None);
        });
    }
    menu_box.append(&terminal_btn);

    menu_box.append(&create_divider());

    let customize_toolbar_btn = create_menu_item(
        None,
        t("branches_menu.view_customize_toolbar"),
        None,
        false,
        true,
    );
    close_submenus_on_hover(&customize_toolbar_btn, &submenus);
    {
        let pop = popover.clone();
        customize_toolbar_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("customize_toolbar", None);
        });
        let btn_w = customize_toolbar_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = btn_w.upgrade() {
                b.set_sensitive(st.toolbar_visible);
            }
        });
    }
    menu_box.append(&customize_toolbar_btn);

    menu_box.append(&create_divider());

    let (view_opts_btn, view_opts_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_show_view_options"),
        Some("⌘J"),
        false,
        true,
    );
    close_submenus_on_hover(&view_opts_btn, &submenus);
    {
        let pop = popover.clone();
        view_opts_btn.connect_clicked(move |_| {
            pop.popdown();
            mutate_live_branches_state(|st| {
                st.view_options_visible = !st.view_options_visible;
            });
            send_branches_action("show_view_options", None);
        });
        let lbl_w = view_opts_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(lbl) = lbl_w.upgrade() {
                lbl.set_label(if st.view_options_visible {
                    t("branches_menu.view_hide_view_options")
                } else {
                    t("branches_menu.view_show_view_options")
                });
            }
        });
    }
    menu_box.append(&view_opts_btn);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.view_show_preview_options"),
        None,
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let (fs_btn, fs_lbl) = create_menu_item_with_label(
        None,
        t("branches_menu.view_enter_full_screen"),
        Some("🌐F"),
        false,
        true,
    );
    close_submenus_on_hover(&fs_btn, &submenus);
    {
        let pop = popover.clone();
        fs_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("toggle_fullscreen", None);
        });
        let lbl_w = fs_lbl.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(l) = lbl_w.upgrade() {
                l.set_label(if st.is_fullscreen {
                    t("branches_menu.view_exit_full_screen")
                } else {
                    t("branches_menu.view_enter_full_screen")
                });
            }
        });
    }
    menu_box.append(&fs_btn);

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

// =========================================================================
// 4. Ir (Finder5.png)
// =========================================================================
fn build_go_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 286);
    let submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));

    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    let docs_path = resolve_user_dir(&home, "XDG_DOCUMENTS_DIR", "Documentos", "Documents");
    let desktop_path = resolve_user_dir(&home, "XDG_DESKTOP_DIR", "Escritorio", "Desktop");
    let downloads_path = resolve_user_dir(&home, "XDG_DOWNLOAD_DIR", "Descargas", "Downloads");
    let public_path = resolve_user_dir(&home, "XDG_PUBLICSHARE_DIR", "Público", "Public");

    let back_btn = create_menu_item(
        None,
        t("branches_menu.go_back"),
        Some("⌘{"),
        false,
        false,
    );
    close_submenus_on_hover(&back_btn, &submenus);
    {
        let pop = popover.clone();
        back_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("go_back", None);
        });
        let w = back_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.can_go_back);
            }
        });
    }
    menu_box.append(&back_btn);

    let forward_btn = create_menu_item(
        None,
        t("branches_menu.go_forward"),
        Some("⌘}"),
        false,
        false,
    );
    close_submenus_on_hover(&forward_btn, &submenus);
    {
        let pop = popover.clone();
        forward_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("go_forward", None);
        });
        let w = forward_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.can_go_forward);
            }
        });
    }
    menu_box.append(&forward_btn);

    let enclosing_btn = create_menu_item(
        None,
        t("branches_menu.go_enclosing_folder"),
        Some("⇧⌘▲"),
        false,
        true,
    );
    close_submenus_on_hover(&enclosing_btn, &submenus);
    {
        let pop = popover.clone();
        enclosing_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("go_enclosing", None);
        });
    }
    menu_box.append(&enclosing_btn);

    menu_box.append(&create_divider());

    let places: Vec<(&str, &str, &str, &str, Option<String>)> = vec![
        (
            "document-open-recent-symbolic",
            "branches_menu.go_recents",
            "⇧⌘F",
            "go_recents",
            None,
        ),
        (
            "folder-documents-symbolic",
            "branches_menu.go_documents",
            "⇧⌘O",
            "go_path",
            Some(docs_path.to_string_lossy().to_string()),
        ),
        (
            "user-desktop-symbolic",
            "branches_menu.go_desktop",
            "⇧⌘D",
            "go_path",
            Some(desktop_path.to_string_lossy().to_string()),
        ),
        (
            "folder-download-symbolic",
            "branches_menu.go_downloads",
            "⌥⌘L",
            "go_path",
            Some(downloads_path.to_string_lossy().to_string()),
        ),
        (
            "user-home-symbolic",
            "branches_menu.go_home",
            "⇧⌘H",
            "go_path",
            Some(home.to_string_lossy().to_string()),
        ),
        (
            "computer-symbolic",
            "branches_menu.go_computer",
            "⇧⌘C",
            "go_path",
            Some("/".to_string()),
        ),
        (
            "network-wireless-symbolic",
            "branches_menu.go_airdrop",
            "⇧⌘R",
            "go_malus_link",
            None,
        ),
        (
            "network-workgroup-symbolic",
            "branches_menu.go_network",
            "⇧⌘K",
            "go_path",
            Some("/mnt".to_string()),
        ),
        (
            "weather-overcast-symbolic",
            "branches_menu.go_cloud_drive",
            "⇧⌘I",
            "go_path",
            Some(home.to_string_lossy().to_string()),
        ),
        (
            "system-users-symbolic",
            "branches_menu.go_shared",
            "⇧⌘S",
            "go_path",
            Some(public_path.to_string_lossy().to_string()),
        ),
        (
            "apple-appstore-symbolic",
            "branches_menu.go_applications",
            "⇧⌘A",
            "go_applications",
            None,
        ),
        (
            "applications-utilities-symbolic",
            "branches_menu.go_utilities",
            "⇧⌘U",
            "go_applications",
            None,
        ),
    ];

    for (icon, key, shortcut, action_name, target) in places {
        let btn = create_menu_item(Some(icon), t(key), Some(shortcut), false, true);
        close_submenus_on_hover(&btn, &submenus);
        let pop = popover.clone();
        btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action(action_name, target.as_deref());
        });
        menu_box.append(&btn);
    }

    menu_box.append(&create_divider());

    let recent_folders_btn = create_menu_item(
        None,
        t("branches_menu.go_recent_folders"),
        None,
        true,
        true,
    );
    let recent_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(210)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    menu_box.append(&recent_folders_btn);
    let recent_sub = attach_cascading_submenu(
        &popover,
        &menu_box,
        &recent_folders_btn,
        &recent_box,
        &submenus,
    );

    for (icon, lbl, path) in [
        ("user-home-symbolic", t("branches_menu.go_home"), home),
        (
            "folder-documents-symbolic",
            t("branches_menu.go_documents"),
            docs_path,
        ),
        (
            "folder-download-symbolic",
            t("branches_menu.go_downloads"),
            downloads_path,
        ),
        (
            "user-desktop-symbolic",
            t("branches_menu.go_desktop"),
            desktop_path,
        ),
    ] {
        let item = create_menu_item(Some(icon), lbl, None, false, true);
        let sub_c = recent_sub.clone();
        let pop_c = popover.clone();
        let target = path.to_string_lossy().to_string();
        item.connect_clicked(move |_| {
            popdown_lifo(&sub_c, &pop_c);
            send_branches_action("go_path", Some(target.as_str()));
        });
        recent_box.append(&item);
    }
    recent_box.append(&create_divider());
    recent_box.append(&create_menu_item(
        None,
        t("branches_menu.go_clear_menu"),
        None,
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let go_folder_btn = create_menu_item(
        None,
        t("branches_menu.go_to_folder"),
        Some("⇧⌘G"),
        false,
        true,
    );
    close_submenus_on_hover(&go_folder_btn, &submenus);
    {
        let pop = popover.clone();
        go_folder_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("go_to_folder", None);
        });
    }
    menu_box.append(&go_folder_btn);

    let connect_srv_btn = create_menu_item(
        None,
        t("branches_menu.go_connect_server"),
        Some("⌘K"),
        false,
        true,
    );
    close_submenus_on_hover(&connect_srv_btn, &submenus);
    {
        let pop = popover.clone();
        connect_srv_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("connect_server", None);
        });
    }
    menu_box.append(&connect_srv_btn);

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

// =========================================================================
// 5. Ventana (Finder6.png)
// =========================================================================
fn build_window_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 286);
    let submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));

    let min_btn = create_menu_item(
        None,
        t("branches_menu.win_minimize"),
        Some("⌘M"),
        false,
        true,
    );
    close_submenus_on_hover(&min_btn, &submenus);
    {
        let pop = popover.clone();
        min_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::HideActiveWindow,
            );
        });
    }
    menu_box.append(&min_btn);

    let zoom_btn = create_menu_item(
        None,
        t("branches_menu.win_zoom"),
        None,
        false,
        true,
    );
    close_submenus_on_hover(&zoom_btn, &submenus);
    {
        let pop = popover.clone();
        zoom_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("zoom", None);
        });
    }
    menu_box.append(&zoom_btn);
    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.win_fill"),
        Some("⌃🌐F"),
        false,
        false,
    ));
    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.win_center"),
        Some("⌃🌐C"),
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let move_resize_btn = create_menu_item(
        Some("sidebar-show-right-symbolic"),
        t("branches_menu.win_move_resize"),
        None,
        true,
        true,
    );
    let move_resize_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(196)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    menu_box.append(&move_resize_btn);
    let move_sub = attach_cascading_submenu(
        &popover,
        &menu_box,
        &move_resize_btn,
        &move_resize_box,
        &submenus,
    );
    for key in [
        "branches_menu.win_left",
        "branches_menu.win_right",
        "branches_menu.win_top",
        "branches_menu.win_bottom",
    ] {
        let item = create_menu_item(None, t(key), None, false, true);
        let sub_c = move_sub.clone();
        let pop_c = popover.clone();
        item.connect_clicked(move |_| {
            popdown_lifo(&sub_c, &pop_c);
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::ToggleSnapLayouts,
            );
        });
        move_resize_box.append(&item);
    }

    menu_box.append(&create_menu_item(
        Some("view-dual-symbolic"),
        t("branches_menu.win_fullscreen_tile"),
        None,
        true,
        false,
    ));

    menu_box.append(&create_divider());

    let bring_front_btn = create_menu_item(
        None,
        t("branches_menu.win_bring_all_front"),
        None,
        false,
        true,
    );
    close_submenus_on_hover(&bring_front_btn, &submenus);
    {
        let pop = popover.clone();
        bring_front_btn.connect_clicked(move |_| {
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::ActivateApp {
                    app_id: "dev.malus.Branches".to_string(),
                },
            );
        });
    }
    menu_box.append(&bring_front_btn);

    let cycle_btn = create_menu_item(
        None,
        t("branches_menu.win_cycle_windows"),
        Some("⌘<"),
        false,
        true,
    );
    close_submenus_on_hover(&cycle_btn, &submenus);
    menu_box.append(&cycle_btn);

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.win_remove_from_set"),
        None,
        false,
        false,
    ));

    menu_box.append(&create_divider());

    let prev_tab_btn = create_menu_item(
        None,
        t("branches_menu.win_prev_tab"),
        Some("⌃⇧⇥"),
        false,
        false,
    );
    close_submenus_on_hover(&prev_tab_btn, &submenus);
    {
        let pop = popover.clone();
        prev_tab_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("prev_tab", None);
        });
        let w = prev_tab_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.tab_count > 1);
            }
        });
    }
    menu_box.append(&prev_tab_btn);

    let next_tab_btn = create_menu_item(
        None,
        t("branches_menu.win_next_tab"),
        Some("⌃⇥"),
        false,
        false,
    );
    close_submenus_on_hover(&next_tab_btn, &submenus);
    {
        let pop = popover.clone();
        next_tab_btn.connect_clicked(move |_| {
            pop.popdown();
            send_branches_action("next_tab", None);
        });
        let w = next_tab_btn.downgrade();
        register_branches_state_refresher(move |st| {
            if let Some(b) = w.upgrade() {
                b.set_sensitive(st.tab_count > 1);
            }
        });
    }
    menu_box.append(&next_tab_btn);
    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.win_move_tab_new_win"),
        None,
        false,
        false,
    ));
    let merge_win_btn = create_menu_item(
        None,
        t("branches_menu.win_merge_all_windows"),
        None,
        true,
        false,
    );
    {
        let p = popover.clone();
        merge_win_btn.connect_clicked(move |_| {
            p.popdown();
            send_branches_action("merge_all_windows", None);
        });
    }
    menu_box.append(&merge_win_btn);

    menu_box.append(&create_divider());

    menu_box.append(&create_menu_item(
        None,
        t("branches_menu.win_show_progress"),
        None,
        false,
        false,
    ));

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

// =========================================================================
// 6. Ayuda (Finder7.png)
// =========================================================================
fn build_help_menu(title: &str) -> MenuButton {
    let (menu_btn, popover, menu_box) = create_category_menu_button(title, 286);

    let search_entry = SearchEntry::builder()
        .placeholder_text(t("branches_menu.help_search_placeholder"))
        .css_classes(["help-menu-search"])
        .hexpand(true)
        .margin_top(2)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();
    {
        let pop = popover.clone();
        search_entry.connect_activate(move |entry| {
            entry.set_text("");
            pop.popdown();
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::ToggleCanopy,
            );
        });
    }
    menu_box.append(&search_entry);

    let manual_btn = create_menu_item(
        Some("help-contents-symbolic"),
        t("branches_menu.help_user_guide"),
        Some("⌘?"),
        false,
        true,
    );
    {
        let pop = popover.clone();
        manual_btn.connect_clicked(move |_| {
            pop.popdown();
            show_about_branches_dialog();
        });
    }
    menu_box.append(&manual_btn);

    let tips_btn = create_menu_item(
        Some("weather-clear-symbolic"),
        t("branches_menu.help_tips"),
        None,
        false,
        true,
    );
    {
        let pop = popover.clone();
        tips_btn.connect_clicked(move |_| {
            pop.popdown();
            spawn_settings_panel("about");
        });
    }
    menu_box.append(&tips_btn);

    crate::ui::theme::apply_theme_to_popover(&popover, crate::ui::theme::is_dark_mode_enabled());
    menu_btn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_branches_app_ids_without_false_positives() {
        assert!(is_branches_app(Some("dev.malus.Branches"), None));
        assert!(is_branches_app(Some("dev.malus.Branches.Info"), Some("Foto.png")));
        assert!(is_branches_app(Some("malus-de-branches"), None));
        assert!(is_branches_app(None, Some("Branches")));
        assert!(!is_branches_app(Some("firefox"), Some("git branches")));
        assert!(!is_branches_app(Some("org.gnome.Nautilus"), Some("Archivos")));
        assert!(!is_branches_app(None, None));
    }

    #[test]
    fn branches_app_menu_and_categories_match_finder_spec() {
        assert_eq!(
            branches_app_menu_labels(true),
            [
                "Acerca de Branches",
                "Configuración...",
                "Vaciar basurero...",
                "Servicios",
                "Ocultar Branches",
                "Ocultar otros",
                "Mostrar todo",
            ]
        );
        assert_eq!(
            branches_category_titles(true),
            ["Archivo", "Edición", "Visualización", "Ir", "Ventana", "Ayuda"]
        );
    }

    #[test]
    fn about_branches_copy_includes_title_tagline_version_and_copyright() {
        let (title, tagline, version, copyright) = about_branches_copy();
        assert_eq!(title, "Branches");
        assert!(!tagline.is_empty());
        assert!(version.contains(malus_de_common::BRANCHES_VERSION));
        assert!(copyright.contains("Malus DE"));
    }
}

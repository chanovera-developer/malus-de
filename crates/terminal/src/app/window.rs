//! Ventana principal de Malus Terminal: cabecera Liquid Glass con semáforos y pestañas con
//! marquesina, paneles divididos (`⌘D` / `⇧⌘D`), búsqueda `⌘F` en la propia cabecera, monitor de tema del
//! sistema, notificaciones de comandos largos y aviso modal al cerrar procesos activos.

use crate::app::canvas::{PaneMetadata, TerminalPane};
use crate::app::menu::{TerminalMenuExport, TerminalMenuState};
use crate::app::prefs_window::open_preferences_window;
use crate::app::tab_bar::MarqueeTab;
use gtk4::gdk::{Key, ModifierType};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, DrawingArea, Entry,
    EventControllerKey, Image, Label, Orientation, Overlay, PackType, Paned, PolicyType,
    PropagationPhase, Revealer, RevealerTransitionType, ScrolledWindow, Stack, WindowControls,
    WindowHandle,
};
use malus_de_common::config::DesktopDockConfig;
use malus_de_ui::button::{self, Look};
use malus_de_ui::glass;
use malus_de_ui::tokens::radius;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use terminal_core::emulator::CommandCompletion;
use terminal_core::history::HistoryStore;
use terminal_core::marquee::format_tab_title;
use terminal_core::profile::{ResolvedTheme, TerminalConfig};
use terminal_core::syntax::SystemCommandResolver;

struct TabEntry {
    id: u64,
    stack_name: String,
    tab_widget: Rc<MarqueeTab>,
    root_box: GtkBox,
    panes: Vec<Rc<TerminalPane>>,
    active_pane_idx: usize,
    last_meta: PaneMetadata,
}

pub struct TerminalWindow {
    window: ApplicationWindow,
    app: Application,
    tabs_box: GtkBox,
    tabs_scroll: ScrolledWindow,
    new_tab_btn: Button,
    stack: Stack,
    backdrop: DrawingArea,
    header_bg: GtkBox,
    search_revealer: Revealer,
    search_entry: Entry,
    search_count_label: Label,
    tabs: Rc<RefCell<Vec<TabEntry>>>,
    active_tab_id: Rc<Cell<u64>>,
    next_tab_id: Rc<Cell<u64>>,
    config: Rc<RefCell<TerminalConfig>>,
    theme: Rc<RefCell<ResolvedTheme>>,
    history: Rc<RefCell<HistoryStore>>,
    resolver: Rc<SystemCommandResolver>,
    menu_export: Rc<TerminalMenuExport>,
    header_css_provider: gtk4::CssProvider,
    appearance_monitors: RefCell<Vec<gio::FileMonitor>>,
    interface_settings: RefCell<Option<gio::Settings>>,
    force_close: Rc<Cell<bool>>,
}

thread_local! {
    static OPEN_WINDOWS: RefCell<Vec<Weak<TerminalWindow>>> = const { RefCell::new(Vec::new()) };
}

impl TerminalWindow {
    /// Abre otra ventana, o una pestaña de la activa si así se eligió en «Escritorio y Dock».
    pub fn open(
        app: &Application,
        dir: PathBuf,
        profile: Option<String>,
        history: Rc<RefCell<HistoryStore>>,
        resolver: Rc<SystemCommandResolver>,
    ) {
        let active = app.active_window().and_then(|active| {
            OPEN_WINDOWS
                .with_borrow(|open| open.iter().filter_map(Weak::upgrade).find(|w| *w.window.upcast_ref::<gtk4::Window>() == active))
        });
        match active {
            Some(tw) if DesktopDockConfig::load().opens_in_tab(tw.window.is_fullscreen()) => {
                tw.add_tab(dir);
                tw.window.present();
            }
            _ => {
                Self::new(app, dir, profile, history, resolver);
            }
        }
    }

    pub fn new(
        app: &Application,
        initial_dir: PathBuf,
        profile_override: Option<String>,
        history: Rc<RefCell<HistoryStore>>,
        resolver: Rc<SystemCommandResolver>,
    ) -> Rc<Self> {
        let mut cfg = TerminalConfig::load();
        if let Some(pid) = profile_override {
            cfg.profile_id = pid;
        }
        let theme = resolve_current_theme(&cfg);
        let config = Rc::new(RefCell::new(cfg));
        let theme_rc = Rc::new(RefCell::new(theme));

        let window = ApplicationWindow::builder()
            .application(app)
            .title("Terminal")
            .default_width(900)
            .default_height(580)
            .width_request(420)
            .height_request(260)
            .decorated(true)
            .resizable(true)
            .css_classes(["malus-terminal-window"])
            .build();
        // Ocultar la barra CSD tradicional preservando los bordes interactivos de redimensión
        let dummy_titlebar = GtkBox::builder().visible(false).build();
        window.set_titlebar(Some(&dummy_titlebar));

        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .css_classes(["malus-terminal-root"])
            .build();

        // Cabecera: solo el semáforo. Las pestañas y su «+» salen a partir de la segunda; lo demás
        // está en el menú global y en los atajos.
        let header_bg = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .css_classes(["malus-terminal-header"])
            .build();
        let controls_start = WindowControls::builder()
            .side(PackType::Start)
            .valign(Align::Center)
            .build();
        controls_start.set_visible(!controls_start.is_empty());
        controls_start.connect_empty_notify(|wc| wc.set_visible(!wc.is_empty()));
        header_bg.append(&controls_start);

        let tabs_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .hexpand(false)
            .valign(Align::Center)
            .css_classes(["malus-terminal-tabs"])
            .build();
        // Si no caben todas (o la búsqueda les quita sitio), se desplazan en vez de ensanchar la ventana.
        let tabs_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::External)
            .vscrollbar_policy(PolicyType::Never)
            .propagate_natural_width(true)
            .valign(Align::Center)
            .child(&tabs_box)
            .build();
        header_bg.append(&tabs_scroll);

        let new_tab_icon = Image::from_icon_name("list-add-symbolic");
        new_tab_icon.set_pixel_size(14);
        let new_tab_btn = Button::builder()
            .child(&new_tab_icon)
            .has_frame(false)
            .can_focus(false)
            .tooltip_text("Nueva pestaña (⌘T)")
            .valign(Align::Center)
            .build();
        button::style(&new_tab_btn, Look::Icon, 6, 5);
        header_bg.append(&new_tab_btn);

        let drag_spacer = GtkBox::builder()
            .hexpand(true)
            .vexpand(false)
            .build();
        header_bg.append(&drag_spacer);

        // Búsqueda (⌘F): Intro y ⇧Intro recorren los resultados; Esc la cierra.
        let search_icon = Image::from_icon_name("system-search-symbolic");
        search_icon.set_pixel_size(14);
        let search_entry = Entry::builder()
            .placeholder_text("Buscar")
            .hexpand(true)
            .css_classes(["malus-terminal-search-entry"])
            .build();
        let search_count_label = Label::builder()
            .css_classes(["malus-terminal-search-count"])
            .build();
        let search_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(7)
            .margin_start(10)
            .margin_end(11)
            .build();
        search_row.append(&search_icon);
        search_row.append(&search_entry);
        search_row.append(&search_count_label);
        let search_field = glass::input_shell(&search_row, 30, Some(radius::FIELD));
        search_field.set_width_request(230);
        let search_revealer = Revealer::builder()
            .transition_type(RevealerTransitionType::SlideLeft)
            .transition_duration(150)
            .reveal_child(false)
            .hexpand(false)
            .valign(Align::Center)
            .child(&search_field)
            .build();
        header_bg.append(&search_revealer);

        let controls_end = WindowControls::builder()
            .side(PackType::End)
            .valign(Align::Center)
            .build();
        controls_end.set_visible(!controls_end.is_empty());
        controls_end.connect_empty_notify(|wc| wc.set_visible(!wc.is_empty()));
        header_bg.append(&controls_end);

        let handle = WindowHandle::builder().child(&header_bg).build();
        root.append(&handle);

        let stack = Stack::builder()
            .hexpand(true)
            .vexpand(true)
            .transition_type(gtk4::StackTransitionType::None)
            .build();
        root.append(&stack);

        // Fondo Liquid Glass unificado para toda la ventana (barra de título + cuerpo sin separación)
        let backdrop = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .build();
        {
            let theme_bg = theme_rc.clone();
            let cfg_bg = config.clone();
            backdrop.set_draw_func(move |_, cr, w, h| {
                let theme = theme_bg.borrow().clone();
                let cfg = cfg_bg.borrow().clone();
                let (br, bg, bb) = theme.palette.bg.as_f64();

                cr.save().ok();
                cr.set_operator(gtk4::cairo::Operator::Source);
                cr.set_source_rgba(br, bg, bb, theme.bg_alpha);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
                cr.restore().ok();

                if theme.blur_active
                    && theme.bg_alpha < 0.99
                    && cfg.profile_id == "auto"
                    && cfg.custom_bg.is_none()
                    && malus_de_common::config::load_tint_windows_with_wallpaper()
                {
                    let (ar, ag, ab) = malus_de_common::config::resolve_accent_color_rgb(
                        malus_de_common::config::load_accent_color_index(),
                    );
                    cr.set_source_rgba(ar, ag, ab, 0.085);
                    cr.rectangle(0.0, 0.0, w as f64, h as f64);
                    let _ = cr.fill();
                }
            });
        }
        let window_overlay = Overlay::builder()
            .child(&backdrop)
            .hexpand(true)
            .vexpand(true)
            .build();
        window_overlay.add_overlay(&root);
        window_overlay.set_measure_overlay(&root, true);

        window.set_child(Some(&window_overlay));

        let menu_export = Rc::new(TerminalMenuExport::new());
        let header_css_provider = gtk4::CssProvider::new();
        if let Some(display) = gtk4::gdk::Display::default() {
            gtk4::style_context_add_provider_for_display(
                &display,
                &header_css_provider,
                gtk4::STYLE_PROVIDER_PRIORITY_USER + 6,
            );
        }

        let tw = Rc::new(Self {
            window: window.clone(),
            app: app.clone(),
            tabs_box,
            tabs_scroll,
            new_tab_btn: new_tab_btn.clone(),
            stack,
            backdrop,
            header_bg,
            search_revealer,
            search_entry: search_entry.clone(),
            search_count_label,
            tabs: Rc::new(RefCell::new(Vec::new())),
            active_tab_id: Rc::new(Cell::new(0)),
            next_tab_id: Rc::new(Cell::new(1)),
            config,
            theme: theme_rc,
            history,
            resolver,
            menu_export,
            header_css_provider,
            appearance_monitors: RefCell::new(Vec::new()),
            interface_settings: RefCell::new(None),
            force_close: Rc::new(Cell::new(false)),
        });

        {
            let tw_c = tw.clone();
            new_tab_btn.connect_clicked(move |_| {
                let dir = tw_c.active_cwd();
                tw_c.add_tab(dir);
            });
        }

        {
            let weak = Rc::downgrade(&tw);
            tw.tabs_scroll.hadjustment().connect_changed(move |_| {
                // Una pestaña recién creada aún no tiene sitio asignado: después de colocarla.
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(tw) = weak.upgrade() {
                        tw.scroll_to_active_tab();
                    }
                });
            });
        }

        // Búsqueda ⌘F
        {
            let tw_c = tw.clone();
            search_entry.connect_changed(move |_| tw_c.run_search());
        }
        {
            let tw_c = tw.clone();
            let keys = EventControllerKey::new();
            keys.set_propagation_phase(PropagationPhase::Capture);
            keys.connect_key_pressed(move |_, key, _, mods| {
                if !matches!(key, Key::Return | Key::KP_Enter | Key::ISO_Enter) {
                    return glib::Propagation::Proceed;
                }
                let back = mods.contains(ModifierType::SHIFT_MASK);
                if let Some(pane) = tw_c.active_pane() {
                    tw_c.show_search_count(pane.step_search(if back { -1 } else { 1 }));
                }
                glib::Propagation::Stop
            });
            search_entry.add_controller(keys);
        }

        // Atajos de ventana
        tw.setup_shortcuts();
        tw.setup_window_focus_and_close();
        tw.setup_appearance_monitor();
        tw.setup_global_menu();
        tw.apply_header_tint();

        OPEN_WINDOWS.with_borrow_mut(|open| {
            open.retain(|w| w.strong_count() > 0);
            open.push(Rc::downgrade(&tw));
        });
        tw.add_tab(initial_dir);
        window.present();
        tw
    }

    fn setup_shortcuts(self: &Rc<Self>) {
        let keys = EventControllerKey::new();
        keys.set_propagation_phase(PropagationPhase::Capture);
        let tw = self.clone();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let super_mod = mods.intersects(ModifierType::SUPER_MASK | ModifierType::META_MASK);
            let ctrl = mods.contains(ModifierType::CONTROL_MASK);
            let shift = mods.contains(ModifierType::SHIFT_MASK);

            if key == Key::Escape && tw.search_revealer.reveals_child() {
                tw.close_search();
                return glib::Propagation::Stop;
            }
            let search_focused = tw.search_entry.has_focus();
            if !search_focused {
                if (ctrl && shift && matches!(key, Key::c | Key::C))
                    || (super_mod && !ctrl && matches!(key, Key::c | Key::C))
                {
                    if let Some(pane) = tw.active_pane() {
                        if pane.copy_selection() {
                            return glib::Propagation::Stop;
                        }
                    }
                }
                if (ctrl && shift && matches!(key, Key::v | Key::V))
                    || (super_mod && !ctrl && matches!(key, Key::v | Key::V))
                {
                    if let Some(pane) = tw.active_pane() {
                        pane.paste_clipboard();
                        return glib::Propagation::Stop;
                    }
                }
                if (ctrl && shift && matches!(key, Key::a | Key::A))
                    || (super_mod && !ctrl && matches!(key, Key::a | Key::A))
                {
                    if let Some(pane) = tw.active_pane() {
                        pane.select_all();
                        return glib::Propagation::Stop;
                    }
                }
            }
            if (super_mod && !ctrl && matches!(key, Key::t | Key::T))
                || (ctrl && shift && matches!(key, Key::t | Key::T))
            {
                let dir = tw.active_cwd();
                tw.add_tab(dir);
                return glib::Propagation::Stop;
            }
            if (super_mod && !ctrl && matches!(key, Key::w | Key::W))
                || (ctrl && shift && matches!(key, Key::w | Key::W))
            {
                tw.close_active_pane_or_tab();
                return glib::Propagation::Stop;
            }
            if (super_mod && !ctrl && !shift && matches!(key, Key::d | Key::D))
                || (ctrl && shift && matches!(key, Key::d | Key::D))
            {
                tw.split_active_pane(Orientation::Horizontal);
                return glib::Propagation::Stop;
            }
            if super_mod && shift && matches!(key, Key::d | Key::D) {
                tw.split_active_pane(Orientation::Vertical);
                return glib::Propagation::Stop;
            }
            if (super_mod && !ctrl && matches!(key, Key::f | Key::F))
                || (ctrl && shift && matches!(key, Key::f | Key::F))
            {
                tw.open_search();
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && key == Key::comma {
                tw.open_prefs();
                return glib::Propagation::Stop;
            }
            if (super_mod && !ctrl && matches!(key, Key::n | Key::N))
                || (ctrl && shift && matches!(key, Key::n | Key::N))
            {
                let dir = tw.active_cwd();
                TerminalWindow::open(&tw.app, dir, None, tw.history.clone(), tw.resolver.clone());
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && matches!(key, Key::plus | Key::equal | Key::KP_Add) {
                tw.adjust_font_size(1.0);
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && matches!(key, Key::minus | Key::KP_Subtract) {
                tw.adjust_font_size(-1.0);
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && key == Key::_0 {
                tw.reset_font_size();
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && key == Key::bracketleft {
                tw.step_tab(-1);
                return glib::Propagation::Stop;
            }
            if super_mod && !ctrl && key == Key::bracketright {
                tw.step_tab(1);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(keys);
    }

    fn setup_window_focus_and_close(self: &Rc<Self>) {
        let tw_f = self.clone();
        self.window.connect_is_active_notify(move |w| {
            let active = w.is_active();
            let widgets: Vec<Rc<MarqueeTab>> = tw_f
                .tabs
                .borrow()
                .iter()
                .map(|t| t.tab_widget.clone())
                .collect();
            for tab_widget in widgets {
                tab_widget.set_window_focused(active);
            }
            if active {
                publish_terminal_graft_cwd(&tw_f.active_cwd());
            }
        });

        let tw_c = self.clone();
        self.window.connect_close_request(move |_| {
            if tw_c.force_close.get() {
                tw_c.shutdown_all_panes();
                return glib::Propagation::Proceed;
            }
            let active_proc: Option<String> = tw_c
                .tabs
                .borrow()
                .iter()
                .flat_map(|t| t.panes.iter())
                .find(|p| p.has_active_job())
                .and_then(|p| p.metadata().fg_process);

            if let Some(proc_name) = active_proc {
                tw_c.show_close_confirmation(&proc_name);
                return glib::Propagation::Stop;
            }
            tw_c.shutdown_all_panes();
            glib::Propagation::Proceed
        });
    }

    fn show_close_confirmation(self: &Rc<Self>, proc_name: &str) {
        let dialog = gtk4::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .decorated(false)
            .resizable(false)
            .default_width(360)
            .css_classes(["malus-terminal-prefs"])
            .build();
        let box_v = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_start(20)
            .margin_end(20)
            .margin_top(20)
            .margin_bottom(18)
            .build();
        let heading = Label::builder()
            .label("¿Cerrar la ventana de Terminal?")
            .halign(Align::Start)
            .css_classes(["malus-terminal-prefs-title"])
            .build();
        let body = Label::builder()
            .label(&format!(
                "El proceso «{proc_name}» sigue ejecutándose. Si cierras ahora, se terminará."
            ))
            .halign(Align::Start)
            .wrap(true)
            .build();
        let actions = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::End)
            .build();
        let cancel_btn = Button::with_label("Cancelar");
        button::style(&cancel_btn, Look::Soft, 12, 6);
        let close_btn = Button::with_label("Cerrar de todos modos");
        button::style(&close_btn, Look::Soft, 12, 6);

        let d_cancel = dialog.clone();
        cancel_btn.connect_clicked(move |_| d_cancel.close());

        let tw_close = self.clone();
        let d_ok = dialog.clone();
        close_btn.connect_clicked(move |_| {
            tw_close.force_close.set(true);
            d_ok.close();
            tw_close.window.close();
        });

        actions.append(&cancel_btn);
        actions.append(&close_btn);
        box_v.append(&heading);
        box_v.append(&body);
        box_v.append(&actions);
        dialog.set_child(Some(&box_v));
        dialog.present();
    }

    fn setup_appearance_monitor(self: &Rc<Self>) {
        // 1. GSettings aislado de Malus DE (`org.gnome.desktop.interface::color-scheme`)
        let has_interface_schema = gio::SettingsSchemaSource::default()
            .and_then(|src| src.lookup("org.gnome.desktop.interface", true))
            .is_some();
        if has_interface_schema {
            let settings = gio::Settings::new("org.gnome.desktop.interface");
            let tw_w = Rc::downgrade(self);
            settings.connect_changed(Some("color-scheme"), move |_, _| {
                if let Some(tw) = tw_w.upgrade() {
                    tw.reload_theme_and_config();
                }
            });
            *self.interface_settings.borrow_mut() = Some(settings);
        }

        // 2. Monitores de archivos de configuración (apariencia, keyfile GSettings y gtk-4.0/settings.ini)
        let malus_cfg_dir = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                PathBuf::from(home).join(".config/malus-de")
            });
        let watched_paths = [
            malus_de_common::config::appearance_settings_path(),
            malus_cfg_dir.join("glib-2.0/settings/keyfile"),
            malus_cfg_dir.join("gtk-4.0/settings.ini"),
        ];
        let mut monitors = Vec::new();
        for path in watched_paths {
            let file = gio::File::for_path(&path);
            if let Ok(mon) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                let tw_w = Rc::downgrade(self);
                mon.connect_changed(move |_, _, _, _| {
                    if let Some(tw) = tw_w.upgrade() {
                        tw.reload_theme_and_config();
                    }
                });
                monitors.push(mon);
            }
        }
        *self.appearance_monitors.borrow_mut() = monitors;
    }

    fn setup_global_menu(self: &Rc<Self>) {
        let tw_w = Rc::downgrade(self);
        self.sync_menu_state();
        self.menu_export.start(Rc::new(move |act| {
            let Some(tw) = tw_w.upgrade() else {
                return;
            };
            if let Some(pid) = act.strip_prefix("profile:") {
                {
                    let mut c = tw.config.borrow_mut();
                    c.profile_id = pid.to_string();
                    if pid == "auto" {
                        c.theme_mode = terminal_core::profile::ThemeMode::System;
                    }
                    c.custom_bg = None;
                    c.custom_fg = None;
                    let _ = c.save();
                }
                tw.reload_theme_and_config();
                return;
            }
            match act.as_str() {
                "prefs" => tw.open_prefs(),
                "quit" => tw.app.quit(),
                "new-window" => {
                    let dir = tw.active_cwd();
                    TerminalWindow::open(&tw.app, dir, None, tw.history.clone(), tw.resolver.clone());
                }
                "new-tab" => {
                    let dir = tw.active_cwd();
                    tw.add_tab(dir);
                }
                "split-h" => tw.split_active_pane(Orientation::Horizontal),
                "split-v" => tw.split_active_pane(Orientation::Vertical),
                "close-pane" => tw.close_active_pane_or_tab(),
                "copy" => {
                    if let Some(p) = tw.active_pane() {
                        p.copy_selection();
                    }
                }
                "paste" => {
                    if let Some(p) = tw.active_pane() {
                        p.paste_clipboard();
                    }
                }
                "find" => tw.open_search(),
                "clear" => {
                    if let Some(p) = tw.active_pane() {
                        p.clear_screen();
                    }
                }
                "zoom-in" => tw.adjust_font_size(1.0),
                "zoom-out" => tw.adjust_font_size(-1.0),
                "zoom-reset" => tw.reset_font_size(),
                "toggle-suggest" => {
                    let mut c = tw.config.borrow_mut();
                    c.autosuggestions_enabled = !c.autosuggestions_enabled;
                    let _ = c.save();
                    drop(c);
                    tw.reload_theme_and_config();
                }
                "toggle-syntax" => {
                    let mut c = tw.config.borrow_mut();
                    c.syntax_highlighting_enabled = !c.syntax_highlighting_enabled;
                    let _ = c.save();
                    drop(c);
                    tw.reload_theme_and_config();
                }
                "toggle-marquee" => {
                    let mut c = tw.config.borrow_mut();
                    c.marquee_enabled = !c.marquee_enabled;
                    let _ = c.save();
                    drop(c);
                    tw.reload_theme_and_config();
                }
                _ => {}
            }
        }));
    }

    fn sync_menu_state(&self) {
        let c = self.config.borrow();
        self.menu_export.set_state(TerminalMenuState {
            active_profile_id: c.profile_id.clone(),
            autosuggestions: c.autosuggestions_enabled,
            syntax_highlighting: c.syntax_highlighting_enabled,
            marquee: c.marquee_enabled,
        });
    }

    fn apply_header_tint(&self) {
        let th = self.theme.borrow();
        let (fr, fg, fb) = th.palette.fg.as_f64();
        let css = format!(
            ".malus-terminal-header {{ \
                background-color: transparent; \
                color: rgb({}, {}, {}); \
                border-bottom: none; \
             }}",
            (fr * 255.0) as u8,
            (fg * 255.0) as u8,
            (fb * 255.0) as u8,
        );
        self.header_css_provider.load_from_string(&css);
        self.backdrop.queue_draw();
        let _ = &self.header_bg;
    }

    pub fn reload_theme_and_config(&self) {
        malus_de_common::config::invalidate_dark_mode_cache();
        malus_de_common::config::invalidate_appearance_settings_cache();
        crate::app::sync_system_color_scheme();
        let next_theme = resolve_current_theme(&self.config.borrow());
        let fg = next_theme.palette.fg;
        let marquee_on = self.config.borrow().marquee_enabled;
        let title_mode = self.config.borrow().tab_title_mode;
        *self.theme.borrow_mut() = next_theme;
        self.apply_header_tint();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let updates: Vec<(Rc<MarqueeTab>, String, Vec<Rc<TerminalPane>>)> = self
            .tabs
            .borrow()
            .iter()
            .map(|tab| {
                let title = format_tab_title(
                    &tab.last_meta.cwd,
                    home.as_deref(),
                    tab.last_meta.fg_process.as_deref(),
                    tab.last_meta.osc_title.as_deref(),
                    title_mode,
                );
                (tab.tab_widget.clone(), title, tab.panes.clone())
            })
            .collect();
        for (tab_widget, title, panes) in updates {
            tab_widget.set_fg_rgb(fg);
            tab_widget.set_marquee_enabled(marquee_on);
            tab_widget.set_title(&title);
            for pane in panes {
                pane.refresh_appearance();
            }
        }
        self.sync_menu_state();
    }

    fn adjust_font_size(&self, delta: f64) {
        {
            let mut c = self.config.borrow_mut();
            c.font_size = (c.font_size + delta).clamp(9.0, 26.0);
            let _ = c.save();
        }
        self.reload_theme_and_config();
    }

    fn reset_font_size(&self) {
        {
            let mut c = self.config.borrow_mut();
            c.font_size = 13.0;
            let _ = c.save();
        }
        self.reload_theme_and_config();
    }

    fn open_search(&self) {
        self.search_revealer.set_reveal_child(true);
        self.search_entry.grab_focus();
        self.search_entry.select_region(0, -1);
    }

    fn close_search(&self) {
        self.search_revealer.set_reveal_child(false);
        self.search_entry.set_text("");
        if let Some(pane) = self.active_pane() {
            pane.focus();
        }
    }

    /// Busca lo escrito en el panel activo.
    fn run_search(&self) {
        if let Some(pane) = self.active_pane() {
            self.show_search_count(pane.set_search_query(&self.search_entry.text()));
        }
    }

    fn show_search_count(&self, (index, total): (usize, usize)) {
        let text = if self.search_entry.text().is_empty() { String::new() } else { format!("{index}/{total}") };
        self.search_count_label.set_label(&text);
    }

    fn open_prefs(self: &Rc<Self>) {
        let tw_w = Rc::downgrade(self);
        let _ = open_preferences_window(
            &self.window,
            self.config.clone(),
            Rc::new(move || {
                if let Some(tw) = tw_w.upgrade() {
                    tw.reload_theme_and_config();
                }
            }),
        );
    }

    fn active_pane(&self) -> Option<Rc<TerminalPane>> {
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        let tab = tabs.iter().find(|t| t.id == active_id)?;
        tab.panes
            .get(tab.active_pane_idx)
            .or_else(|| tab.panes.first())
            .cloned()
    }

    fn active_cwd(&self) -> PathBuf {
        self.active_pane()
            .map(|p| p.cwd())
            .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    pub fn add_tab(self: &Rc<Self>, initial_dir: PathBuf) {
        let id = self.next_tab_id.get();
        self.next_tab_id.set(id + 1);
        let stack_name = format!("tab-{id}");

        let pane = TerminalPane::new(
            initial_dir.clone(),
            self.config.clone(),
            self.theme.clone(),
            self.history.clone(),
            self.resolver.clone(),
        );
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let init_title = format_tab_title(
            &initial_dir,
            home.as_deref(),
            None,
            None,
            self.config.borrow().tab_title_mode,
        );

        let tw_sel = Rc::downgrade(self);
        let tw_cls = Rc::downgrade(self);
        let tab_widget = MarqueeTab::new(
            &init_title,
            self.config.borrow().marquee_enabled,
            self.theme.borrow().palette.fg,
            move || {
                if let Some(tw) = tw_sel.upgrade() {
                    tw.select_tab(id);
                }
            },
            move || {
                if let Some(tw) = tw_cls.upgrade() {
                    tw.close_tab(id);
                }
            },
        );

        let root_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();
        root_box.append(pane.widget());

        self.tabs_box.append(tab_widget.widget());
        self.stack.add_named(&root_box, Some(&stack_name));

        let init_meta = pane.metadata();
        self.wire_pane_callbacks(id, &pane);

        self.tabs.borrow_mut().push(TabEntry {
            id,
            stack_name,
            tab_widget,
            root_box,
            panes: vec![pane],
            active_pane_idx: 0,
            last_meta: init_meta,
        });

        self.sync_tab_bar();
        self.select_tab(id);
    }

    /// Con una sola pestaña no hay barra. La cabecera conserva su alto para que el texto no salte.
    fn sync_tab_bar(&self) {
        let several = self.tabs.borrow().len() > 1;
        self.tabs_box.set_visible(several);
        self.new_tab_btn.set_visible(several);
    }

    fn wire_pane_callbacks(self: &Rc<Self>, tab_id: u64, pane: &Rc<TerminalPane>) {
        let tw_m = Rc::downgrade(self);
        let pane_ptr = Rc::as_ptr(pane) as usize;
        pane.set_on_meta_changed(move |meta| {
            let Some(tw) = tw_m.upgrade() else {
                return;
            };
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let mode = tw.config.borrow().tab_title_mode;
            let ui_update: Option<(Rc<MarqueeTab>, String, bool)> = {
                let Ok(mut tabs) = tw.tabs.try_borrow_mut() else {
                    return;
                };
                if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                    let is_active_pane = tab
                        .panes
                        .get(tab.active_pane_idx)
                        .is_some_and(|p| Rc::as_ptr(p) as usize == pane_ptr);
                    if is_active_pane {
                        let title = format_tab_title(
                            &meta.cwd,
                            home.as_deref(),
                            meta.fg_process.as_deref(),
                            meta.osc_title.as_deref(),
                            mode,
                        );
                        tab.last_meta = meta;
                        Some((
                            tab.tab_widget.clone(),
                            title,
                            tw.active_tab_id.get() == tab_id,
                        ))
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some((tab_widget, title, update_window_title)) = ui_update {
                tab_widget.set_title(&title);
                if update_window_title {
                    tw.window.set_title(Some(&format!("{title} — Terminal")));
                    if tw.window.is_active() {
                        publish_terminal_graft_cwd(&tw.active_cwd());
                    }
                }
            }
        });

        let tw_f = Rc::downgrade(self);
        pane.set_on_focused(move || {
            let Some(tw) = tw_f.upgrade() else {
                return;
            };
            let Ok(mut tabs) = tw.tabs.try_borrow_mut() else {
                return;
            };
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                if let Some(pos) = tab
                    .panes
                    .iter()
                    .position(|p| Rc::as_ptr(p) as usize == pane_ptr)
                {
                    tab.active_pane_idx = pos;
                }
            }
        });

        let tw_d = Rc::downgrade(self);
        pane.set_on_command_finished(move |done| {
            let Some(tw) = tw_d.upgrade() else {
                return;
            };
            let min_ms = tw.config.borrow().notify_long_commands_secs * 1000;
            let in_background = !tw.window.is_active() || tw.active_tab_id.get() != tab_id;
            if in_background && min_ms > 0 && done.duration_ms >= min_ms {
                let tab_widget = tw
                    .tabs
                    .try_borrow()
                    .ok()
                    .and_then(|tabs| tabs.iter().find(|t| t.id == tab_id).map(|t| t.tab_widget.clone()));
                if let Some(tab_widget) = tab_widget {
                    tab_widget.set_unread_done(true);
                }
                send_command_notification(&done);
            }
        });

        let tw_e = Rc::downgrade(self);
        pane.set_on_exited(move || {
            let Some(tw) = tw_e.upgrade() else {
                return;
            };
            tw.remove_pane(tab_id, pane_ptr);
        });
    }

    fn select_tab(&self, tab_id: u64) {
        self.active_tab_id.set(tab_id);
        let mut focus_pane: Option<Rc<TerminalPane>> = None;
        let mut visible_stack_name: Option<String> = None;
        let mut win_title = "Terminal".to_string();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mode = self.config.borrow().tab_title_mode;

        let tab_states: Vec<(Rc<MarqueeTab>, bool)> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .map(|tab| {
                    let is_cur = tab.id == tab_id;
                    if is_cur {
                        visible_stack_name = Some(tab.stack_name.clone());
                        focus_pane = tab
                            .panes
                            .get(tab.active_pane_idx)
                            .or_else(|| tab.panes.first())
                            .cloned();
                        let t = format_tab_title(
                            &tab.last_meta.cwd,
                            home.as_deref(),
                            tab.last_meta.fg_process.as_deref(),
                            tab.last_meta.osc_title.as_deref(),
                            mode,
                        );
                        win_title = format!("{t} — Terminal");
                    }
                    (tab.tab_widget.clone(), is_cur)
                })
                .collect()
        };

        for (tab_widget, is_cur) in tab_states {
            tab_widget.set_active(is_cur);
        }
        if let Some(stack_name) = visible_stack_name {
            self.stack.set_visible_child_name(&stack_name);
        }
        self.window.set_title(Some(&win_title));
        if let Some(p) = focus_pane {
            publish_terminal_graft_cwd(&p.cwd());
            p.focus();
        }
        self.scroll_to_active_tab();
    }

    /// Deja a la vista la pestaña activa cuando no caben todas.
    fn scroll_to_active_tab(&self) {
        let id = self.active_tab_id.get();
        let widget = self.tabs.borrow().iter().find(|t| t.id == id).map(|t| t.tab_widget.clone());
        if let Some(bounds) = widget.and_then(|w| w.widget().compute_bounds(&self.tabs_box)) {
            let start = f64::from(bounds.x());
            self.tabs_scroll.hadjustment().clamp_page(start, start + f64::from(bounds.width()));
        }
    }

    fn step_tab(&self, delta: isize) {
        let ids: Vec<u64> = self.tabs.borrow().iter().map(|t| t.id).collect();
        if ids.len() <= 1 {
            return;
        }
        let cur = ids
            .iter()
            .position(|&id| id == self.active_tab_id.get())
            .unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(ids.len() as isize) as usize;
        self.select_tab(ids[next]);
    }

    fn split_active_pane(self: &Rc<Self>, orientation: Orientation) {
        let tab_id = self.active_tab_id.get();
        let cur_pane = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.iter().find(|t| t.id == tab_id) else {
                return;
            };
            let Some(pane) = tab
                .panes
                .get(tab.active_pane_idx)
                .or_else(|| tab.panes.first())
                .cloned()
            else {
                return;
            };
            pane
        };

        let dir = cur_pane.cwd();
        let new_pane = TerminalPane::new(
            dir,
            self.config.clone(),
            self.theme.clone(),
            self.history.clone(),
            self.resolver.clone(),
        );
        self.wire_pane_callbacks(tab_id, &new_pane);

        // Mutar la jerarquía GTK sin mantener préstamos sobre `self.tabs`:
        // quitar/mover widgets dispara señales síncronas de foco (`on_focused`).
        let cur_widget: gtk4::Widget = cur_pane.widget().clone().upcast();
        let parent_opt = cur_widget.parent();

        let paned = Paned::builder()
            .orientation(orientation)
            .wide_handle(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        // Con `css_classes` se perdería la clase de orientación que pone GTK.
        paned.add_css_class("malus-terminal-paned");
        // A la mitad: GTK repartiría según el tamaño natural, que aquí es solo el margen.
        let extent = match orientation {
            Orientation::Vertical => cur_widget.height(),
            _ => cur_widget.width(),
        };
        paned.set_position(extent / 2);

        if let Some(parent) = parent_opt {
            if let Ok(parent_box) = parent.clone().downcast::<GtkBox>() {
                parent_box.remove(&cur_widget);
                paned.set_start_child(Some(&cur_widget));
                paned.set_end_child(Some(new_pane.widget()));
                parent_box.append(&paned);
            } else if let Ok(parent_paned) = parent.downcast::<Paned>() {
                let is_start = parent_paned
                    .start_child()
                    .is_some_and(|c| c == cur_widget);
                if is_start {
                    parent_paned.set_start_child(None::<&gtk4::Widget>);
                    paned.set_start_child(Some(&cur_widget));
                    paned.set_end_child(Some(new_pane.widget()));
                    parent_paned.set_start_child(Some(&paned));
                } else {
                    parent_paned.set_end_child(None::<&gtk4::Widget>);
                    paned.set_start_child(Some(&cur_widget));
                    paned.set_end_child(Some(new_pane.widget()));
                    parent_paned.set_end_child(Some(&paned));
                }
            }
        }

        {
            let mut tabs = self.tabs.borrow_mut();
            let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) else {
                return;
            };
            tab.panes.push(new_pane.clone());
            tab.active_pane_idx = tab.panes.len() - 1;
        }
        new_pane.focus();
    }

    fn remove_pane(&self, tab_id: u64, pane_ptr: usize) {
        let mut close_whole_tab = false;
        let mut removed_pane: Option<Rc<TerminalPane>> = None;
        let mut focus_after: Option<Rc<TerminalPane>> = None;

        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                if tab.panes.len() <= 1 {
                    close_whole_tab = true;
                } else if let Some(pos) = tab
                    .panes
                    .iter()
                    .position(|p| Rc::as_ptr(p) as usize == pane_ptr)
                {
                    removed_pane = Some(tab.panes.remove(pos));
                    tab.active_pane_idx = tab.active_pane_idx.min(tab.panes.len().saturating_sub(1));
                    focus_after = tab.panes.get(tab.active_pane_idx).cloned();
                }
            }
        }

        if let Some(removed) = removed_pane {
            removed.shutdown();
            let w: gtk4::Widget = removed.widget().clone().upcast();
            if let Some(parent_paned) = w.parent().and_downcast::<Paned>() {
                let sibling = if parent_paned.start_child().is_some_and(|c| c == w) {
                    parent_paned.set_start_child(None::<&gtk4::Widget>);
                    let s = parent_paned.end_child();
                    parent_paned.set_end_child(None::<&gtk4::Widget>);
                    s
                } else {
                    parent_paned.set_end_child(None::<&gtk4::Widget>);
                    let s = parent_paned.start_child();
                    parent_paned.set_start_child(None::<&gtk4::Widget>);
                    s
                };
                if let (Some(sib), Some(gp)) = (sibling, parent_paned.parent()) {
                    if let Ok(gp_box) = gp.clone().downcast::<GtkBox>() {
                        gp_box.remove(&parent_paned);
                        gp_box.append(&sib);
                    } else if let Ok(gp_paned) = gp.downcast::<Paned>() {
                        if gp_paned
                            .start_child()
                            .is_some_and(|c| c == parent_paned.clone().upcast::<gtk4::Widget>())
                        {
                            gp_paned.set_start_child(Some(&sib));
                        } else {
                            gp_paned.set_end_child(Some(&sib));
                        }
                    }
                }
            }
        }

        if close_whole_tab {
            self.close_tab(tab_id);
        } else if let Some(p) = focus_after {
            p.focus();
        }
    }

    fn close_active_pane_or_tab(&self) {
        let tab_id = self.active_tab_id.get();
        if let Some(pane) = self.active_pane() {
            let ptr = Rc::as_ptr(&pane) as usize;
            self.remove_pane(tab_id, ptr);
        }
    }

    fn close_tab(&self, tab_id: u64) {
        let mut next_select: Option<u64> = None;
        let mut removed_tab: Option<TabEntry> = None;
        let is_empty: bool;
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(pos) = tabs.iter().position(|t| t.id == tab_id) {
                let removed = tabs.remove(pos);
                if self.active_tab_id.get() == tab_id && !tabs.is_empty() {
                    let next_pos = pos.min(tabs.len() - 1);
                    next_select = Some(tabs[next_pos].id);
                }
                removed_tab = Some(removed);
            }
            is_empty = tabs.is_empty();
        }

        if let Some(removed) = removed_tab {
            for p in &removed.panes {
                p.shutdown();
            }
            self.tabs_box.remove(removed.tab_widget.widget());
            self.stack.remove(&removed.root_box);
            self.sync_tab_bar();
        }

        if is_empty {
            self.force_close.set(true);
            self.window.close();
        } else if let Some(next_id) = next_select {
            self.select_tab(next_id);
        }
    }

    fn shutdown_all_panes(&self) {
        clear_terminal_graft_activity();
        let panes: Vec<Rc<TerminalPane>> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| t.panes.iter().cloned())
            .collect();
        for p in panes {
            p.shutdown();
        }
    }
}

fn resolve_current_theme(cfg: &TerminalConfig) -> ResolvedTheme {
    let sys_dark = malus_de_common::config::is_dark_mode_active();
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    cfg.resolve_theme(sys_dark, reduce_transparency)
}

fn send_command_notification(done: &CommandCompletion) {
    let summary = if done.exit_code == 0 {
        format!("Comando finalizado ({:.1} s)", done.duration_ms as f64 / 1000.0)
    } else {
        format!(
            "Comando falló (código {}, {:.1} s)",
            done.exit_code,
            done.duration_ms as f64 / 1000.0
        )
    };
    let body = done.command.clone();
    std::thread::spawn(move || {
        if let Ok(conn) = zbus::blocking::Connection::session() {
            let actions: Vec<&str> = Vec::new();
            let hints: std::collections::HashMap<&str, zbus::zvariant::Value<'_>> =
                std::collections::HashMap::new();
            let _ = conn.call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "Terminal",
                    0u32,
                    "dev.malus.Terminal",
                    summary.as_str(),
                    body.as_str(),
                    actions,
                    hints,
                    4000i32,
                ),
            );
        }
    });
}

thread_local! {
    static LAST_TERMINAL_GRAFT_CWD: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Publica solo el directorio de trabajo actual (`cwd`) de la Terminal hacia Graft (ADR 0018).
/// Nunca se envían comandos, argumentos ni historial.
fn publish_terminal_graft_cwd(cwd: &std::path::Path) {
    if !cwd.is_dir() {
        return;
    }
    let portable = malus_de_common::graft::to_portable_path(cwd);
    let changed = LAST_TERMINAL_GRAFT_CWD.with(|cell| {
        let mut prev = cell.borrow_mut();
        if prev.as_deref() == Some(portable.as_str()) {
            false
        } else {
            *prev = Some(portable.clone());
            true
        }
    });
    if !changed {
        return;
    }
    let title = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&portable)
        .to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let activity = malus_de_common::graft::GraftActivity {
        activity_type: "malus.terminal.cwd".to_string(),
        app_id: "dev.malus.Terminal".to_string(),
        title,
        target: malus_de_common::graft::GraftTarget::File {
            path: portable,
            size: 0,
            mtime: 0,
            is_dir: true,
        },
        state: serde_json::Value::Null,
        updated_at: now,
    };
    if let Ok(json) = serde_json::to_string(&activity) {
        std::thread::spawn(move || {
            if let Ok(conn) = zbus::blocking::Connection::session() {
                let _ = conn.call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "PublishGraftActivity",
                    &("dev.malus.Terminal", json.as_str()),
                );
            }
        });
    }
}

fn clear_terminal_graft_activity() {
    LAST_TERMINAL_GRAFT_CWD.with(|cell| *cell.borrow_mut() = None);
    std::thread::spawn(|| {
        if let Ok(conn) = zbus::blocking::Connection::session() {
            let _ = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "ClearGraftActivity",
                &("dev.malus.Terminal",),
            );
        }
    });
}

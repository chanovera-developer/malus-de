use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, CssProvider, Orientation};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use libadwaita as adw;
use malus_de_common::logging::init_logging;
use tracing::info;

pub mod services;
mod ui;

const STYLE_CSS: &str = include_str!("styles/style.css");

fn main() {
    init_logging("malus_de_top_bar");
    let _ = malus_de_common::i18n::init();
    info!("Iniciando Malus DE Top Bar (GTK4 / Layer Shell)...");

    // Inicializar entorno aislado de Malus DE y limpiar variables residuales
    let _ = malus_de_common::config::setup_isolated_session_environment();

    // Esperar de forma activa a que el compositor esté listo y aceptando conexiones
    malus_de_common::wayland::wait_for_wayland(10);

    if let Err(err) = adw::init() {
        tracing::warn!("Aviso al inicializar libadwaita: {:?}", err);
    }
    adw::StyleManager::default().set_color_scheme(
        if malus_de_common::config::is_dark_mode_active() {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::ForceLight
        },
    );

    let app = Application::builder()
        .application_id("org.malus_de.TopBar")
        .build();

    app.connect_startup(|_| {
        load_css();
    });

    app.connect_activate(build_ui);

    app.run();
}

thread_local! {
    static TOPBAR_GLASS_PROVIDER: std::cell::RefCell<Option<CssProvider>> =
        const { std::cell::RefCell::new(None) };
    static TOPBAR_ACCENT_PROVIDER: std::cell::RefCell<Option<CssProvider>> =
        const { std::cell::RefCell::new(None) };
    static TOPBAR_APPEARANCE_MONITOR: std::cell::RefCell<Option<gtk4::gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static TOPBAR_MENUBAR_MONITOR: std::cell::RefCell<Option<gtk4::gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static TOPBAR_SYNC_VIS_CALLBACK: std::cell::RefCell<Option<std::rc::Rc<dyn Fn()>>> =
        const { std::cell::RefCell::new(None) };
}

fn apply_topbar_accent_color(index: usize) {
    let css = malus_de_common::config::accent_color_css(index);
    TOPBAR_ACCENT_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn build_topbar_glass_css(opacity: f64, show_background: bool) -> String {
    let scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    // Misma transparencia Liquid Glass que las barras laterales de Ajustes y Branches (`0.72` base, `0.12..0.96`).
    let menu_a = malus_de_common::config::scaled_liquid_glass_alpha(0.72, scale, 0.12, 0.96);
    let side_tint = malus_de_common::config::sidebar_tint_background_image_css(
        malus_de_common::config::load_tint_windows_with_wallpaper(),
    );
    let bar_bg = if show_background {
        let bar_a = malus_de_common::config::scaled_liquid_glass_alpha(0.46, scale, 0.16, 0.86);
        format!(
            "window.malus-topbar, \
             window.malus-topbar.background, \
             window.malus-topbar decoration {{ \
                 background: transparent; \
                 background-color: transparent; \
                 border-bottom: none; \
             }} \
             window.malus-topbar .topbar-content {{ \
                 background-image: none; \
                 background-color: alpha(@window_bg_color, {bar_a:.3}); \
                 border-bottom: 1px solid alpha(@borders, 0.22); \
                 color: @window_fg_color; \
                 text-shadow: none; \
                 -gtk-icon-shadow: none; \
             }} \
             window.malus-topbar button.topbar-btn, \
             window.malus-topbar menubutton.topbar-btn>button, \
             window.malus-topbar menubutton>button, \
             window.malus-topbar label.clock-label, \
             window.malus-topbar .active-app-name, \
             window.malus-topbar .global-menu-item, \
             window.malus-topbar .clock-label, \
             window.malus-topbar button.control-center-toggle image, \
             window.malus-topbar menubutton.control-center-toggle image, \
             window.malus-topbar .topbar-content label, \
             window.malus-topbar .topbar-content image, \
             window.malus-topbar .topbar-content>box>image, \
             window.malus-topbar .topbar-content>box>button>image, \
             window.malus-topbar .topbar-content>box>menubutton>button image, \
             window.malus-topbar button.topbar-btn>image, \
             window.malus-topbar menubutton.topbar-btn>button image {{ \
                 color: @window_fg_color; \
                 text-shadow: none; \
                 -gtk-icon-shadow: none; \
             }} \
             window.malus-topbar button.topbar-btn:hover, \
             window.malus-topbar menubutton.topbar-btn>button:hover, \
             window.malus-topbar menubutton>button:hover, \
             window.malus-topbar label.clock-label:hover {{ \
                 background-color: alpha(@window_fg_color, 0.08); \
             }} \
             window.malus-topbar button.topbar-btn:active, \
             window.malus-topbar button.topbar-btn:checked, \
             window.malus-topbar menubutton.topbar-btn>button:active, \
             window.malus-topbar menubutton.topbar-btn>button:checked {{ \
                 background-color: alpha(@window_fg_color, 0.12); \
             }}"
        )
    } else {
        "window.malus-topbar, \
         window.malus-topbar.background, \
         window.malus-topbar decoration, \
         window.malus-topbar .topbar-content { \
             background: transparent; \
             background-color: transparent; \
             border-bottom: none; \
         }"
        .to_string()
    };
    format!(
        "{bar_bg} \
         popover.malus-popover-menu>contents, \
         popover.control-center-popover>contents {{ \
             background-color: rgba(30, 30, 36, {menu_a:.3}); \
             background-image: {side_tint}; \
         }} \
         popover.light-popover.malus-popover-menu>contents, \
         popover.light-popover>contents, \
         .light-mode popover.malus-popover-menu>contents, \
         popover.light-popover.control-center-popover>contents, \
         .light-mode popover.control-center-popover>contents {{ \
             background-color: rgba(244, 246, 250, {menu_a:.3}); \
             background-image: {side_tint}; \
         }}"
    )
}

fn apply_topbar_liquid_glass_opacity(opacity: f64) {
    let show_background = malus_de_common::config::MenuBarConfig::load().show_background;
    let css = build_topbar_glass_css(opacity, show_background);
    TOPBAR_GLASS_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn load_css() {
    let provider = CssProvider::new();
    provider.load_from_string(STYLE_CSS);
    let glass_provider = CssProvider::new();
    let accent_provider = CssProvider::new();

    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &glass_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &accent_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );

        let icon_theme = gtk4::IconTheme::for_display(&display);
        for icon_dir in malus_de_common::apps::extra_icon_search_paths() {
            if icon_dir.is_dir() {
                icon_theme.add_search_path(&icon_dir);
            }
        }
        icon_theme.add_search_path("/usr/local/share/malus-de/icons");
        icon_theme.add_search_path("/usr/share/malus-de/icons");
        if let Ok(home) = std::env::var("HOME") {
            let config_icons = std::path::PathBuf::from(&home).join(".config/malus-de/icons");
            let local_icons = std::path::PathBuf::from(&home).join(".local/share/icons");
            icon_theme.add_search_path(&config_icons);
            icon_theme.add_search_path(&local_icons);
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                icon_theme.add_search_path(parent.join("assets/icons"));
                icon_theme.add_search_path(parent.join("../../assets/icons"));
                icon_theme.add_search_path(parent.join("../../data/icons"));
            }
        }
    }

    TOPBAR_GLASS_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(glass_provider);
    });
    TOPBAR_ACCENT_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(accent_provider);
    });
    apply_topbar_accent_color(malus_de_common::config::load_accent_color_index());
    apply_topbar_liquid_glass_opacity(malus_de_common::config::load_liquid_glass_opacity());

    let config_file =
        gtk4::gio::File::for_path(malus_de_common::config::appearance_settings_path());
    if let Ok(monitor) = config_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        monitor.connect_changed(|_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_topbar_accent_color(malus_de_common::config::load_accent_color_index());
            apply_topbar_liquid_glass_opacity(malus_de_common::config::load_liquid_glass_opacity());
        });
        TOPBAR_APPEARANCE_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(monitor);
        });
    }

    let menubar_file =
        gtk4::gio::File::for_path(malus_de_common::config::MenuBarConfig::config_path());
    if let Ok(mb_monitor) = menubar_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        mb_monitor.connect_changed(|_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_topbar_liquid_glass_opacity(malus_de_common::config::load_liquid_glass_opacity());
            ui::status_tray::refresh_tray_visibility();
            ui::power_profile::refresh_power_profile_visibility();
            ui::auto_tiling::refresh_auto_tiling_visibility();
            ui::clock::refresh_clock_now();
            ui::system_menu::refresh_system_menu_logo();
            TOPBAR_SYNC_VIS_CALLBACK.with(|cell| {
                if let Some(ref f) = *cell.borrow() {
                    f();
                }
            });
        });
        TOPBAR_MENUBAR_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(mb_monitor);
        });
    }
}

fn build_ui(app: &Application) {
    let bar_height = malus_de_common::config::TOP_BAR_HEIGHT;
    let window = ApplicationWindow::builder()
        .application(app)
        .title(malus_de_common::i18n::t("top_bar.window_title"))
        .default_height(bar_height)
        .css_classes(["malus-topbar"])
        .build();

    window.set_size_request(-1, bar_height);
    window.set_default_size(-1, bar_height);

    window.set_decorated(false);

    if gtk4_layer_shell::is_supported() {
        info!("Protocolo Layer Shell soportado. Anclando Top Bar en capa Top...");
        window.init_layer_shell();
        if let Some(display) = gtk4::gdk::Display::default() {
            let displays_cfg = malus_de_common::config::DisplaysConfig::load();
            if let Some(primary_mon) = find_primary_gdk_monitor(&display, &displays_cfg) {
                window.set_monitor(&primary_mon);
            }
        }
        window.set_layer(Layer::Top);
        window.set_namespace("malus-top-bar");
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.auto_exclusive_zone_enable();
        window.set_keyboard_mode(KeyboardMode::OnDemand);
    } else {
        info!("Layer Shell no detectado en este display; ejecutando ventana flotante.");
    }

    let root_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["topbar-content"])
        .valign(gtk4::Align::Fill)
        .spacing(8)
        .build();

    // 1. Zona Izquierda: Menú del sistema + Global Menu (con soporte com.canonical.AppMenu.Registrar)
    let left_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(gtk4::Align::Center)
        .spacing(4)
        .build();

    // Proxies de la VPN conectada (Ajustes > VPN > Proxies).
    crate::services::vpn_proxy::start();

    let (dbus_menu_service, registrar) = crate::services::dbusmenu::DbusMenuService::new();
    crate::services::dbusmenu::DbusMenuService::start_registrar_server(registrar);
    let dbus_service_arc = std::sync::Arc::new(dbus_menu_service);

    let menu_handles = ui::global_menu::create_global_menu_widget(dbus_service_arc.clone());
    left_box.append(&ui::system_menu::create_system_menu());
    left_box.append(&menu_handles.container);

    // Escuchar eventos de registro de ventanas con menús D-Bus
    let handles_for_reg = menu_handles.clone();
    let reg_rx = dbus_service_arc.update_rx.clone();
    glib::spawn_future_local(async move {
        while let Ok(reg) = reg_rx.recv().await {
            let (app_id, title, window_id) = {
                let cur = handles_for_reg.current_active.borrow();
                (cur.0.clone(), cur.1.clone(), cur.2)
            };
            // Qt registra su menú poco después de mostrar la ventana: si el nuevo
            // registro es el de la ventana activa, hay que pintarlo ya.
            let should_update = window_id == Default::default()
                || handles_for_reg
                    .dbus_menu_service
                    .find_menu(window_id, app_id.as_deref())
                    .is_some_and(|(service, path)| service == reg.service && path == reg.path);
            if should_update {
                info!(
                    "🔄 [TopBar] Actualizando menú dinámico tras registro D-Bus de ventana {}",
                    reg.window_id
                );
                ui::global_menu::update_global_menu(
                    &handles_for_reg,
                    app_id.as_deref(),
                    title.as_deref(),
                    window_id,
                );
            }
        }
    });

    // Escuchar eventos IPC del compositor para actualizar el nombre de la aplicación activa y acciones
    let (tx, rx) = async_channel::unbounded::<malus_de_common::ipc::IpcMessage>();
    let title_label = menu_handles.app_title_label.clone();
    let handles_clone = menu_handles.clone();

    adw::StyleManager::default().connect_dark_notify(|sm| {
        let is_dark = sm.is_dark();
        ui::theme::update_all_popovers_theme(is_dark);
    });

    let has_active_app = std::rc::Rc::new(std::cell::Cell::new(false));
    let sync_bar_slot: std::rc::Rc<std::cell::RefCell<Option<std::rc::Rc<dyn Fn()>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));

    let win_ipc = window.clone();
    let root_ipc = root_box.clone();
    let active_app_ipc = has_active_app.clone();
    let sync_slot_ipc = sync_bar_slot.clone();
    let lang_restarting = std::rc::Rc::new(std::cell::Cell::new(false));
    glib::spawn_future_local(async move {
        while let Ok(msg) = rx.recv().await {
            match msg {
                malus_de_common::ipc::IpcMessage::ActiveAppChanged {
                    app_id,
                    title,
                    window_id,
                    pid,
                    x11_window,
                } => {
                    let window_keys = crate::services::dbusmenu::ActiveWindowKeys {
                        window_id,
                        pid,
                        x11_window,
                    };
                    ui::control_center::close_control_center_if_not_editing();
                    active_app_ipc.set(app_id.as_ref().is_some_and(|id| !id.is_empty()));
                    if let Some(ref f) = *sync_slot_ipc.borrow() {
                        f();
                    }
                    let display = format_app_name(app_id.as_deref(), title.as_deref());
                    title_label.set_label(&display);
                    let active_for_sys = if app_id.as_ref().is_some_and(|id| !id.is_empty()) {
                        Some(display.as_str())
                    } else {
                        None
                    };
                    ui::system_menu::update_active_app_for_system_menu(active_for_sys);
                    ui::global_menu::update_active_app_menu(
                        &handles_clone,
                        app_id.as_deref(),
                        title.as_deref(),
                        &display,
                    );
                    ui::global_menu::update_global_menu(
                        &handles_clone,
                        app_id.as_deref(),
                        title.as_deref(),
                        window_keys,
                    );
                    if ui::branches_menu::is_branches_app(app_id.as_deref(), title.as_deref()) {
                        ui::branches_menu::request_live_branches_state_sync();
                    }
                }
                malus_de_common::ipc::IpcMessage::BranchesMenuStateChanged {
                    view_mode,
                    sort_by,
                    use_groups,
                    sidebar_visible,
                    path_bar_visible,
                    status_bar_visible,
                    tab_bar_visible,
                    toolbar_visible,
                    can_go_back,
                    can_go_forward,
                    has_selection,
                    has_clipboard,
                    can_undo,
                    tab_count,
                    is_fullscreen,
                    view_options_visible,
                } => {
                    ui::branches_menu::update_live_branches_state(
                        ui::branches_menu::BranchesLiveState {
                            view_mode,
                            sort_by,
                            use_groups,
                            sidebar_visible,
                            path_bar_visible,
                            status_bar_visible,
                            tab_bar_visible,
                            toolbar_visible,
                            can_go_back,
                            can_go_forward,
                            has_selection,
                            has_clipboard,
                            can_undo,
                            tab_count,
                            is_fullscreen,
                            view_options_visible,
                        },
                    );
                }
                malus_de_common::ipc::IpcMessage::ThemeChanged { is_dark, .. } => {
                    adw::StyleManager::default().set_color_scheme(if is_dark {
                        adw::ColorScheme::ForceDark
                    } else {
                        adw::ColorScheme::ForceLight
                    });
                    ui::theme::update_all_popovers_theme(is_dark);
                    ui::control_center::sync_control_center_theme(is_dark);
                    ui::status_tray::refresh_tray_visibility();
                    ui::system_menu::refresh_system_menu_logo();
                }
                malus_de_common::ipc::IpcMessage::AccentColorChanged { index } => {
                    malus_de_common::config::invalidate_appearance_settings_cache();
                    apply_topbar_accent_color(index);
                    ui::control_center::redraw_control_center_surfaces();
                    win_ipc.queue_draw();
                }
                malus_de_common::ipc::IpcMessage::LiquidGlassOpacityChanged { opacity } => {
                    info!(
                        "✨ [TopBar] IPC LiquidGlassOpacityChanged recibido: opacity={:.2}",
                        opacity
                    );
                    apply_topbar_liquid_glass_opacity(opacity);
                    ui::control_center::redraw_control_center_surfaces();
                    win_ipc.queue_draw();
                }
                malus_de_common::ipc::IpcMessage::BackdropLuminance { control_center } => {
                    if ui::cc_dnd::set_backdrop_luma(control_center as f64) {
                        ui::control_center::redraw_control_center_surfaces();
                    }
                }
                malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig => {
                    info!("🖥 [TopBar] IPC ReloadDisplaysConfig recibido — reajustando top bar");
                    win_ipc.queue_resize();
                    win_ipc.queue_draw();
                }
                malus_de_common::ipc::IpcMessage::ReloadMenuBarConfig => {
                    info!("🎛 [TopBar] IPC ReloadMenuBarConfig recibido — aplicando Barra de menús");
                    apply_topbar_liquid_glass_opacity(
                        malus_de_common::config::load_liquid_glass_opacity(),
                    );
                    ui::status_tray::refresh_tray_visibility();
                    ui::control_center::refresh_control_center_layout();
                    ui::control_center::redraw_control_center_surfaces();
                    ui::power_profile::refresh_power_profile_visibility();
                    ui::auto_tiling::refresh_auto_tiling_visibility();
                    ui::clock::refresh_clock_now();
                    ui::system_menu::refresh_system_menu_logo();
                    if let Some(ref f) = *sync_slot_ipc.borrow() {
                        f();
                    }
                    win_ipc.queue_draw();
                }
                malus_de_common::ipc::IpcMessage::ReloadControlCenterConfig => {
                    info!("✨ [TopBar] IPC ReloadControlCenterConfig recibido — actualizando apariencia del Centro de Control");
                    ui::control_center::redraw_control_center_surfaces();
                }
                malus_de_common::ipc::IpcMessage::AutoTilingChanged { enabled } => {
                    ui::auto_tiling::set_auto_tiling_visual(enabled);
                    ui::control_center::set_auto_tiling_cc_state(enabled);
                    win_ipc.queue_draw();
                }
                malus_de_common::ipc::IpcMessage::KeyboardLayoutChanged { .. }
                | malus_de_common::ipc::IpcMessage::ReloadInputConfig => {
                    ui::status_tray::refresh_keyboard_layout_badge();
                }
                malus_de_common::ipc::IpcMessage::ScreenRecordingStatus {
                    is_recording,
                    elapsed_secs,
                } => {
                    ui::recording_indicator::update_recording_status(is_recording, elapsed_secs);
                }
                malus_de_common::ipc::IpcMessage::ScreenRecordingFinished { .. } => {
                    ui::recording_indicator::update_recording_status(false, 0);
                }
                malus_de_common::ipc::IpcMessage::ToggleNotificationCenter
                | malus_de_common::ipc::IpcMessage::HideControlCenter => {
                    ui::control_center::close_control_center_if_not_editing();
                }
                malus_de_common::ipc::IpcMessage::LanguageChanged { .. } => {
                    if lang_restarting.replace(true) {
                        continue;
                    }
                    let lang = malus_de_common::i18n::reload_from_disk();
                    info!(
                        "🌐 [TopBar] IPC LanguageChanged recibido ({:?}) — animando transición y reiniciando Top Bar",
                        lang
                    );
                    ui::control_center::close_control_center_if_not_editing();
                    root_ipc.add_css_class("topbar-lang-transition-out");
                    let start_opacity = win_ipc.opacity();
                    let win_fade = win_ipc.clone();
                    let started = std::time::Instant::now();
                    let duration_ms = 180.0_f64;
                    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                        let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms)
                            .clamp(0.0, 1.0);
                        let eased = t * t * t;
                        win_fade.set_opacity((start_opacity * (1.0 - eased)).clamp(0.0, 1.0));
                        win_fade.queue_draw();
                        if t >= 1.0 {
                            malus_de_common::i18n::exec_restart_self();
                        }
                        glib::ControlFlow::Continue
                    });
                }
                _ => {}
            }
        }
    });

    if let Some(display) = gtk4::gdk::Display::default() {
        let win_mon = window.clone();
        display.monitors().connect_items_changed(move |_, _, _, _| {
            win_mon.queue_resize();
            win_mon.queue_draw();
        });
    }

    std::thread::spawn(move || {
        let sock_path = malus_de_common::ipc::ipc_socket_path();
        loop {
            if let Ok(stream) = std::os::unix::net::UnixStream::connect(&sock_path) {
                let reader = std::io::BufReader::new(stream);
                for line in std::io::BufRead::lines(reader) {
                    if let Ok(line) = line {
                        if let Ok(msg) =
                            serde_json::from_str::<malus_de_common::ipc::IpcMessage>(&line)
                        {
                            let _ = tx.send_blocking(msg);
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });

    // 2. Zona Central: Espaciador expansible
    let center_spacer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .hexpand(true)
        .build();

    // 3. Zona Derecha: Indicador de grabación + Auto-Tiling + Power Mode + Tray + Clock
    let right_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(gtk4::Align::Center)
        .spacing(6)
        .build();
    right_box.append(&ui::recording_indicator::create_recording_indicator_widget());
    right_box.append(&ui::auto_tiling::create_auto_tiling_widget());
    right_box.append(&ui::power_profile::create_power_profile_widget());
    right_box.append(&ui::status_tray::create_status_tray_widget());
    right_box.append(&ui::clock::create_clock_widget());

    root_box.append(&left_box);
    root_box.append(&center_spacer);
    root_box.append(&right_box);

    // Cerrar el Centro de Control y/o el Centro de Notificaciones al hacer clic en cualquier otra
    // zona de la barra superior (sin interferir con sus propios botones de alternancia).
    {
        let root_click = gtk4::GestureClick::new();
        root_click.set_button(0);
        root_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let root_for_pick = root_box.clone();
        root_click.connect_pressed(move |_, _, x, y| {
            let mut is_cc_toggle = false;
            let mut is_clock = false;
            let mut cur = root_for_pick.pick(x, y, gtk4::PickFlags::DEFAULT);
            while let Some(w) = cur {
                if w.has_css_class("control-center-toggle") {
                    is_cc_toggle = true;
                }
                if w.has_css_class("clock-label") {
                    is_clock = true;
                }
                cur = w.parent();
            }
            if !is_cc_toggle {
                ui::control_center::close_control_center_if_not_editing();
            }
            if !is_clock {
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::HideNotificationCenter,
                );
            }
        });
        root_box.add_controller(root_click);
    }

    let revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(180)
        .valign(gtk4::Align::Start)
        .overflow(gtk4::Overflow::Hidden)
        .reveal_child(true)
        .child(&root_box)
        .build();

    let bar_hovered = std::rc::Rc::new(std::cell::Cell::new(false));
    let last_applied_mode = std::rc::Rc::new(std::cell::Cell::new(None::<u8>));
    let last_input_region = std::rc::Rc::new(std::cell::Cell::new(None::<(i32, i32)>));
    let has_custom_input_region = std::rc::Rc::new(std::cell::Cell::new(false));
    let sync_bar_vis: std::rc::Rc<dyn Fn()> = {
        let win_c = window.clone();
        let rev_c = revealer.clone();
        let root_c = root_box.clone();
        let hov_c = bar_hovered.clone();
        let _act_c = has_active_app;
        let last_mode_c = last_applied_mode;
        let last_reg_c = last_input_region;
        let custom_reg_c = has_custom_input_region;
        std::rc::Rc::new(move || {
            let mode = malus_de_common::config::MenuBarConfig::load().auto_hide_mode;
            if last_mode_c.get() != Some(mode) {
                if gtk4_layer_shell::is_supported() {
                    match mode {
                        3 => {
                            win_c.set_layer(Layer::Overlay);
                            win_c.auto_exclusive_zone_enable();
                        }
                        1 | 2 => {
                            win_c.set_layer(Layer::Top);
                            win_c.set_exclusive_zone(0);
                        }
                        _ => {
                            win_c.set_layer(Layer::Top);
                            win_c.auto_exclusive_zone_enable();
                        }
                    }
                }
                last_mode_c.set(Some(mode));
            }
            let menu_open = has_open_topbar_menu(root_c.upcast_ref());
            let should_show = match mode {
                // 1 = Siempre, 2 = Sólo en el escritorio (auto-oculta fuera de pantalla completa)
                1 | 2 => hov_c.get() || menu_open,
                _ => true,
            };
            if rev_c.reveals_child() != should_show {
                rev_c.set_reveal_child(should_show);
                win_c.queue_draw();
            }
            // Solo restringir input_region cuando auto-hide está activo o recuperándose de un recorte,
            // y nunca aplicar una región de 1 px antes del layout inicial (width <= 1).
            let needs_region_update = !should_show || custom_reg_c.get();
            if needs_region_update {
                let w = win_c.width();
                if w > 1 {
                    if let Some(surface) = win_c.surface() {
                        let h = if should_show {
                            win_c.height().max(malus_de_common::config::TOP_BAR_HEIGHT)
                        } else {
                            2
                        };
                        if last_reg_c.get() != Some((w, h)) {
                            let region = gtk4::cairo::Region::create_rectangle(
                                &gtk4::cairo::RectangleInt::new(0, 0, w, h),
                            );
                            surface.set_input_region(&region);
                            last_reg_c.set(Some((w, h)));
                            custom_reg_c.set(true);
                            // Forzar commit Wayland para que el nuevo input_region surta efecto de inmediato.
                            win_c.queue_draw();
                        }
                    }
                }
            }
        })
    };
    *sync_bar_slot.borrow_mut() = Some(sync_bar_vis.clone());
    TOPBAR_SYNC_VIS_CALLBACK.with(|cell| {
        *cell.borrow_mut() = Some(sync_bar_vis.clone());
    });

    {
        let sync_rev = sync_bar_vis.clone();
        let win_rev = window.clone();
        revealer.connect_child_revealed_notify(move |_| {
            sync_rev();
            win_rev.queue_draw();
        });
    }

    let motion = gtk4::EventControllerMotion::new();
    {
        let hov_enter = bar_hovered.clone();
        let sync_enter = sync_bar_vis.clone();
        motion.connect_enter(move |_, _, _| {
            hov_enter.set(true);
            sync_enter();
        });
    }
    {
        let hov_leave = bar_hovered.clone();
        let sync_leave = sync_bar_vis.clone();
        let root_leave = root_box.clone();
        motion.connect_leave(move |_| {
            hov_leave.set(false);
            sync_leave();
            if has_open_topbar_menu(root_leave.upcast_ref()) {
                let hov_poll = hov_leave.clone();
                let sync_poll = sync_leave.clone();
                let root_poll = root_leave.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(160), move || {
                    if hov_poll.get() {
                        return glib::ControlFlow::Break;
                    }
                    if !has_open_topbar_menu(root_poll.upcast_ref()) {
                        sync_poll();
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                });
            }
        });
    }
    window.add_controller(motion);

    let entering_from_lang = malus_de_common::i18n::consume_language_transition_flag();
    if entering_from_lang {
        root_box.add_css_class("topbar-lang-transition-in");
        window.set_opacity(0.0);
    }

    window.set_child(Some(&revealer));
    window.present();
    attach_topbar_menu_scrub(&window, &root_box);
    sync_bar_vis();
    if entering_from_lang {
        let win_enter = window.clone();
        let root_enter = root_box.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(24), move || {
            root_enter.remove_css_class("topbar-lang-transition-in");
            let started = std::time::Instant::now();
            let duration_ms = 240.0_f64;
            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                win_enter.set_opacity(eased);
                win_enter.queue_draw();
                if t >= 1.0 {
                    win_enter.set_opacity(1.0);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }
    {
        let sync_init = sync_bar_vis.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
            sync_init();
        });
    }
}

fn collect_topbar_menu_buttons(widget: &gtk4::Widget, out: &mut Vec<gtk4::MenuButton>) {
    if !widget.is_visible() {
        return;
    }
    if let Some(mb) = widget.downcast_ref::<gtk4::MenuButton>() {
        if mb.is_sensitive() && mb.popover().is_some() {
            out.push(mb.clone());
        }
        return;
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        collect_topbar_menu_buttons(&c, out);
        child = c.next_sibling();
    }
}

fn find_open_topbar_menu_button(buttons: &[gtk4::MenuButton]) -> Option<gtk4::MenuButton> {
    buttons
        .iter()
        .find(|mb| mb.is_active() || mb.popover().is_some_and(|p| p.is_visible()))
        .cloned()
}

fn hit_test_topbar_slot_index(
    slots: &[(f64, f64)],
    bar_height: f64,
    x: f64,
    y: f64,
) -> Option<usize> {
    if y < -1.0 || y > bar_height + 1.0 {
        return None;
    }
    slots
        .iter()
        .position(|&(x0, x1)| x >= x0 && x <= x1)
}

fn find_hovered_topbar_menu_button(
    window: &ApplicationWindow,
    buttons: &[gtk4::MenuButton],
    x: f64,
    y: f64,
) -> Option<gtk4::MenuButton> {
    let bar_h = (window.height() as f64).max(malus_de_common::config::TOP_BAR_HEIGHT as f64);
    let mut slots = Vec::with_capacity(buttons.len());
    for btn in buttons {
        if let Some(bounds) = btn.compute_bounds(window) {
            let x0 = bounds.x() as f64;
            let x1 = (bounds.x() + bounds.width()) as f64;
            slots.push((x0, x1));
        } else {
            slots.push((f64::INFINITY, f64::NEG_INFINITY));
        }
    }
    hit_test_topbar_slot_index(&slots, bar_h, x, y).map(|idx| buttons[idx].clone())
}

/// Habilita el comportamiento estilo macOS de barrido por la barra de menús:
/// cuando algún menú de la Top Bar está abierto, mover el puntero sobre otro
/// `MenuButton` cierra el menú actual y abre el siguiente sin requerir otro clic.
fn attach_topbar_menu_scrub(window: &ApplicationWindow, root_box: &GtkBox) {
    let pending_target: std::rc::Rc<std::cell::RefCell<Option<glib::WeakRef<gtk4::MenuButton>>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let switch_scheduled = std::rc::Rc::new(std::cell::Cell::new(false));

    let handle_motion: std::rc::Rc<dyn Fn(f64, f64)> = {
        let win_w = window.downgrade();
        let root_w = root_box.downgrade();
        let pending_c = pending_target.clone();
        let scheduled_c = switch_scheduled.clone();
        std::rc::Rc::new(move |x: f64, y: f64| {
            let (Some(win), Some(root)) = (win_w.upgrade(), root_w.upgrade()) else {
                return;
            };
            let mut buttons = Vec::new();
            collect_topbar_menu_buttons(root.upcast_ref(), &mut buttons);
            let active_btn = find_open_topbar_menu_button(&buttons);
            if active_btn.is_none() && !scheduled_c.get() {
                return;
            }
            let Some(target_btn) = find_hovered_topbar_menu_button(&win, &buttons, x, y) else {
                return;
            };
            if active_btn.as_ref() == Some(&target_btn) {
                pending_c.borrow_mut().take();
                return;
            }

            *pending_c.borrow_mut() = Some(target_btn.downgrade());
            if let Some(active) = active_btn {
                active.popdown();
            }
            if !scheduled_c.get() {
                scheduled_c.set(true);
                let pending_idle = pending_c.clone();
                let scheduled_idle = scheduled_c.clone();
                glib::idle_add_local_once(move || {
                    scheduled_idle.set(false);
                    if let Some(target_w) = pending_idle.borrow_mut().take() {
                        if let Some(tb) = target_w.upgrade() {
                            if tb.is_visible()
                                && tb.is_sensitive()
                                && !tb.is_active()
                                && tb.popover().is_some_and(|p| !p.is_visible())
                            {
                                tb.popup();
                            }
                        }
                    }
                });
            }
        })
    };

    // 1. Enganche a nivel GdkSurface (antes del grab modal de GtkPopover::autohide)
    let surface_hooked = std::rc::Rc::new(std::cell::Cell::new(false));
    let hook_surface = {
        let hooked_c = surface_hooked.clone();
        let motion_c = handle_motion.clone();
        move |win: &ApplicationWindow| {
            if hooked_c.get() {
                return;
            }
            if let Some(surface) = win.surface() {
                hooked_c.set(true);
                let motion_ev = motion_c.clone();
                surface.connect_event(move |_, event| {
                    if matches!(
                        event.event_type(),
                        gtk4::gdk::EventType::MotionNotify | gtk4::gdk::EventType::EnterNotify
                    ) {
                        if let Some((x, y)) = event.position() {
                            motion_ev(x, y);
                        }
                    }
                    false
                });
            }
        }
    };
    hook_surface(window);
    {
        let hook_realize = hook_surface;
        window.connect_realize(move |win| {
            hook_realize(win);
        });
    }

    // 2. Respaldo en fase Capture sobre la ventana principal
    let scrub_motion = gtk4::EventControllerMotion::new();
    scrub_motion.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let motion_c = handle_motion.clone();
        scrub_motion.connect_enter(move |_, x, y| {
            motion_c(x, y);
        });
    }
    {
        let motion_c = handle_motion;
        scrub_motion.connect_motion(move |_, x, y| {
            motion_c(x, y);
        });
    }
    window.add_controller(scrub_motion);
}

fn has_open_topbar_menu(widget: &gtk4::Widget) -> bool {
    if let Some(mb) = widget.downcast_ref::<gtk4::MenuButton>() {
        if mb.is_active() {
            return true;
        }
    }
    if let Some(tb) = widget.downcast_ref::<gtk4::ToggleButton>() {
        if tb.has_css_class("control-center-toggle") && tb.is_active() {
            return true;
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if has_open_topbar_menu(&c) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

fn find_primary_gdk_monitor(
    display: &gtk4::gdk::Display,
    cfg: &malus_de_common::config::DisplaysConfig,
) -> Option<gtk4::gdk::Monitor> {
    let monitors = display.monitors();
    let monitor_list: Vec<gtk4::gdk::Monitor> = (0..monitors.n_items())
        .filter_map(|i| monitors.item(i))
        .filter_map(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
        .collect();
    if let Some(primary_cfg) = cfg.primary_output() {
        if let Some(matched) = monitor_list.iter().find(|monitor| {
            let geo = monitor.geometry();
            primary_cfg.matches_monitor_identity(
                monitor.connector().as_deref(),
                monitor.model().as_deref(),
                monitor.description().as_deref(),
                geo.x(),
                geo.y(),
            )
        }) {
            return Some(matched.clone());
        }
    }
    monitor_list.into_iter().next()
}

fn format_app_name(app_id: Option<&str>, title: Option<&str>) -> String {
    use malus_de_common::i18n::t;

    if let Some(id) = app_id {
        if ui::branches_menu::is_branches_app(Some(id), None) {
            return "Branches".to_string();
        }
        let lower = id.to_lowercase();
        if lower.contains("firefox") || lower.contains("mozilla") {
            return "Firefox".to_string();
        } else if lower.contains("libreoffice") || lower.contains("soffice") {
            if lower.contains("writer") {
                return "LibreOffice Writer".to_string();
            } else if lower.contains("calc") {
                return "LibreOffice Calc".to_string();
            } else if lower.contains("impress") {
                return "LibreOffice Impress".to_string();
            } else {
                return "LibreOffice".to_string();
            }
        } else if lower.contains("nautilus") || lower.contains("archivos") {
            return t("top_bar.app_files").to_string();
        } else if lower.contains("calculator") || lower.contains("calculadora") {
            return t("top_bar.app_calculator").to_string();
        } else if lower.contains("ptyxis") || lower.contains("terminal") {
            return "Terminal".to_string();
        } else if lower.contains("texteditor")
            || lower.contains("text-editor")
            || lower.contains("gedit")
        {
            return t("top_bar.app_text_editor").to_string();
        } else if lower.contains("control-center") || lower.contains("settings") {
            return t("top_bar.app_settings").to_string();
        }
    }

    if let Some(t) = title {
        let trimmed = t.trim();
        let lower = trimmed.to_lowercase();
        if lower.contains("firefox") {
            return "Firefox".to_string();
        } else if lower.contains("libreoffice") || lower.contains("writer") {
            return "LibreOffice Writer".to_string();
        } else if lower.contains("calc") {
            return "LibreOffice Calc".to_string();
        } else if lower.contains("impress") {
            return "LibreOffice Impress".to_string();
        }
        if !trimmed.is_empty() {
            if let Some((_, last)) = trimmed.rsplit_once(" — ") {
                return last.trim().to_string();
            }
            if let Some((_, last)) = trimmed.rsplit_once(" - ") {
                return last.trim().to_string();
            }
            return trimmed.to_string();
        }
    }

    if let Some(id) = app_id {
        if let Some(last) = id.rsplit('.').next() {
            if !last.is_empty() {
                return last.to_string();
            }
        }
    }

    "Malus DE".to_string()
}

#[cfg(test)]
mod tests {
    use super::{build_topbar_glass_css, format_app_name, hit_test_topbar_slot_index};

    #[test]
    fn topbar_background_removes_shadows_and_uses_theme_foreground_color() {
        let off = build_topbar_glass_css(0.65, false);
        assert!(off.contains("background-color: transparent;"));
        assert!(!off.contains("text-shadow: none;"));

        let on = build_topbar_glass_css(0.65, true);
        assert!(on.contains("background-color: alpha(@window_bg_color,"));
        assert!(on.contains("color: @window_fg_color;"));
        assert!(on.contains("text-shadow: none;"));
        assert!(on.contains("-gtk-icon-shadow: none;"));
    }

    #[test]
    fn format_app_name_always_returns_branches_for_branches_windows() {
        assert_eq!(
            format_app_name(Some("dev.malus.Branches"), Some("Descargas")),
            "Branches"
        );
        assert_eq!(
            format_app_name(Some("dev.malus.Branches.Info"), Some("Foto.png")),
            "Branches"
        );
    }

    #[test]
    fn hit_test_topbar_slot_index_supports_fitts_top_edge_and_rejects_outside_bar() {
        let slots = [(8.0, 38.0), (44.0, 112.0), (118.0, 178.0), (184.0, 248.0)];
        // Borde superior absoluto (y = 0) y centro de barra deben detectar el menú correspondiente
        assert_eq!(hit_test_topbar_slot_index(&slots, 28.0, 20.0, 0.0), Some(0));
        assert_eq!(hit_test_topbar_slot_index(&slots, 28.0, 80.0, 14.0), Some(1));
        assert_eq!(hit_test_topbar_slot_index(&slots, 28.0, 150.0, 28.0), Some(2));
        // Hueco entre botones no activa ningún menú
        assert_eq!(hit_test_topbar_slot_index(&slots, 28.0, 115.0, 14.0), None);
        // Puntero debajo de la barra superior (sobre un popover abierto) no cambia de menú
        assert_eq!(hit_test_topbar_slot_index(&slots, 28.0, 150.0, 42.0), None);
    }
}

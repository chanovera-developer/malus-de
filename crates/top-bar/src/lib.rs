use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, Box as GtkBox, CssProvider, Orientation};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use libadwaita as adw;
use tracing::info;

pub mod services;
mod ui;

const STYLE_CSS: &str = include_str!("styles/style.css");

/// Adjunta la Barra Superior y el Centro de Control a la instancia compartida de `malus-de-shell`.
pub fn attach(app: &Application) {
    info!("Iniciando módulo Top Bar dentro de Malus DE Shell...");
    load_css();
    build_ui(app);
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
}

fn apply_topbar_accent_color(index: usize) {
    let css = malus_de_common::config::accent_color_css(index);
    TOPBAR_ACCENT_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn build_topbar_glass_css(opacity: f64) -> String {
    let scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    // Cada barra decide su fondo con la clase `topbar-has-bg` de su ventana.
    let bar_bg = {
        let bar_a = malus_de_common::config::scaled_liquid_glass_alpha(0.46, scale, 0.16, 0.86);
        let tinted = format!(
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
             window.malus-topbar .clock-label:hover {{ \
                 background-color: alpha(@window_fg_color, 0.08); \
             }} \
             window.malus-topbar button.topbar-btn:active, \
             window.malus-topbar button.topbar-btn:checked, \
             window.malus-topbar menubutton.topbar-btn>button:active, \
             window.malus-topbar menubutton.topbar-btn>button:checked {{ \
                 background-color: alpha(@window_fg_color, 0.12); \
             }}"
        )
        .replace("window.malus-topbar", "window.malus-topbar.topbar-has-bg");
        format!(
            "window.malus-topbar, \
             window.malus-topbar.background, \
             window.malus-topbar decoration, \
             window.malus-topbar .topbar-content {{ \
                 background: transparent; \
                 background-color: transparent; \
                 border-bottom: none; \
             }} {tinted}"
        )
    };
    // Los menús y paneles de la barra son de cristal de malus-de-ui, que toma esta misma
    // opacidad de la configuración.
    bar_bg
}

fn apply_topbar_liquid_glass_opacity(opacity: f64) {
    let css = build_topbar_glass_css(opacity);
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
        icon_theme.add_search_path(malus_de_common::paths::data_dir().join("icons"));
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
            sync_all_bars();
            schedule_secondary_bars_sync();
        });
        TOPBAR_MENUBAR_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(mb_monitor);
        });
    }
}

/// Una barra de menús: la principal (id 0, con el menú global) o la de una pantalla secundaria.
#[derive(Clone)]
struct TopBar {
    id: u64,
    /// Identidad de la pantalla (`None` = barra principal).
    key: Option<String>,
    monitor: Option<gtk4::gdk::Monitor>,
    window: ApplicationWindow,
    root: GtkBox,
    sync_vis: std::rc::Rc<dyn Fn()>,
}

thread_local! {
    static TOPBAR_BARS: std::cell::RefCell<Vec<TopBar>> = const { std::cell::RefCell::new(Vec::new()) };
    static TOPBAR_NEXT_BAR_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static TOPBAR_SECONDARY_SYNC_PENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn all_bars() -> Vec<TopBar> {
    TOPBAR_BARS.with(|b| b.borrow().clone())
}

/// Reaplica a todas las barras su modo de ocultación y su fondo.
fn sync_all_bars() {
    for bar in all_bars() {
        (bar.sync_vis)();
    }
}

fn redraw_all_bars() {
    for bar in all_bars() {
        bar.window.queue_draw();
    }
}

fn monitor_bar_key(monitor: &gtk4::gdk::Monitor) -> String {
    malus_de_common::config::menubar_display_key(
        monitor.manufacturer().as_deref(),
        monitor.model().as_deref(),
        monitor.connector().as_deref(),
    )
}

fn monitor_display_name(monitor: &gtk4::gdk::Monitor) -> String {
    monitor
        .description()
        .map(|d| d.to_string())
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| monitor_bar_key(monitor))
}

fn default_application() -> Option<Application> {
    gtk4::gio::Application::default().and_then(|a| a.downcast::<Application>().ok())
}

/// Recalcula las barras de las pantallas secundarias poco después (las pantallas y la
/// configuración pueden llegar en ráfaga).
fn schedule_secondary_bars_sync() {
    if TOPBAR_SECONDARY_SYNC_PENDING.with(|p| p.replace(true)) {
        return;
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(250), || {
        TOPBAR_SECONDARY_SYNC_PENDING.with(|p| p.set(false));
        if let Some(app) = default_application() {
            sync_secondary_bars(&app);
        }
    });
}

/// Crea o quita las barras de las pantallas secundarias según «Mostrar en la pantalla secundaria».
fn sync_secondary_bars(app: &Application) {
    let cfg = malus_de_common::config::MenuBarConfig::load();
    let mut wanted: Vec<(gtk4::gdk::Monitor, String)> = Vec::new();
    if cfg.show_on_secondary_displays && gtk4_layer_shell::is_supported() {
        if let Some(display) = gtk4::gdk::Display::default() {
            let displays_cfg = malus_de_common::config::DisplaysConfig::load();
            let primary = find_primary_gdk_monitor(&display, &displays_cfg);
            let monitors = display.monitors();
            for i in 0..monitors.n_items() {
                let Some(monitor) = monitors
                    .item(i)
                    .and_then(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
                else {
                    continue;
                };
                if Some(&monitor) == primary.as_ref() || !monitor.is_valid() {
                    continue;
                }
                let key = monitor_bar_key(&monitor);
                wanted.push((monitor, key));
            }
        }
    }

    let removed: Vec<TopBar> = TOPBAR_BARS.with(|bars| {
        let mut bars = bars.borrow_mut();
        let (keep, removed): (Vec<TopBar>, Vec<TopBar>) = bars.drain(..).partition(|bar| {
            bar.id == 0
                || wanted.iter().any(|(m, k)| {
                    bar.monitor.as_ref() == Some(m) && bar.key.as_deref() == Some(k.as_str())
                })
        });
        *bars = keep;
        removed
    });
    for bar in removed {
        info!("🖥 [TopBar] Quitando la barra de menús de {:?}", bar.key);
        ui::bar_registry::unregister_bar(bar.id);
        bar.window.destroy();
    }

    for (monitor, key) in wanted {
        let exists = TOPBAR_BARS.with(|bars| {
            bars.borrow()
                .iter()
                .any(|bar| bar.monitor.as_ref() == Some(&monitor))
        });
        if exists {
            continue;
        }
        let id = TOPBAR_NEXT_BAR_ID.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        info!("🖥 [TopBar] Creando la barra de menús de {key}");
        let bar = ui::bar_registry::building_bar(id, || {
            build_bar(app, id, Some(key.clone()), Some(monitor.clone()), None, false)
        });
        TOPBAR_BARS.with(|bars| bars.borrow_mut().push(bar));
    }
}

fn build_ui(app: &Application) {
    // Proxies de la VPN conectada (Ajustes > VPN > Proxies).
    crate::services::vpn_proxy::start();

    // Vaciado del basurero y «Optimizar el almacenamiento» (Ajustes > General > Almacenamiento).
    malus_de_common::housekeeping::start_background(std::time::Duration::from_secs(120));

    // Bandeja de apps externas (StatusNotifierItem): antes de construir las barras.
    ui::sni_tray::start();

    let (dbus_menu_service, registrar) = crate::services::dbusmenu::DbusMenuService::new();
    crate::services::dbusmenu::DbusMenuService::start_registrar_server(registrar);
    let dbus_service_arc = std::sync::Arc::new(dbus_menu_service);

    let menu_handles = ui::global_menu::create_global_menu_widget(dbus_service_arc.clone());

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

    services::battery::start(|| {
        ui::bar_registry::call(ui::bar_registry::Hook::Battery);
        ui::cc_controls::refresh_battery();
    });
    ui::cc_controls::init();
    services::focus::start();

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
                    gtk_menu,
                } => {
                    let window_keys = crate::services::dbusmenu::ActiveWindowKeys {
                        window_id,
                        pid,
                        x11_window,
                    };
                    services::focus::see_app(app_id.as_deref());
                    ui::control_center::close_control_center_if_not_editing();
                    sync_all_bars();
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
                    ui::global_menu::set_gtk_menu(&handles_clone, gtk_menu);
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
                    jobs_active,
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
                            jobs_active,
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
                    redraw_all_bars();
                }
                malus_de_common::ipc::IpcMessage::LiquidGlassOpacityChanged { opacity } => {
                    info!(
                        "✨ [TopBar] IPC LiquidGlassOpacityChanged recibido: opacity={:.2}",
                        opacity
                    );
                    apply_topbar_liquid_glass_opacity(opacity);
                    ui::control_center::redraw_control_center_surfaces();
                    redraw_all_bars();
                }
                malus_de_common::ipc::IpcMessage::BackdropLuminance {
                    control_center,
                    vibrant_text,
                } => {
                    let luma_changed = ui::cc_dnd::set_backdrop_luma(control_center as f64);
                    let mode_changed = ui::cc_dnd::set_compositor_vibrant(vibrant_text);
                    if luma_changed || mode_changed {
                        ui::control_center::redraw_control_center_surfaces();
                    }
                }
                malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig => {
                    info!("🖥 [TopBar] IPC ReloadDisplaysConfig recibido — reajustando top bar");
                    for bar in all_bars() {
                        bar.window.queue_resize();
                        bar.window.queue_draw();
                    }
                    // La pantalla principal puede haber cambiado.
                    schedule_secondary_bars_sync();
                }
                malus_de_common::ipc::IpcMessage::ReloadMenuBarConfig => {
                    info!("🎛 [TopBar] IPC ReloadMenuBarConfig recibido — aplicando Barra de menús");
                    apply_topbar_liquid_glass_opacity(
                        malus_de_common::config::load_liquid_glass_opacity(),
                    );
                    ui::status_tray::refresh_tray_visibility();
                    ui::sni_tray::refresh_allowed();
                    ui::control_center::refresh_control_center_layout();
                    ui::control_center::redraw_control_center_surfaces();
                    ui::power_profile::refresh_power_profile_visibility();
                    ui::auto_tiling::refresh_auto_tiling_visibility();
                    ui::clock::refresh_clock_now();
                    ui::system_menu::refresh_system_menu_logo();
                    sync_all_bars();
                    schedule_secondary_bars_sync();
                    redraw_all_bars();
                }
                malus_de_common::ipc::IpcMessage::ReloadControlCenterConfig => {
                    info!("✨ [TopBar] IPC ReloadControlCenterConfig recibido — actualizando apariencia del Centro de Control");
                    ui::control_center::redraw_control_center_surfaces();
                }
                malus_de_common::ipc::IpcMessage::AutoTilingChanged { enabled } => {
                    ui::auto_tiling::set_auto_tiling_visual(enabled);
                    redraw_all_bars();
                }
                malus_de_common::ipc::IpcMessage::ReloadDesktopDockConfig => {
                    ui::control_center::refresh_stage_manager_state();
                    ui::status_tray::refresh_tray_visibility();
                    redraw_all_bars();
                }
                malus_de_common::ipc::IpcMessage::KeyboardLayoutChanged { .. }
                | malus_de_common::ipc::IpcMessage::ReloadInputConfig => {
                    ui::status_tray::refresh_keyboard_layout_badge();
                }
                malus_de_common::ipc::IpcMessage::ActivateMenuItem { title } => {
                    ui::global_menu::activate_menu_item(&handles_clone, &title);
                }
                malus_de_common::ipc::IpcMessage::MenuItemsWanted => {
                    let listed = ui::menu_shortcuts::list(&handles_clone);
                    let _ = malus_de_common::ipc::send_ipc_message(&listed);
                }
                malus_de_common::ipc::IpcMessage::RunMenuItem { list, index } => {
                    ui::menu_shortcuts::run(list, index);
                }
                malus_de_common::ipc::IpcMessage::IdleLogout { locked } => {
                    ui::system_menu::log_out_after_idle(locked);
                }
                malus_de_common::ipc::IpcMessage::SessionLockChanged { locked } => {
                    services::usb_guard::set_locked(locked);
                    services::battery::set_locked(locked);
                }
                malus_de_common::ipc::IpcMessage::DisplaysOffChanged { off } => {
                    services::battery::set_displays_off(off);
                }
                malus_de_common::ipc::IpcMessage::ScreenCastStatus { active } => {
                    ui::recording_indicator::set_cast(active);
                }
                malus_de_common::ipc::IpcMessage::ScreenRecordingStatus {
                    is_recording,
                    elapsed_secs,
                } => {
                    services::focus::see_recording(is_recording);
                    ui::recording_indicator::update_recording_status(is_recording, elapsed_secs);
                }
                malus_de_common::ipc::IpcMessage::OpenWindowsChanged { windows } => {
                    services::focus::see_windows(&windows);
                }
                malus_de_common::ipc::IpcMessage::ScreenRecordingFinished { .. } => {
                    services::focus::see_recording(false);
                    ui::recording_indicator::update_recording_status(false, 0);
                }
                malus_de_common::ipc::IpcMessage::ToggleNotificationCenter
                | malus_de_common::ipc::IpcMessage::HideControlCenter => {
                    ui::control_center::close_control_center_if_not_editing();
                }
                malus_de_common::ipc::IpcMessage::EndControlCenterEditing => {
                    ui::control_center::end_control_center_editing();
                }
                malus_de_common::ipc::IpcMessage::EditControlCenter => {
                    ui::control_center::edit_control_center();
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
                    let bars = all_bars();
                    for bar in &bars {
                        bar.root.add_css_class("topbar-lang-transition-out");
                    }
                    let fades: Vec<(ApplicationWindow, f64)> = bars
                        .iter()
                        .map(|bar| (bar.window.clone(), bar.window.opacity()))
                        .collect();
                    let started = std::time::Instant::now();
                    let duration_ms = 180.0_f64;
                    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                        let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms)
                            .clamp(0.0, 1.0);
                        let eased = t * t * t;
                        for (win, start_opacity) in &fades {
                            win.set_opacity((start_opacity * (1.0 - eased)).clamp(0.0, 1.0));
                            win.queue_draw();
                        }
                        if t >= 1.0 {
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    });
                }
                _ => {}
            }
        }
    });

    if let Some(display) = gtk4::gdk::Display::default() {
        display.monitors().connect_items_changed(move |_, _, _, _| {
            for bar in all_bars() {
                bar.window.queue_resize();
                bar.window.queue_draw();
            }
            schedule_secondary_bars_sync();
        });
    }

    std::thread::spawn(move || {
        loop {
            if let Ok(stream) = malus_de_common::ipc::connect_ipc_socket() {
                // Sin regiones todavía: el compositor contesta si sabe dibujar el cristal del Centro
                // de Control y sus textos vibrantes.
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::SetControlCenterGlassRegions {
                        regions: Vec::new(),
                        editing: 0.0,
                    },
                );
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

    ui::privacy_indicator::start();
    services::usb_guard::start();

    let primary_monitor = gtk4::gdk::Display::default().and_then(|display| {
        find_primary_gdk_monitor(&display, &malus_de_common::config::DisplaysConfig::load())
    });
    let entering_from_lang = malus_de_common::i18n::consume_language_transition_flag();
    let primary = ui::bar_registry::building_bar(0, || {
        build_bar(
            app,
            0,
            None,
            primary_monitor,
            Some(menu_handles.container.clone().upcast()),
            entering_from_lang,
        )
    });
    TOPBAR_BARS.with(|bars| bars.borrow_mut().push(primary));
    sync_secondary_bars(app);
}

/// Construye una barra de menús. La principal (`key == None`) lleva el menú global; las de las
/// pantallas secundarias, todo lo demás (menú del sistema, indicadores, bandeja y reloj).
fn build_bar(
    app: &Application,
    id: u64,
    key: Option<String>,
    monitor: Option<gtk4::gdk::Monitor>,
    global_menu: Option<gtk4::Widget>,
    fade_in: bool,
) -> TopBar {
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
        if let Some(ref mon) = monitor {
            window.set_monitor(mon);
        }
        window.set_layer(Layer::Top);
        // El compositor lleva siempre la barra principal a la pantalla principal; las
        // secundarias se quedan en la suya.
        window.set_namespace(if key.is_none() {
            "malus-top-bar"
        } else {
            "malus-top-bar-secondary"
        });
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

    // 1. Zona Izquierda: Menú del sistema + Global Menu (solo en la barra principal)
    let left_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(gtk4::Align::Center)
        .spacing(4)
        .build();
    left_box.append(&ui::system_menu::create_system_menu());
    if let Some(ref menu) = global_menu {
        left_box.append(menu);
    }

    // 2. Zona Central: Espaciador expansible
    let center_spacer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .hexpand(true)
        .build();

    // 3. Zona Derecha: Indicador de grabación + Cámara y micrófono + Auto-Tiling + Power Mode + Tray + Clock
    let right_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .valign(gtk4::Align::Center)
        .spacing(6)
        .build();
    right_box.append(&ui::recording_indicator::cast_button());
    right_box.append(&ui::recording_indicator::create_recording_indicator_widget());
    right_box.append(&ui::privacy_indicator::create_privacy_indicator_widget());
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
        root_click.connect_pressed(move |gesture, _, x, y| {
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
            } else if gesture.current_button() == 1 && ui::control_center::return_from_submenu() {
                // El clic se queda aquí: si llegara al botón, además lo conmutaría y cerraría todo.
                gesture.set_state(gtk4::EventSequenceState::Claimed);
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
        let key_c = key.clone();
        let last_mode_c = last_applied_mode;
        let last_reg_c = last_input_region;
        let custom_reg_c = has_custom_input_region;
        std::rc::Rc::new(move || {
            // Cada barra tiene su propio modo de ocultación y su propio fondo.
            let cfg = malus_de_common::config::MenuBarConfig::load();
            let (mode, show_background) = match key_c.as_deref() {
                None => (cfg.auto_hide_mode, cfg.show_background),
                Some(k) => {
                    let bar = cfg.secondary_bar(k);
                    (bar.auto_hide_mode, bar.show_background)
                }
            };
            // El Centro de Control lo lee para colocarse bajo esta barra.
            unsafe {
                win_c.set_data("topbar_auto_hide_mode", mode);
            }
            if win_c.has_css_class("topbar-has-bg") != show_background {
                if show_background {
                    win_c.add_css_class("topbar-has-bg");
                } else {
                    win_c.remove_css_class("topbar-has-bg");
                }
                ui::system_menu::refresh_system_menu_logo();
            }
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

    attach_bar_context_menu(&root_box, key.clone(), monitor.clone(), sync_bar_vis.clone());

    if fade_in {
        root_box.add_css_class("topbar-lang-transition-in");
        window.set_opacity(0.0);
    }

    window.set_child(Some(&revealer));
    window.present();
    attach_topbar_menu_scrub(&window, &root_box);
    sync_bar_vis();
    if fade_in {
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
        let sync_init = std::rc::Rc::downgrade(&sync_bar_vis);
        glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
            if let Some(sync_init) = sync_init.upgrade() {
                sync_init();
            }
        });
    }

    TopBar {
        id,
        key,
        monitor,
        window,
        root: root_box,
        sync_vis: sync_bar_vis,
    }
}

/// Guarda la configuración de la barra de menús y avisa a Ajustes y a las demás barras.
fn save_menubar_config(cfg: &malus_de_common::config::MenuBarConfig) {
    if let Err(err) = cfg.save() {
        tracing::warn!("No se pudo guardar la configuración de la barra de menús: {err}");
    }
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::ReloadMenuBarConfig,
    );
}

/// Fila de menú con marca de verificación (alineada aunque no esté marcada).
fn bar_context_check_row(label: &str, checked: bool) -> gtk4::Button {
    let check: Option<&str> = Some("object-select-symbolic");
    let (btn, _) = ui::system_menu::create_menu_item_widget(check, label, None, false);
    // La marca es el primer icono de la fila: invisible si no está marcada.
    fn first_image(w: &gtk4::Widget) -> Option<gtk4::Image> {
        if let Some(img) = w.downcast_ref::<gtk4::Image>() {
            return Some(img.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            if let Some(img) = first_image(&c) {
                return Some(img);
            }
            child = c.next_sibling();
        }
        None
    }
    if let Some(img) = first_image(btn.upcast_ref()) {
        img.set_opacity(if checked { 1.0 } else { 0.0 });
    }
    btn
}

/// Menú contextual de la barra (clic secundario en una zona libre): configuración, ocultación
/// automática de esta barra y barras en las pantallas secundarias.
fn attach_bar_context_menu(
    root_box: &GtkBox,
    key: Option<String>,
    monitor: Option<gtk4::gdk::Monitor>,
    sync_vis: std::rc::Rc<dyn Fn()>,
) {
    let sync_vis = std::rc::Rc::downgrade(&sync_vis);
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(gtk4::gdk::BUTTON_SECONDARY);
    let root_weak = root_box.downgrade();
    gesture.connect_pressed(move |gesture, _, x, y| {
        let Some(root) = root_weak.upgrade() else {
            return;
        };
        // Sobre un botón de la barra no: solo en las zonas libres.
        let mut cur = root.pick(x, y, gtk4::PickFlags::DEFAULT);
        while let Some(w) = cur {
            if w == *root.upcast_ref::<gtk4::Widget>() {
                break;
            }
            if w.is::<gtk4::Button>() || w.is::<gtk4::MenuButton>() || w.is::<gtk4::Popover>() {
                return;
            }
            cur = w.parent();
        }
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        ui::control_center::close_control_center_if_not_editing();
        show_bar_context_menu(&root, x, y, key.clone(), monitor.clone(), sync_vis.clone());
    });
    root_box.add_controller(gesture);
}

fn show_bar_context_menu(
    root: &GtkBox,
    x: f64,
    y: f64,
    key: Option<String>,
    monitor: Option<gtk4::gdk::Monitor>,
    sync_vis: std::rc::Weak<dyn Fn()>,
) {
    use malus_de_common::i18n::t;

    let popover = gtk4::Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Bottom)
        .halign(gtk4::Align::Start)
        .build();
    popover.set_parent(root);
    popover.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.set_offset(0, 4);
    ui::theme::register_popover(&popover);

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(258)
        .margin_top(2)
        .margin_bottom(2)
        .build();

    // 1. Configuración de la barra de menús…
    let (settings_row, _) =
        ui::system_menu::create_menu_item_widget(None, t("top_bar.bar_ctx_settings"), None, false);
    {
        let pop = popover.downgrade();
        settings_row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            ui::branches_menu::spawn_settings_panel("menubar");
        });
    }
    content.append(&settings_row);

    // 2. Ocultar automáticamente la barra de menús › (las opciones de Ajustes, para esta barra)
    let (auto_hide_row, _) =
        ui::system_menu::create_menu_item_widget(None, t("top_bar.bar_ctx_auto_hide"), None, true);
    let sub_pop = gtk4::Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Right)
        .build();
    // Dentro del menú padre: así un clic en el submenú no cuenta como clic fuera.
    sub_pop.set_parent(&auto_hide_row);
    ui::theme::register_popover(&sub_pop);
    {
        let row_weak = auto_hide_row.downgrade();
        sub_pop.connect_map(move |sp| {
            if let Some(row) = row_weak.upgrade() {
                sp.set_pointing_to(Some(&gtk4::gdk::Rectangle::new(
                    0,
                    0,
                    row.width(),
                    row.height(),
                )));
            }
        });
    }
    let sub_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(220)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    let current_mode = malus_de_common::config::MenuBarConfig::load().auto_hide_for(key.as_deref());
    const AUTO_HIDE_KEYS: [&str; 4] = [
        "settings_menubar.auto_hide_fullscreen",
        "settings_menubar.auto_hide_always",
        "settings_menubar.auto_hide_desktop",
        "settings_menubar.auto_hide_never",
    ];
    for (idx, label_key) in AUTO_HIDE_KEYS.iter().enumerate() {
        let mode = idx as u8;
        let row = bar_context_check_row(t(label_key), mode == current_mode);
        let pop = popover.downgrade();
        let key_c = key.clone();
        let name = monitor.as_ref().map(monitor_display_name).unwrap_or_default();
        let sync_c = sync_vis.clone();
        row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            let mut cfg = malus_de_common::config::MenuBarConfig::load();
            cfg.set_auto_hide_for(key_c.as_deref(), mode, &name);
            // Como en Ajustes: una barra que se oculta necesita fondo para leerse al aparecer.
            if matches!(mode, 1 | 2) {
                match key_c.as_deref() {
                    None => cfg.show_background = true,
                    Some(k) => {
                        if let Some(bar) = cfg.secondary_bars.get_mut(k) {
                            bar.show_background = true;
                        }
                    }
                }
            }
            save_menubar_config(&cfg);
            if let Some(sync) = sync_c.upgrade() {
                sync();
            }
        });
        sub_box.append(&row);
    }
    malus_de_ui::popover::set_content(&sub_pop, &sub_box);
    sub_pop.set_offset(0, 0);
    {
        let sp = sub_pop.downgrade();
        auto_hide_row.connect_clicked(move |_| {
            if let Some(sp) = sp.upgrade() {
                sp.popup();
            }
        });
    }
    {
        let sp = sub_pop.downgrade();
        let enter = gtk4::EventControllerMotion::new();
        enter.connect_enter(move |_, _, _| {
            if let Some(sp) = sp.upgrade() {
                if !sp.is_visible() {
                    sp.popup();
                }
            }
        });
        auto_hide_row.add_controller(enter);
    }
    content.append(&auto_hide_row);

    // 3. Mostrar fondo de la barra de menús (de esta barra; Ajustes lo refleja)
    let show_background = {
        let cfg = malus_de_common::config::MenuBarConfig::load();
        match key.as_deref() {
            None => cfg.show_background,
            Some(k) => cfg.secondary_bar(k).show_background,
        }
    };
    let background_row =
        bar_context_check_row(t("top_bar.bar_ctx_show_background"), show_background);
    {
        let pop = popover.downgrade();
        let key_c = key.clone();
        let name = monitor.as_ref().map(monitor_display_name).unwrap_or_default();
        let sync_c = sync_vis.clone();
        background_row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            let mut cfg = malus_de_common::config::MenuBarConfig::load();
            match key_c.as_deref() {
                None => cfg.show_background = !cfg.show_background,
                Some(k) => {
                    let mut bar = cfg.secondary_bar(k);
                    bar.show_background = !bar.show_background;
                    if !name.is_empty() {
                        bar.name = name.clone();
                    }
                    cfg.secondary_bars.insert(k.to_string(), bar);
                }
            }
            save_menubar_config(&cfg);
            if let Some(sync) = sync_c.upgrade() {
                sync();
            }
        });
    }
    content.append(&background_row);

    // 4. Mostrar en la pantalla secundaria
    let show_secondary = malus_de_common::config::MenuBarConfig::load().show_on_secondary_displays;
    let secondary_row = bar_context_check_row(t("top_bar.bar_ctx_show_secondary"), show_secondary);
    {
        let pop = popover.downgrade();
        secondary_row.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            let mut cfg = malus_de_common::config::MenuBarConfig::load();
            cfg.show_on_secondary_displays = !cfg.show_on_secondary_displays;
            save_menubar_config(&cfg);
            schedule_secondary_bars_sync();
        });
    }
    content.append(&secondary_row);

    // Al pasar a las demás filas se cierra el submenú.
    for row in [&settings_row, &background_row, &secondary_row] {
        let sp = sub_pop.downgrade();
        let enter = gtk4::EventControllerMotion::new();
        enter.connect_enter(move |_, _, _| {
            if let Some(sp) = sp.upgrade() {
                if sp.is_visible() {
                    sp.popdown();
                }
            }
        });
        row.add_controller(enter);
    }

    malus_de_ui::popover::set_content(&popover, &content);

    popover.set_offset(0, 4);
    {
        let sp = sub_pop.downgrade();
        let sync_c = sync_vis.clone();
        popover.connect_closed(move |p| {
            if let Some(sp) = sp.upgrade() {
                sp.popdown();
            }
            // La barra puede ocultarse de nuevo (modo automático).
            if let Some(sync) = sync_c.upgrade() {
                sync();
            }
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
    }
    popover.popup();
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
        } else if lower == "dev.malus.notes" || lower == "malus-de-notes" {
            return t("notes.app_name").to_string();
        } else if lower == "gimp" || lower.starts_with("org.gimp") {
            // Su nombre completo no deja sitio a sus once menús.
            return "GIMP".to_string();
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
        let css = build_topbar_glass_css(0.65);
        // Sin fondo por defecto; el tinte solo para las barras con `topbar-has-bg`.
        assert!(css.contains("background-color: transparent;"));
        assert!(css.contains("window.malus-topbar.topbar-has-bg .topbar-content"));
        assert!(css.contains("background-color: alpha(@window_bg_color,"));
        assert!(css.contains("color: @window_fg_color;"));
        assert!(css.contains("text-shadow: none;"));
        assert!(css.contains("-gtk-icon-shadow: none;"));
        assert!(!css.contains("window.malus-topbar .topbar-content label"));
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
    fn format_app_name_is_short_for_gimp() {
        for title in ["Programa de manipulación de imágenes de GNU", "[foto] (importada)-1.0 (Color RGB) 640x400 – GIMP"] {
            assert_eq!(format_app_name(Some("gimp"), Some(title)), "GIMP");
        }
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

mod app_window;
mod batch_rename;
mod db;
mod file_chooser;
mod sheet_dialogs;
mod file_manager_dbus;
mod folder_pane;
mod fs_backend;
mod finder_popover;
mod glass_pill;
mod info_window;
mod job_ui;
mod jobs;
mod malus_link_view;
mod network;
mod operations;
mod path_bar;
mod quick_look;
mod settings_window;
mod sidebar;
mod state;
mod status_bar;
mod terminal_drawer;
mod terminal_emu;
mod toolbar_customizer;
mod toolbar_layout;
mod view_options;
mod views;

use app_window::BranchesWindow;
use clap::{CommandFactory, FromArgMatches, Parser};
use gtk4::gdk::Display;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{Application, CssProvider};
use malus_de_common::i18n::t;
use malus_de_common::logging::init_logging;
use std::path::{Path, PathBuf};

use fs_backend::{percent_decode_file_uri, FileItem};
use quick_look::QuickLook;

const APP_ID: &str = "dev.malus.Branches";

#[derive(Parser, Debug, Clone)]
#[command(name = "malus-de-branches")]
#[command(
    about = "Branches - Explorador de Archivos Nativo de Malus DE (inspirado fielmente en macOS Finder)"
)]
struct Args {
    /// Abrir previsualización Quick Look para un archivo específico
    #[arg(short = 'q', long = "quick-look", value_name = "ARCHIVO")]
    quick_look: Option<PathBuf>,

    /// Abrir ventana Obtener información para un archivo o carpeta
    #[arg(long = "info", value_name = "RUTA")]
    info: Option<PathBuf>,

    /// Abrir diálogo de compartir vía AirDrop / Malus Link para una ruta
    #[arg(long = "share", value_name = "RUTA")]
    share: Option<PathBuf>,

    /// Abrir una nueva ventana de Branches aunque ya exista una instancia abierta
    #[arg(long = "new-window")]
    new_window: bool,

    /// Abrir la ventana de Configuración de Branches
    #[arg(long = "settings")]
    settings: bool,

    /// Archivo JSON temporal (0600) con actividad de continuidad Graft (ADR 0018)
    #[arg(long = "graft", value_name = "ARCHIVO", hide = true)]
    graft: Option<PathBuf>,

    /// Ejecutar como servicio D-Bus en segundo plano (activación org.freedesktop.FileManager1)
    #[arg(long = "gapplication-service", hide = true)]
    gapplication_service: bool,

    /// Panel Abrir/Guardar para el portal: `open`, `save` o `save-files` (ADR 0016)
    #[arg(long = "file-chooser", value_name = "MODO", hide = true)]
    file_chooser: Option<String>,

    #[arg(long = "fc-title", hide = true, allow_hyphen_values = true)]
    fc_title: Option<String>,

    #[arg(long = "fc-accept-label", hide = true, allow_hyphen_values = true)]
    fc_accept_label: Option<String>,

    #[arg(long = "fc-multiple", hide = true)]
    fc_multiple: bool,

    #[arg(long = "fc-directory", hide = true)]
    fc_directory: bool,

    #[arg(long = "fc-current-name", hide = true, allow_hyphen_values = true)]
    fc_current_name: Option<String>,

    #[arg(long = "fc-current-folder", hide = true, allow_hyphen_values = true)]
    fc_current_folder: Option<PathBuf>,

    /// Filtros en JSON: `[["Nombre", [[0, "*.png"], [1, "image/jpeg"]]], ...]`
    #[arg(long = "fc-filters", hide = true, allow_hyphen_values = true)]
    fc_filters: Option<String>,

    #[arg(long = "fc-current-filter", hide = true, allow_hyphen_values = true)]
    fc_current_filter: Option<String>,

    /// Archivos a guardar en modo `save-files`, como lista JSON de rutas
    #[arg(long = "fc-files", hide = true, allow_hyphen_values = true)]
    fc_files: Option<String>,

    /// Sin ventana que lo pida: ventana suelta en vez de hoja anclada
    #[arg(long = "fc-standalone", hide = true)]
    fc_standalone: bool,

    /// Ruta o URI inicial a abrir (ej: /ruta, file:///..., trash:///, por defecto: $HOME)
    #[arg(value_name = "RUTA")]
    path: Option<String>,
}

pub(crate) fn trash_files_dir(home: &Path, xdg_data_home: Option<&Path>) -> PathBuf {
    let data_home = xdg_data_home
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".local/share"));
    data_home.join("Trash/files")
}

pub(crate) fn is_trash_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.eq_ignore_ascii_case("trash://")
        || trimmed.eq_ignore_ascii_case("trash:///")
        || trimmed.to_ascii_lowercase().starts_with("trash:///")
}

fn is_applications_uri(raw: &str) -> bool {
    let trimmed = raw.trim().to_ascii_lowercase();
    trimmed == "@applications"
        || trimmed == "applications:"
        || trimmed == "applications://"
        || trimmed.starts_with("applications:///")
}

fn is_recents_uri(raw: &str) -> bool {
    let trimmed = raw.trim().to_ascii_lowercase();
    trimmed == "@recents"
        || trimmed == "recents:"
        || trimmed == "recents://"
        || trimmed.starts_with("recents:///")
}

fn parse_branches_action_uri(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let rest = trimmed
        .strip_prefix("branches-action://")
        .or_else(|| trimmed.strip_prefix("branches-action:"))?;
    match rest.trim_matches('/') {
        "search" => Some("search"),
        "smart-folder" => Some("smart-folder"),
        "go-to-folder" => Some("go-to-folder"),
        "connect-server" => Some("connect-server"),
        "settings" => Some("settings"),
        "new-window" => Some("new-window"),
        _ => None,
    }
}

fn resolve_cli_target_path(raw: &str, home: &Path, xdg_data_home: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim();
    if is_trash_uri(trimmed) {
        return trash_files_dir(home, xdg_data_home);
    }
    if trimmed.starts_with("file://") {
        if let Some(decoded) = percent_decode_file_uri(trimmed) {
            return decoded;
        }
    }
    if trimmed == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Quick Look abierto desde el escritorio (`MALUS_QL_NAV`): las flechas se envían al escritorio
/// por stdout (`nav up|down|left|right`), que mueve su selección y responde por stdin con
/// `show\t<x>\t<y>\t<w>\t<h>\t<ruta>` (rectángulo del icono, vacío si no se conoce).
fn connect_desktop_quick_look_nav(ql: &std::rc::Rc<QuickLook>) {
    use std::collections::HashMap;
    use std::io::{BufRead, Write};

    let rects: std::rc::Rc<std::cell::RefCell<HashMap<std::path::PathBuf, (f64, f64, f64, f64)>>> =
        Default::default();
    let rects_p = rects.clone();
    ql.set_zoom_source_provider(Some(std::rc::Rc::new(move |it: &FileItem| {
        rects_p.borrow().get(&it.path).copied()
    })));
    ql.set_zoom_source_space(malus_de_common::ipc::QuickLookZoomSpace::DesktopIcons);
    ql.set_navigate_handler(Some(std::rc::Rc::new(|key| {
        let dir = match key {
            gtk4::gdk::Key::Up => "up",
            gtk4::gdk::Key::Down => "down",
            gtk4::gdk::Key::Left => "left",
            gtk4::gdk::Key::Right => "right",
            _ => return false,
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "nav {dir}").and_then(|_| out.flush()).is_ok()
    })));

    let (tx, rx) = async_channel::unbounded::<(std::path::PathBuf, Option<(f64, f64, f64, f64)>)>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let mut parts = line.splitn(6, '\t');
            if parts.next() != Some("show") {
                continue;
            }
            let nums: Vec<Option<f64>> = (0..4).map(|_| parts.next().and_then(|v| v.parse().ok())).collect();
            let Some(path) = parts.next().filter(|p| !p.is_empty()) else {
                continue;
            };
            let rect = match nums.as_slice() {
                [Some(x), Some(y), Some(w), Some(h)] => Some((*x, *y, *w, *h)),
                _ => None,
            };
            if tx.send_blocking((std::path::PathBuf::from(path), rect)).is_err() {
                break;
            }
        }
    });
    let ql_weak = std::rc::Rc::downgrade(ql);
    gtk4::glib::spawn_future_local(async move {
        while let Ok((path, rect)) = rx.recv().await {
            let Some(ql) = ql_weak.upgrade() else { break };
            let Some(item) = FileItem::from_path(&path) else {
                continue;
            };
            match rect {
                Some(r) => {
                    rects.borrow_mut().insert(path, r);
                }
                None => {
                    rects.borrow_mut().remove(&path);
                }
            }
            ql.update_if_open(&item);
        }
    });
}

fn main() {
    let process_start = std::time::Instant::now();
    let _ = malus_de_common::i18n::init();
    // El panel Abrir/Guardar responde por stdout: sus logs van a stderr.
    if std::env::args().any(|a| a == "--file-chooser" || a.starts_with("--file-chooser=")) {
        malus_de_common::logging::init_logging_stderr("malus_de_branches");
    } else {
        init_logging("malus_de_branches");
    }
    let _ = malus_de_common::config::setup_isolated_session_environment();

    let _ = gtk4::init();
    if let Err(err) = libadwaita::init() {
        tracing::warn!("Aviso al inicializar libadwaita: {:?}", err);
    }

    let matches = Args::command()
        .about(t("branches.app.cli_about"))
        .mut_arg("quick_look", |arg| {
            arg.help(t("branches.app.cli_quick_look"))
                .value_name(t("branches.app.cli_val_file"))
        })
        .mut_arg("info", |arg| {
            arg.help(t("branches.app.cli_info"))
                .value_name(t("branches.app.cli_val_path"))
        })
        .mut_arg("share", |arg| {
            arg.help(t("branches.app.cli_share"))
                .value_name(t("branches.app.cli_val_path"))
        })
        .mut_arg("new_window", |arg| {
            arg.help(t("branches.app.cli_new_window"))
        })
        .mut_arg("settings", |arg| {
            arg.help(t("branches.app.cli_settings"))
        })
        .mut_arg("path", |arg| {
            arg.help(t("branches.app.cli_path"))
                .value_name(t("branches.app.cli_val_path"))
        })
        .get_matches();
    let args = Args::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());

    if let Some(raw_mode) = args.file_chooser.as_deref() {
        let Some(mode) = file_chooser::ChooserMode::parse(raw_mode) else {
            eprintln!("--file-chooser: modo desconocido «{raw_mode}» (open, save o save-files)");
            std::process::exit(2);
        };
        let opts = file_chooser::ChooserOptions {
            mode,
            title: args.fc_title.clone(),
            accept_label: args.fc_accept_label.clone(),
            multiple: args.fc_multiple,
            directory: args.fc_directory,
            current_name: args.fc_current_name.clone(),
            current_folder: args.fc_current_folder.clone(),
            filters: file_chooser::parse_filters(args.fc_filters.as_deref()),
            current_filter: file_chooser::parse_filter(args.fc_current_filter.as_deref()),
            files: file_chooser::parse_files(args.fc_files.as_deref()),
        };
        let accepted = std::rc::Rc::new(std::cell::Cell::new(false));
        let app = Application::builder()
            .application_id(if args.fc_standalone {
                file_chooser::STANDALONE_APP_ID
            } else {
                file_chooser::APP_ID
            })
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.connect_startup(|_| {
            load_custom_css();
        });
        {
            let accepted = accepted.clone();
            app.connect_activate(move |app| {
                file_chooser::present(app, opts.clone(), accepted.clone());
            });
        }
        app.run_with_args::<&str>(&[]);
        std::process::exit(if accepted.get() { 0 } else { 1 });
    }

    if let Some(ql_path) = args.quick_look {
        let app = Application::builder()
            .application_id("dev.malus.Branches.QuickLook")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.connect_startup(|_| {
            load_custom_css();
        });
        app.connect_activate(move |app| {
            if let Some(item) = FileItem::from_path(&ql_path) {
                let ql = QuickLook::new();
                if std::env::var_os("MALUS_QL_NAV").is_some() {
                    connect_desktop_quick_look_nav(&ql);
                }
                ql.show_standalone(app, &item);
                tracing::info!(
                    "Quick Look standalone listo desde arranque en {} ms ({:?})",
                    process_start.elapsed().as_millis(),
                    ql_path
                );
            } else {
                tracing::warn!("No se pudo crear vista Quick Look para {:?}", ql_path);
            }
        });
        app.run_with_args::<&str>(&[]);
        return;
    }

    if let Some(info_path) = args.info {
        let app = Application::builder()
            .application_id("dev.malus.Branches.Info")
            .build();
        app.connect_startup(|_| {
            load_custom_css();
        });
        app.connect_activate(move |app| {
            info_window::show_get_info_standalone(app, info_path.clone());
        });
        app.run_with_args::<&str>(&[]);
        return;
    }

    if let Some(share_path) = args.share {
        let app = Application::builder()
            .application_id("dev.malus.Branches.Share")
            .build();
        app.connect_startup(|_| {
            load_custom_css();
        });
        app.connect_activate(move |app| {
            app_window::share_paths_via_malus_link(None, Some(app), vec![share_path.clone()]);
        });
        app.run_with_args::<&str>(&[]);
        return;
    }

    let is_settings_request = args.settings
        || args
            .path
            .as_deref()
            .and_then(parse_branches_action_uri)
            == Some("settings");
    if is_settings_request {
        let app = Application::builder()
            .application_id("dev.malus.Branches.Settings")
            .build();
        app.connect_startup(|_| {
            load_custom_css();
        });
        app.connect_activate(|app| {
            settings_window::show_branches_settings_window(Some(app));
        });
        app.run_with_args::<&str>(&[]);
        return;
    }

    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let mut graft_view_mode: Option<String> = None;
    let requested_arg: Option<String> = if let Some(graft_path) = args.graft.as_deref() {
        let raw_json = std::fs::read_to_string(graft_path).ok();
        let _ = std::fs::remove_file(graft_path);
        raw_json
            .and_then(|s| serde_json::from_str::<malus_de_common::graft::GraftActivity>(&s).ok())
            .filter(|act| act.validate().is_ok())
            .and_then(|act| {
                if let Some(vm) = act.state.get("view_mode").and_then(|v| v.as_str()) {
                    if matches!(vm, "icon" | "list" | "column" | "gallery") {
                        graft_view_mode = Some(vm.to_string());
                    }
                }
                match act.target {
                    malus_de_common::graft::GraftTarget::File { path, is_dir, .. } => {
                        let resolved = malus_de_common::graft::resolve_portable_path(&path)
                            .unwrap_or_else(|| PathBuf::from(&path));
                        let target_dir = if is_dir {
                            resolved
                        } else {
                            resolved
                                .parent()
                                .map(Path::to_path_buf)
                                .unwrap_or_else(|| home.clone())
                        };
                        Some(target_dir.to_string_lossy().to_string())
                    }
                    _ => None,
                }
            })
    } else if let Some(raw) = args.path.as_deref() {
        if is_applications_uri(raw) {
            Some("applications://".to_string())
        } else if is_recents_uri(raw) {
            Some("recents://".to_string())
        } else if let Some(action) = parse_branches_action_uri(raw) {
            Some(format!("branches-action://{action}"))
        } else {
            let resolved = resolve_cli_target_path(raw, &home, xdg_data_home.as_deref());
            if is_trash_uri(raw) {
                let _ = std::fs::create_dir_all(&resolved);
            }
            Some(resolved.to_string_lossy().to_string())
        }
    } else if args.new_window {
        Some("branches-action://new-window".to_string())
    } else {
        None
    };

    let open_default_window = |app: &Application, home_dir: &Path| {
        let cfg = malus_de_common::config::BranchesConfig::load();
        match settings_window::resolve_new_window_startup_path(&cfg.new_window_target, home_dir) {
            Some(path) => {
                let window = BranchesWindow::new(app, path);
                window.present();
            }
            None => {
                let window = BranchesWindow::new(app, home_dir.to_path_buf());
                window.show_recents();
                window.present();
            }
        }
    };

    let mut app_flags = gio::ApplicationFlags::HANDLES_OPEN;
    if args.gapplication_service {
        app_flags |= gio::ApplicationFlags::IS_SERVICE;
    }

    let app = Application::builder()
        .application_id(APP_ID)
        .flags(app_flags)
        .build();
    if args.gapplication_service {
        app.set_inactivity_timeout(15_000);
    }

    let default_home = home.clone();
    let startup_home = home.clone();
    let startup_data_home = xdg_data_home.clone();
    app.connect_startup(move |app| {
        load_custom_css();
        start_branches_ipc_listener();
        file_manager_dbus::register_file_manager_service(
            app,
            startup_home.clone(),
            startup_data_home.clone(),
        );
    });

    app.connect_shutdown(|_| {
        file_manager_dbus::unregister_file_manager_service();
    });

    app.connect_activate(move |app| {
        open_default_window(app, &default_home);
    });

    let open_home = home;
    let open_data_home = xdg_data_home;
    let pending_graft_view = std::cell::RefCell::new(graft_view_mode);
    app.connect_open(move |app, files, _hint| {
        let open_in_tabs = malus_de_common::config::BranchesConfig::load().open_folders_in_tabs;
        let apply_view_mode = pending_graft_view.borrow_mut().take();
        for file in files {
            let uri = file.uri();
            if is_applications_uri(uri.as_str()) {
                if open_in_tabs {
                    if let Some(existing) = app_window::active_open_window() {
                        existing.open_target_in_new_tab("@applications");
                        existing.present();
                        continue;
                    }
                }
                let window = BranchesWindow::new(app, open_home.clone());
                window.show_applications();
                window.present();
                continue;
            }
            if is_recents_uri(uri.as_str()) {
                if open_in_tabs {
                    if let Some(existing) = app_window::active_open_window() {
                        existing.open_target_in_new_tab("@recents");
                        existing.present();
                        continue;
                    }
                }
                let window = BranchesWindow::new(app, open_home.clone());
                window.show_recents();
                window.present();
                continue;
            }
            if let Some(action) = parse_branches_action_uri(uri.as_str()) {
                if action == "settings" {
                    settings_window::spawn_branches_settings_process();
                    continue;
                }
                if action == "new-window" {
                    open_default_window(app, &open_home);
                    continue;
                }
                let window = BranchesWindow::new(app, open_home.clone());
                window.present();
                match action {
                    "search" => window.open_search_focus(),
                    "smart-folder" => window.open_smart_folder_search(),
                    "go-to-folder" => window.open_go_to_folder_dialog(),
                    "connect-server" => window.open_connect_server(),
                    _ => {}
                }
                continue;
            }
            let resolved = if is_trash_uri(uri.as_str()) {
                let trash = trash_files_dir(&open_home, open_data_home.as_deref());
                let _ = std::fs::create_dir_all(&trash);
                trash
            } else if let Some(path) = file.path() {
                path
            } else {
                resolve_cli_target_path(uri.as_str(), &open_home, open_data_home.as_deref())
            };
            if open_in_tabs {
                if let Some(existing) = app_window::active_open_window() {
                    existing.open_new_tab(Some(resolved));
                    if let Some(ref vm) = apply_view_mode {
                        existing.apply_graft_view_mode(vm);
                    }
                    existing.present();
                    continue;
                }
            }
            let window = BranchesWindow::new(app, resolved);
            if let Some(ref vm) = apply_view_mode {
                window.apply_graft_view_mode(vm);
            }
            window.present();
        }
    });

    if let Some(arg_str) = requested_arg {
        app.run_with_args(&["malus-de-branches", arg_str.as_str()]);
    } else {
        app.run_with_args::<&str>(&[]);
    }
}

fn start_branches_ipc_listener() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            loop {
                if let Ok(stream) = malus_de_common::ipc::connect_ipc_socket() {
                    let reader = std::io::BufReader::new(stream);
                    for line in std::io::BufRead::lines(reader) {
                        let Ok(line) = line else {
                            break;
                        };
                        if let Ok(malus_de_common::ipc::IpcMessage::BranchesMenuAction {
                            action,
                            arg,
                        }) = serde_json::from_str::<malus_de_common::ipc::IpcMessage>(&line)
                        {
                            glib::idle_add_once(move || {
                                if let Some(win) = app_window::active_open_window() {
                                    win.execute_menu_action(&action, arg.as_deref());
                                }
                            });
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
        });
    });
}

thread_local! {
    static BRANCHES_ACCENT_PROVIDER: std::cell::RefCell<Option<CssProvider>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_FOLDER_PROVIDER: std::cell::RefCell<Option<CssProvider>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_GLASS_PROVIDER: std::cell::RefCell<Option<CssProvider>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_GLASS_MONITOR: std::cell::RefCell<Option<gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_FOLDER_STYLES_MONITOR: std::cell::RefCell<Option<gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_CONFIG_MONITOR: std::cell::RefCell<Option<gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_TAGS_SYNC_MONITOR: std::cell::RefCell<Option<gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static BRANCHES_DISPLAYS_MONITOR: std::cell::RefCell<Option<gio::FileMonitor>> =
        const { std::cell::RefCell::new(None) };
    static LAST_FOLDER_TINT_HEX: std::cell::RefCell<String> =
        const { std::cell::RefCell::new(String::new()) };
}

fn apply_branches_accent_color(index: usize) {
    let css = malus_de_common::config::accent_color_css(index);
    BRANCHES_ACCENT_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn apply_branches_folder_color(index: usize) {
    let css = malus_de_common::config::folder_color_css(index);
    BRANCHES_FOLDER_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

pub(crate) static BRANCHES_REDUCE_TRANSPARENCY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn apply_branches_liquid_glass_opacity(opacity: f64) {
    BRANCHES_REDUCE_TRANSPARENCY.store(
        malus_de_common::config::load_reduce_transparency(),
        std::sync::atomic::Ordering::Relaxed,
    );
    let scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    let side_a = malus_de_common::config::sidebar_glass_alpha(scale);
    let pop_dark_a = malus_de_common::config::scaled_liquid_glass_alpha(0.78, scale, 0.14, 0.96);
    let pop_light_a = malus_de_common::config::scaled_liquid_glass_alpha(0.76, scale, 0.14, 0.96);
    let pop_a = if malus_de_common::config::is_dark_mode_active() {
        pop_dark_a
    } else {
        pop_light_a
    };
    let side_tint = malus_de_common::config::sidebar_tint_background_image_css(
        malus_de_common::config::load_tint_windows_with_wallpaper(),
    );
    let content_tinted = malus_de_common::config::load_tint_content_pane();
    let content_split_bg =
        malus_de_common::config::content_pane_split_background_image_css(
            malus_de_common::config::GLASS_SIDEBAR_WIDTH as u32,
            content_tinted,
        );
    let content_flat_tint =
        malus_de_common::config::content_pane_tint_background_image_css(content_tinted);
    let subsec_tint =
        malus_de_common::config::content_subsection_tint_background_image_css(content_tinted);
    let css = format!(
        ".branches-sidebar-pane {{ \
             background-color: alpha(@window_bg_color, {side_a:.3}); \
             background-image: {side_tint}; \
         }} \
         .branches-content-pane.sidebar-visible {{ \
             background-color: transparent; \
             background-image: {content_split_bg}; \
         }} \
         .branches-content-pane:not(.sidebar-visible) {{ \
             background-color: @view_bg_color; \
             background-image: {content_flat_tint}; \
         }} \
         .branches-folder-pane.branches-split-mode .branches-folder-pane-inner {{ \
             background-color: @view_bg_color; \
             background-image: {content_flat_tint}; \
         }} \
         .branches-gallery-inspector, \
         .branches-pane-header, \
         .branches-settings-fav-card, \
         .branches-settings-tint-card, \
         .branches-link-peer-card {{ \
             background-image: {subsec_tint}; \
         }} \
         window.branches-quicklook-window .branches-quicklook-container {{ \
             background-color: alpha(@window_bg_color, {side_a:.3}); \
         }} \
         window.branches-window popover > contents, \
         window.branches-window popover.menu > contents, \
         window.branches-window popover.background > contents, \
         popover > contents, \
         popover.menu > contents, \
         popover.background > contents {{ \
             background-color: alpha(@window_bg_color, {pop_a:.3}); \
         }} \
         window.branches-window popover.branches-finder-popover > contents, \
         popover.branches-finder-popover > contents {{ \
             background-color: transparent; \
         }} \
         window.branches-window popover.branches-finder-popover .branches-finder-popover-body {{ \
             background-color: transparent; \
         }} \
         .branches-terminal-drawer {{ \
             background-color: {terminal_bg}; \
         }}",
        // Terminal esmerilada: los archivos se ven desenfocados por detrás (velo + blur del pie
        // flotante). Con «Reducir transparencia» vuelve a ser opaca.
        terminal_bg = if malus_de_common::config::load_reduce_transparency() {
            "@view_bg_color"
        } else {
            "transparent"
        },
    );
    BRANCHES_GLASS_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn load_custom_css() {
    let provider = CssProvider::new();
    let css = include_str!("styles/branches.css");
    provider.load_from_string(css);
    let glass_provider = CssProvider::new();
    let accent_provider = CssProvider::new();
    let folder_provider = CssProvider::new();

    if let Some(display) = Display::default() {
        let icon_theme = gtk4::IconTheme::for_display(&display);
        for icon_dir in malus_de_common::apps::extra_icon_search_paths() {
            if icon_dir.is_dir() {
                icon_theme.add_search_path(&icon_dir);
            }
        }
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &glass_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &accent_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 3,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &folder_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
        malus_de_common::sidebar_style::install_sidebar_size_sync(&display);
    }

    BRANCHES_ACCENT_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(accent_provider);
    });
    BRANCHES_FOLDER_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(folder_provider);
    });
    BRANCHES_GLASS_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(glass_provider);
    });
    apply_branches_accent_color(malus_de_common::config::load_accent_color_index());
    apply_branches_folder_color(malus_de_common::config::load_folder_color_index());
    apply_branches_liquid_glass_opacity(malus_de_common::config::load_liquid_glass_opacity());
    LAST_FOLDER_TINT_HEX.with(|cell| {
        *cell.borrow_mut() = malus_de_common::config::load_folder_tint_hex();
    });

    let app_cfg_file = gio::File::for_path(malus_de_common::config::appearance_settings_path());
    if let Ok(monitor) =
        app_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        monitor.connect_changed(|_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_branches_accent_color(malus_de_common::config::load_accent_color_index());
            apply_branches_folder_color(malus_de_common::config::load_folder_color_index());
            apply_branches_liquid_glass_opacity(
                malus_de_common::config::load_liquid_glass_opacity(),
            );
            let next_hex = malus_de_common::config::load_folder_tint_hex();
            let changed = LAST_FOLDER_TINT_HEX.with(|cell| {
                let mut cur = cell.borrow_mut();
                if *cur != next_hex {
                    *cur = next_hex;
                    true
                } else {
                    false
                }
            });
            if changed {
                app_window::reload_all_open_windows();
            } else {
                app_window::redraw_all_open_windows();
            }
        });
        BRANCHES_GLASS_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(monitor);
        });
    }

    if let Some(cfg_dir) = malus_de_common::config::appearance_settings_path().parent() {
        let monitors_file = gio::File::for_path(cfg_dir.join("monitors.toml"));
        if let Ok(mon) =
            monitors_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
        {
            mon.connect_changed(|_, _, _, _| {
                let radius = malus_de_common::config::DisplaysConfig::load().window_corner_radius;
                malus_de_common::config::DisplaysConfig::cache_window_corner_radius(radius);
                app_window::redraw_all_open_windows();
            });
            BRANCHES_DISPLAYS_MONITOR.with(|cell| {
                *cell.borrow_mut() = Some(mon);
            });
        }
    }

    let styles_file = gio::File::for_path(malus_de_common::folder_icon::folder_custom_styles_path());
    if let Ok(styles_monitor) =
        styles_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        styles_monitor.connect_changed(|_, _, _, _| {
            malus_de_common::folder_icon::invalidate_folder_custom_styles_cache();
            app_window::reload_all_open_windows();
        });
        BRANCHES_FOLDER_STYLES_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(styles_monitor);
        });
    }

    // Sincronizar cambios hechos desde Configuración de Branches (`branches.toml` y sello de etiquetas)
    let branches_cfg_file =
        gio::File::for_path(malus_de_common::config::BranchesConfig::config_path());
    if let Ok(cfg_monitor) =
        branches_cfg_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        let last_tint = std::rc::Rc::new(std::cell::Cell::new(
            views::refresh_cached_tint_folders_by_tags(),
        ));
        cfg_monitor.connect_changed(move |_, _, _, _| {
            let next_tint = views::refresh_cached_tint_folders_by_tags();
            if last_tint.replace(next_tint) != next_tint {
                app_window::reload_all_open_windows();
            }
        });
        BRANCHES_CONFIG_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(cfg_monitor);
        });
    }

    let tags_stamp_file = gio::File::for_path(settings_window::tags_sync_stamp_path());
    if let Ok(stamp_monitor) =
        tags_stamp_file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
    {
        let pending_sync = std::rc::Rc::new(std::cell::Cell::new(false));
        stamp_monitor.connect_changed(move |_, _, _, _| {
            if !pending_sync.replace(true) {
                let pending_cb = pending_sync.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                    pending_cb.set(false);
                    sidebar::refresh_all_sidebars();
                    app_window::reload_all_open_windows();
                });
            }
        });
        BRANCHES_TAGS_SYNC_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(stamp_monitor);
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_branches_macos_drag_and_drop_styles() {
        let css = include_str!("styles/branches.css");
        assert!(css.contains(".branches-icon-dragging"));
        assert!(css.contains("opacity: 0.0;"));
        assert!(css.contains("transition: none;"));
        assert!(!css.contains("!important"));
        assert!(css.contains(".folder-drop-hover"));
        assert!(css.contains(".branches-icon-item.landing"));
        assert!(css.contains("@keyframes macos-drop-landing"));
        assert!(css.contains("cubic-bezier(0.16, 1, 0.3, 1)"));
        assert!(css.contains(".branches-icon-canvas:drop(active)"));
        assert!(css.contains(".branches-sidebar-scroll:drop(active)"));
        let sidebar_hover_block = css
            .split(".branches-sidebar-row.folder-drop-hover {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir .branches-sidebar-row.folder-drop-hover");
        assert!(sidebar_hover_block.contains("transform: none;"));
        assert!(sidebar_hover_block.contains("border: none;"));
        assert!(css.contains(".branches-folder-pane.branches-split-mode.branches-pane-active"));
        // La selección de iconos usa squircle Cairo sobre icono + píldora por línea en la etiqueta (sin marco exterior azul)
        assert!(css.contains(".branches-icon-item.selected .branches-icon-label"));
        assert!(!css.contains("outline: 2px solid alpha(@accent_bg_color, 0.55);"));
    }

    #[test]
    fn test_branches_finder_sidebar_and_toolbar_pills() {
        let css = include_str!("styles/branches.css");
        // Secciones de barra lateral en Title Case (sin text-transform: uppercase)
        let title_block = css
            .split(".branches-sidebar-section-title")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir .branches-sidebar-section-title");
        assert!(!title_block.contains("text-transform: uppercase"));

        // Los Favoritos usan el color de énfasis configurable y las Ubicaciones un gris neutro.
        assert!(css.contains(".branches-sidebar-row-favorite .branches-sidebar-icon"));
        assert!(css.contains(
            ".branches-sidebar-row-favorite .branches-sidebar-icon {\n    color: @accent_bg_color;"
        ));
        assert!(css.contains(".branches-sidebar-row-location .branches-sidebar-icon"));
        let selected_row_block = css
            .split(".branches-sidebar-row:selected,")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir .branches-sidebar-row:selected");
        assert!(selected_row_block.contains("alpha(@accent_bg_color, 0.16)"));
        assert!(selected_row_block.contains("color: @accent_bg_color;"));
        assert!(selected_row_block.contains("alpha(@accent_bg_color, 0.28)"));

        // Cápsulas de cristal: el fondo squircle concéntrico lo dibuja `GlassPill` en Cairo,
        // el CSS sólo fija el margen interior (4 px) que define el radio del resaltado.
        let pill_block = css
            .split(".branches-toolbar-pill {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir .branches-toolbar-pill");
        assert!(pill_block.contains("background: none;"));
        assert!(pill_block.contains("padding: 4px;"));

        let search_btn_block = css
            .split("button.branches-search-btn {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir button.branches-search-btn");
        assert!(search_btn_block.contains("background: transparent;"));
        assert!(search_btn_block.contains("border: none;"));

        // El fondo del buscador lo quita malus-de-ui (`mui-glass-input`); aquí solo su tamaño.
        let search_entry_block = css
            .split(".branches-search-entry {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir .branches-search-entry");
        assert!(search_entry_block.contains("padding: 0 10px;"));

        assert!(css.contains("border-radius: 5px;"));
        assert!(css.contains("menubutton.branches-tool-btn"));
        assert!(!css.contains("\nbutton.branches-tool-btn"));

        let nav_btn_block = css
            .split("button.branches-nav-btn {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir button.branches-nav-btn");
        assert!(nav_btn_block.contains("min-height: 29px;"));
        assert!(nav_btn_block.contains("min-width: 32px;"));
        assert_eq!(nav_btn_block.contains("padding: 0;"), true);

        assert!(css.contains(".branches-quicklook-backdrop"));
        assert!(css.contains(".branches-quicklook-container.ql-open"));
        assert!(css.contains(".branches-quicklook-container.ql-closing"));
        assert!(css.contains("transform: scale(0.90);"));
        assert!(css.contains("transform: scale(1.0);"));
        assert!(css.contains("window.branches-quicklook-window .branches-quicklook-container"));
        assert!(css.contains(".branches-quicklook-text text"));
    }

    #[test]
    fn test_resolve_cli_target_path_handles_trash_file_uri_and_tilde() {
        use super::resolve_cli_target_path;
        use clap::Parser;
        use std::path::{Path, PathBuf};

        let home = Path::new("/home/cristian");
        let custom_data = Path::new("/tmp/xdg-data");

        assert_eq!(
            resolve_cli_target_path("trash://", home, None),
            PathBuf::from("/home/cristian/.local/share/Trash/files")
        );
        assert_eq!(
            resolve_cli_target_path("trash:///", home, Some(custom_data)),
            PathBuf::from("/tmp/xdg-data/Trash/files")
        );
        assert_eq!(
            resolve_cli_target_path("file:///home/cristian/Mi%20Carpeta", home, None),
            PathBuf::from("/home/cristian/Mi Carpeta")
        );
        assert_eq!(
            resolve_cli_target_path("~/Descargas", home, None),
            PathBuf::from("/home/cristian/Descargas")
        );

        let parsed = super::Args::try_parse_from(["malus-de-branches", "--new-window"])
            .expect("--new-window debe ser aceptado por clap");
        assert!(parsed.new_window);
        assert!(parsed.path.is_none());

        assert!(super::is_applications_uri("applications://"));
        assert!(super::is_applications_uri("applications:///"));
        assert!(super::is_applications_uri("@applications"));
        assert!(!super::is_applications_uri("file:///usr/share/applications"));
    }

    #[test]
    fn test_branches_tab_bar_styles_and_context_menu_wiring() {
        let css = include_str!("styles/branches.css");
        assert!(css.contains(".branches-hidden-item"));
        assert!(css.contains(".branches-cut-item"));
        assert!(css.contains(".branches-tab-bar"));
        assert!(css.contains(".branches-tabs-strip"));
        assert!(css.contains(".branches-tab.branches-tab-active"));
        assert!(css.contains("button.branches-tab-close-btn"));
        assert!(css.contains("button.branches-tab-add-btn"));
        // El botón de nueva pestaña debe tener las mismas dimensiones que el botón de búsqueda (30x30px)
        assert!(css.contains(
            "button.branches-tab-add-btn {\n    min-width: 30px;\n    min-height: 30px;"
        ));
        // Las pestañas deben tener la misma altura que los botones internos de vista (26px)
        assert!(css.contains(".branches-tab {\n    min-height: 26px;"));
        // El botón de cerrar pestaña debe ser compacto (14x14px), oculto por defecto y visible en hover
        assert!(css.contains(
            "button.branches-tab-close-btn {\n    min-width: 14px;\n    min-height: 14px;"
        ));
        assert!(css.contains(".branches-tab:hover button.branches-tab-close-btn"));
        assert!(css.contains(".branches-tab-spacer"));

        let app_window_src = include_str!("app_window.rs");
        assert!(app_window_src.contains("\"open_in_new_tab\""));
        assert!(app_window_src.contains("\"new_tab\""));
        assert!(app_window_src.contains("open_target_in_new_tab"));
        assert!(app_window_src.contains("\"copy_item\""));
        assert!(app_window_src.contains("\"cut_item\""));
        assert!(app_window_src.contains("\"paste_into\""));
        assert!(app_window_src.contains("refresh_all_cut_states"));
        assert!(app_window_src.contains("SUPER_MASK"));
        assert!(app_window_src.contains("META_MASK"));

        let views_src = include_str!("views/mod.rs");
        assert!(views_src.contains("branches.menu.open_in_new_tab"));
        assert!(views_src.contains("win.open_in_new_tab"));
        assert!(views_src.contains("win.copy_item"));
        assert!(views_src.contains("win.cut_item"));
        assert!(views_src.contains("win.paste_into"));
        assert!(views_src.contains("for sub_w in subs.borrow().iter().rev()"));
        assert!(views_src.contains("sub_pop.set_parent(trigger_btn)"));
        assert!(views_src.contains("btn.width().max(1)"));
        assert!(views_src.contains("btn.height().max(1)"));

        let sidebar_src = include_str!("sidebar.rs");
        assert!(sidebar_src.contains("branches.menu.open_in_new_tab"));
        assert!(sidebar_src.contains("win.open_in_new_tab"));
        assert!(sidebar_src.contains("@recents"));
        assert!(sidebar_src.contains("@applications"));
        assert_eq!(
            malus_de_common::i18n::t_for(
                malus_de_common::i18n::Language::Es,
                "branches.menu.open_in_new_tab"
            ),
            "Abrir en una pestaña nueva"
        );
        assert_eq!(
            malus_de_common::i18n::t_for(
                malus_de_common::i18n::Language::En,
                "branches.menu.open_in_new_tab"
            ),
            "Open in New Tab"
        );
    }

    #[test]
    fn test_branches_split_pane_squircle_border_and_left_close_button() {
        let css = include_str!("styles/branches.css");
        let pane_close_block = css
            .split("button.branches-pane-close-btn {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir button.branches-pane-close-btn");
        assert!(pane_close_block.contains("min-width: 14px;"));
        assert!(pane_close_block.contains("min-height: 14px;"));
        assert!(pane_close_block.contains("padding: 0;"));
        assert!(pane_close_block.contains("margin: 0;"));
        assert!(pane_close_block.contains("border-radius: 50%;"));
        assert!(pane_close_block.contains("background: transparent;"));
        assert!(css.contains("button.branches-pane-close-btn image {\n    -gtk-icon-size: 10px;"));
        assert!(css.contains("button.branches-pane-close-btn:hover"));
        assert!(css.contains(".branches-folder-pane.branches-split-mode"));

        let folder_pane_src = include_str!("folder_pane.rs");
        assert!(folder_pane_src.contains("struct SplitPaneFrame"));
        assert!(folder_pane_src.contains("crate::app_window::squircle_path"));
        assert!(folder_pane_src.contains("gtk4::gsk::MaskNode::new"));
        assert!(folder_pane_src.contains("malus_de_common::config::load_accent_color()"));
        assert!(folder_pane_src.contains(".has_frame(false)"));
        assert!(folder_pane_src.contains(".css_classes([\"branches-pane-close-btn\"])"));
        assert!(!folder_pane_src.contains("\"flat\", \"circular\", \"branches-pane-close-btn\""));

        let close_append_pos = folder_pane_src
            .find("pane_header.append(&close_btn);")
            .expect("Debe añadir close_btn a pane_header");
        let icon_append_pos = folder_pane_src
            .find("pane_header.append(&pane_icon);")
            .expect("Debe añadir pane_icon a pane_header");
        let title_append_pos = folder_pane_src
            .find("pane_header.append(&pane_title);")
            .expect("Debe añadir pane_title a pane_header");
        assert!(
            close_append_pos < icon_append_pos && icon_append_pos < title_append_pos,
            "El botón de cerrar panel dividido debe ubicarse a la izquierda antes del ícono y el título"
        );

        // Radio squircle concéntrico: radio de ventana menos margen exterior (6 px)
        assert_eq!(crate::folder_pane::split_pane_squircle_radius_for(32.0), 26.0);
        assert_eq!(crate::folder_pane::split_pane_squircle_radius_for(18.0), 12.0);
        assert_eq!(crate::folder_pane::split_pane_squircle_radius_for(4.0), 0.0);
        assert!(folder_pane_src.contains("current_split_pane_squircle_radius()"));

        // En modo Split View (F3), los paneles quedan debajo de la barra superior y no bajo el overlay
        let app_window_src = include_str!("app_window.rs");
        assert!(app_window_src.contains("tab.split_paned.set_margin_top(top_inset);"));
        assert!(app_window_src.contains("tab.split_paned.set_margin_top(next);"));
        assert!(css.contains(
            ".branches-content-pane .branches-folder-pane:not(.branches-split-mode) .branches-icon-view scrollbar.vertical"
        ));
    }

    #[test]
    fn test_branches_get_info_macos_design_and_folder_customization() {
        let css = include_str!("styles/branches.css");
        assert!(css.contains(".branches-info-titlebar"));
        assert!(css.contains(".branches-info-titlebar windowcontrols.start"));
        assert!(css.contains(".branches-info-tags-box"));
        assert!(css.contains("button.branches-info-section-btn"));
        assert!(css.contains(".branches-info-preview-image"));
        assert!(css.contains("button.branches-info-color-swatch"));
        assert!(css.contains("button.branches-info-glyph-btn.active"));

        let info_src = include_str!("info_window.rs");
        assert!(!info_src.contains(".transient_for("));
        assert!(info_src.contains(".resizable(true)"));
        assert!(info_src.contains("let app = parent.application();"));
        assert_eq!(info_src.matches(".max_content_width(INFO_WINDOW_WIDTH)").count(), 2);
        assert_eq!(info_src.matches(".min_content_width(INFO_WINDOW_WIDTH)").count(), 2);
        assert!(info_src.contains("branches.info.section_general"));
        assert!(info_src.contains("branches.info.section_more_info"));
        assert!(info_src.contains("branches.info.section_name_extension"));
        assert!(info_src.contains("branches.info.section_comments"));
        assert!(info_src.contains("branches.info.section_open_with"));
        assert!(info_src.contains("branches.info.section_preview"));
        assert!(info_src.contains("branches.info.section_customize_folder"));
        assert!(info_src.contains("branches.info.section_permissions"));
        assert!(info_src.contains("FOLDER_COLOR_PRESETS"));
        assert!(info_src.contains("FOLDER_GLYPH_CATALOG"));
        assert!(info_src.contains("set_folder_custom_style"));
    }
}

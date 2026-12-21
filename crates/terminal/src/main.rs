//! `malus-de-terminal` — Terminal nativa de Malus DE (ADR 0023).

mod app;

use clap::Parser;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::Application;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use terminal_core::history::HistoryStore;
use terminal_core::syntax::SystemCommandResolver;

#[derive(Parser, Debug)]
#[command(name = "malus-de-terminal", about = "Terminal nativa de Malus DE")]
struct Args {
    /// Directorio inicial al abrir la terminal
    #[arg(long = "dir", value_name = "RUTA")]
    dir: Option<PathBuf>,

    /// Perfil de color inicial (ej: auto, obsidian, tokyo_night, catppuccin_mocha)
    #[arg(long = "profile", value_name = "PERFIL")]
    profile: Option<String>,

    /// Forzar nueva instancia independiente
    #[arg(long = "new-window")]
    new_window: bool,
}

fn main() {
    let _ = malus_de_common::i18n::init();
    malus_de_common::logging::init_logging("malus_de_terminal");
    let _ = malus_de_common::config::setup_isolated_session_environment();

    let args = Args::parse();
    let initial_dir = args
        .dir
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
    let profile_override = args.profile;

    let flags = if args.new_window {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::FLAGS_NONE
    };

    let gtk_app = Application::builder()
        .application_id("dev.malus.Terminal")
        .flags(flags)
        .build();

    let history = Rc::new(RefCell::new(HistoryStore::load_default()));
    let resolver = Rc::new(SystemCommandResolver::new());
    let windows: Rc<RefCell<Vec<Rc<app::window::TerminalWindow>>>> =
        Rc::new(RefCell::new(Vec::new()));

    gtk_app.connect_startup(|_| {
        app::install_app_css();
        gtk4::Window::set_default_icon_name("dev.malus.Terminal");
    });

    gtk_app.connect_activate(move |application| {
        let win = app::window::TerminalWindow::new(
            application,
            initial_dir.clone(),
            profile_override.clone(),
            history.clone(),
            resolver.clone(),
        );
        windows.borrow_mut().push(win);
    });

    gtk_app.run_with_args::<&str>(&[]);
}

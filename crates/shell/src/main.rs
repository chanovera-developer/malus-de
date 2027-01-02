//! Shell unificado de Malus DE (`malus-de-shell`, ADR 0026).
//!
//! Consolida en un único proceso GTK4/Libadwaita y un único contexto GPU/GSK:
//! - Iconos, pilas y menús del escritorio (`malus-de-wallpaper`, capa `Layer::Bottom`)
//! - Barra superior y Centro de Control (`malus-de-top-bar`)
//! - Dock flotante y conmutador de apps (`malus-de-dock`)
//! - Demonio `org.freedesktop.Notifications` y Centro de Notificaciones (`malus-de-notifications`)
//! - Estante flotante de la bandeja de paso (`malus-de-shelf`)
//! - Tiempo en pantalla (`malus-de-screen-time`)
//!
//! Con `--secondary-output <connector>` arranca exclusivamente el Dock secundario de ese monitor.

use gtk4::prelude::*;
use gtk4::{gio, glib, Application};
use libadwaita as adw;
use malus_de_common::ipc::{connect_ipc_socket, IpcMessage};
use malus_de_common::logging::init_logging;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tracing::info;

mod onscreen_keyboard;

static SHELL_ATTACHED: AtomicBool = AtomicBool::new(false);
static LANG_RESTARTING: AtomicBool = AtomicBool::new(false);

fn parse_secondary_output_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--secondary-output" {
            return args.next().filter(|s| !s.is_empty());
        }
        if let Some(val) = arg.strip_prefix("--secondary-output=") {
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn setup_reduce_motion_sync() {
    let reduced = malus_de_common::accessibility::AccessibilityConfig::load().reduce_motion;
    malus_de_common::config::sync_reduce_motion(reduced);
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(!reduced);
    }
    if let Some(source) = gio::SettingsSchemaSource::default() {
        if source.lookup("org.gnome.desktop.interface", true).is_some() {
            let gs = gio::Settings::new("org.gnome.desktop.interface");
            gs.connect_changed(Some("enable-animations"), |s, _| {
                let enabled = s.boolean("enable-animations");
                if let Some(settings) = gtk4::Settings::default() {
                    settings.set_gtk_enable_animations(enabled);
                }
            });
            // Mantener vivo el objeto GSettings mientras viva el shell para recibir notificaciones.
            std::mem::forget(gs);
        }
    }
}

enum ShellIpcEvent {
    LanguageChanged(String),
    OnScreenKeyboard(bool),
    KeyboardLayoutChanged,
    Pointer { output: String, x: f64, y: f64 },
    BackdropGlass(bool),
    ThemeChanged,
}

fn spawn_language_restart_watcher() {
    let (tx, rx) = async_channel::bounded::<ShellIpcEvent>(64);
    std::thread::Builder::new()
        .name("malus-shell-lang-ipc".to_string())
        .spawn(move || loop {
            if let Ok(stream) = connect_ipc_socket() {
                let reader = BufReader::new(stream);
                for line in reader.lines().map_while(Result::ok) {
                    match serde_json::from_str::<IpcMessage>(&line) {
                        Ok(IpcMessage::LanguageChanged { language }) => {
                            let _ = tx.send_blocking(ShellIpcEvent::LanguageChanged(language));
                            return;
                        }
                        Ok(IpcMessage::SetOnScreenKeyboard { visible }) => {
                            let _ = tx.send_blocking(ShellIpcEvent::OnScreenKeyboard(visible));
                        }
                        Ok(IpcMessage::KeyboardLayoutChanged { .. }) => {
                            let _ = tx.send_blocking(ShellIpcEvent::KeyboardLayoutChanged);
                        }
                        Ok(IpcMessage::ShelfPointer { output, x, y }) => {
                            let _ = tx.try_send(ShellIpcEvent::Pointer { output, x, y });
                        }
                        Ok(IpcMessage::BackdropLuminance { vibrant_text, .. }) => {
                            let _ = tx.try_send(ShellIpcEvent::BackdropGlass(vibrant_text));
                        }
                        Ok(IpcMessage::ThemeChanged { .. }) => {
                            let _ = tx.try_send(ShellIpcEvent::ThemeChanged);
                        }
                        _ => {}
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        })
        .ok();

    glib::MainContext::default().spawn_local(async move {
        while let Ok(event) = rx.recv().await {
            match event {
                ShellIpcEvent::LanguageChanged(language) => {
                    if LANG_RESTARTING.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    info!(
                        "🌐 [Shell] IPC LanguageChanged recibido ({language}) — coordinando reinicio unificado"
                    );
                    malus_de_common::i18n::reload_from_disk();
                    // Esperar a que Top Bar, Dock y Notificaciones completen sus fundidos (165–180 ms).
                    glib::timeout_add_local_once(Duration::from_millis(210), || {
                        malus_de_common::i18n::exec_restart_self();
                    });
                    return;
                }
                ShellIpcEvent::OnScreenKeyboard(visible) => {
                    onscreen_keyboard::set_visible(visible);
                }
                ShellIpcEvent::KeyboardLayoutChanged => {
                    onscreen_keyboard::notify_layout_changed();
                }
                ShellIpcEvent::Pointer { output, x, y } => {
                    onscreen_keyboard::follow_pointer(output, x, y);
                }
                ShellIpcEvent::BackdropGlass(ready) => {
                    onscreen_keyboard::set_glass_ready(ready);
                }
                ShellIpcEvent::ThemeChanged => {
                    onscreen_keyboard::notify_theme_changed();
                }
            }
        }
    });
}

fn main() {
    let mem_profile = malus_de_common::memory::configure_allocator();
    if let Some(connector) = parse_secondary_output_arg() {
        malus_de_dock::run_secondary(&connector);
        return;
    }

    init_logging("malus_de_shell");
    let _ = malus_de_common::i18n::init();
    info!(
        "Iniciando Malus DE Shell unificado (GTK4 / Layer Shell, RAM {} MiB, página {} KiB, perfil {:?})...",
        mem_profile.total_ram_mib,
        mem_profile.page_size_bytes / 1024,
        mem_profile.tier
    );

    let _ = malus_de_common::config::setup_isolated_session_environment();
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
        .application_id("org.malus_de.Shell")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(|app| {
        if SHELL_ATTACHED.swap(true, Ordering::SeqCst) {
            return;
        }
        // Mantener vivo el shell aunque no haya ventanas emergentes o banners visibles.
        std::mem::forget(app.hold());

        setup_reduce_motion_sync();

        // 1. Capa inferior transparente del escritorio (iconos, pilas, menús)
        malus_de_wallpaper::attach(app);
        // 2. Barra superior y Centro de Control
        malus_de_top_bar::attach(app);
        // 3. Dock flotante y Conmutador de aplicaciones
        malus_de_dock::attach(app);
        // 4. Demonio org.freedesktop.Notifications y Centro de Notificaciones
        malus_de_notifications::attach(app);
        malus_de_top_bar::services::focus::on_change(malus_de_notifications::focus_changed);
        // 5. Estante flotante de la bandeja de paso
        malus_de_shelf::attach(app);
        // 6. Tiempo en pantalla: apunta el uso y tapa lo que no toca usar
        malus_de_screen_time::attach(app);
        // 7. Teclado de accesibilidad en pantalla (construcción bajo demanda)
        onscreen_keyboard::attach(app);

        spawn_language_restart_watcher();

        // Construir los paneles deja varios MB libres en el montón: devolverlos al sistema.
        glib::timeout_add_local_once(Duration::from_secs(10), || {
            malus_de_common::memory::release_free_heap();
        });

        // Recorte periódico en baja prioridad para no retener memoria tras picos (ADR 0030).
        let trim_interval = malus_de_common::memory::MemoryProfile::current().idle_trim_interval();
        glib::timeout_add_local(trim_interval, || {
            glib::idle_add_local_once(|| {
                malus_de_common::memory::release_free_heap();
            });
            glib::ControlFlow::Continue
        });
    });

    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| "malus-de-shell".to_string());
    app.run_with_args(&[argv0]);
}

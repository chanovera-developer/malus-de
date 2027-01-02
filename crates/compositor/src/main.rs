mod access_keys;
pub mod sticky_keys_hud;
pub mod app_switcher;
pub mod app_switcher_bar;
mod app_switcher_row;
mod show_desktop;
mod jelly;
mod stage_draw;
mod stage_manager;
mod stage_pose;
pub mod backdrop_luma;
pub mod backend;
pub mod black_hole;
pub mod blur;
pub mod capture;
mod screencast;
pub mod cc_glass;
mod cpu_priority;
pub mod desktop_on_demand;
mod desktop_widgets;
pub mod expose;
pub mod frame_stats;
pub mod gallery_windows;
pub mod genie;
pub mod glass_cache;
pub mod grabs;
pub mod hw_cursor;
mod color_management;
pub mod display_color;
pub mod idle;
pub mod key_remap;
mod keyboard_light;
pub mod magic_lamp;
pub mod media_keys;
mod mission_keys;
pub mod nv12;
pub mod output_view;
pub mod popup_motion;
pub mod quick_note_peek;
pub mod quicklook_zoom;
pub mod recording;
mod room_light;
pub mod screenshot_session;
pub mod screenshot_ui;
pub mod shadow;
mod shelf;
pub mod shield;
mod shortcut_actions;
mod shortcut_table;
pub mod shortcuts;
pub mod sleep;
pub mod snap_layouts;
pub mod snap_refit;
pub mod spatial;
mod canopy_assistant;
mod canopy_files;
mod canopy_loader;
pub mod canopy_motion;
mod canopy_notepad;
pub mod canopy_visual;
pub mod client_trust;
pub mod gtk_shell;
pub mod ssd;
pub mod state;
mod pointer_capture;
mod text_input;
pub mod theme_transition;
pub mod touch_mouse;
mod tv_notice;
pub mod trackpad;
mod typing_aids;
pub mod wallpaper;
pub mod widget_sheet;
pub mod window_corners;
pub mod workspace_transition;
pub mod workspaces;
mod zoom;

use malus_de_common::logging::init_logging;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tracing::{info, warn};

/// Configuración del modo greeter (`--greeter` / `--greeter-cmd <cmd>`) cuando
/// `malus-de-compositor` se ejecuta bajo `greetd` como pantalla de inicio de sesión.
#[derive(Debug, Clone)]
pub struct GreeterConfig {
    pub enabled: bool,
    pub command: String,
}

static GREETER_CONFIG: OnceLock<GreeterConfig> = OnceLock::new();

pub fn is_greeter_mode() -> bool {
    GREETER_CONFIG.get().is_some_and(|c| c.enabled)
}

pub fn greeter_command() -> Option<String> {
    GREETER_CONFIG
        .get()
        .filter(|c| c.enabled)
        .map(|c| c.command.clone())
}

fn parse_greeter_command_tokens(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    for ch in raw.chars() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

/// Supervisa el proceso cliente del greeter (`malus-de-session-lock --greeter`):
/// - Si sale con código `0` (autenticación exitosa), marca `should_exit = true` para cerrar el compositor limpiamente.
/// - Si cae de forma inesperada, lo relanza automáticamente con backoff para no dejar la pantalla negra.
pub struct GreeterSupervisor {
    stop: Arc<AtomicBool>,
    pub should_exit: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
}

impl GreeterSupervisor {
    pub fn start(socket_name: &str, cmd_line: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let should_exit = Arc::new(AtomicBool::new(false));
        let child_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));

        let stop_bg = stop.clone();
        let exit_bg = should_exit.clone();
        let pid_bg = child_pid.clone();
        let sock = socket_name.to_string();

        std::thread::spawn(move || {
            let tokens = parse_greeter_command_tokens(&cmd_line);
            let default_bin = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("malus-de-session-lock")))
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "malus-de-session-lock".to_string());

            let (program, args): (String, Vec<String>) = if let Some((first, rest)) =
                tokens.split_first()
            {
                let resolved = if first == "malus-de-session-lock" {
                    default_bin.clone()
                } else {
                    first.clone()
                };
                (resolved, rest.to_vec())
            } else {
                (default_bin, vec!["--greeter".to_string()])
            };

            for attempt in 0..=5u32 {
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }
                if attempt > 0 {
                    warn!(
                        "🔄 [Greeter] Reintentando lanzar cliente greeter (intento {}/5)...",
                        attempt
                    );
                    std::thread::sleep(Duration::from_millis(500));
                }
                let mut cmd = Command::new(&program);
                cmd.args(&args)
                    .env("WAYLAND_DISPLAY", &sock)
                    .env("GDK_BACKEND", "wayland");
                malus_de_common::config::set_cursor_environment(&mut cmd);

                match cmd.spawn() {
                    Ok(mut child) => {
                        let pid = child.id();
                        info!("🔐 [Greeter] Cliente iniciado: {} {:?} (PID {})", program, args, pid);
                        if let Ok(mut g) = pid_bg.lock() {
                            *g = Some(pid);
                        }
                        let status = child.wait();
                        if let Ok(mut g) = pid_bg.lock() {
                            *g = None;
                        }
                        match status {
                            Ok(st) if st.success() => {
                                info!("✅ [Greeter] Cliente finalizó correctamente; cerrando compositor greeter.");
                                exit_bg.store(true, Ordering::SeqCst);
                                return;
                            }
                            Ok(st) => {
                                warn!("⚠️ [Greeter] Cliente terminó con estado {st}");
                            }
                            Err(err) => {
                                warn!("⚠️ [Greeter] Error esperando al cliente greeter: {err}");
                            }
                        }
                    }
                    Err(err) => {
                        warn!("⚠️ [Greeter] No se pudo lanzar '{}': {err}", program);
                    }
                }
            }
            // Si agotó reintentos, salir para que greetd/systemd pueda recuperar la sesión
            exit_bg.store(true, Ordering::SeqCst);
        });

        Self {
            stop,
            should_exit,
            child_pid,
        }
    }
}

impl Drop for GreeterSupervisor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.child_pid.lock() {
            if let Some(pid) = guard.take() {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .status();
            }
        }
    }
}

pub struct ClipboardManagerProcess(Child);

impl Drop for ClipboardManagerProcess {
    fn drop(&mut self) {
        if let Err(error) = self.0.kill() {
            tracing::debug!("No se pudo detener el gestor de portapapeles: {error}");
        }
        if let Err(error) = self.0.wait() {
            tracing::warn!("No se pudo esperar al gestor de portapapeles: {error}");
        }
    }
}

pub fn start_clipboard_manager(socket_name: &str) -> Option<ClipboardManagerProcess> {
    let local_binary = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.parent()
                .map(|parent| parent.join("malus-de-clipboard"))
        })
        .filter(|path| path.is_file());
    let mut command = local_binary
        .map(Command::new)
        .unwrap_or_else(|| Command::new("malus-de-clipboard"));
    command.env("WAYLAND_DISPLAY", socket_name);
    match command.spawn() {
        Ok(child) => {
            info!("Gestor de portapapeles iniciado (PID {})", child.id());
            Some(ClipboardManagerProcess(child))
        }
        Err(error) => {
            tracing::warn!("No se pudo iniciar malus-de-clipboard: {error}");
            None
        }
    }
}

fn main() -> anyhow::Result<()> {
    let mem_profile = malus_de_common::memory::configure_allocator();
    init_logging("malus_de_compositor");
    let _ = malus_de_common::i18n::init();
    info!(
        "Iniciando Malus DE Compositor (Smithay Wayland, RAM {} MiB, página {} KiB, perfil {:?})...",
        mem_profile.total_ram_mib,
        mem_profile.page_size_bytes / 1024,
        mem_profile.tier
    );

    // Limpiar sockets huérfanos de sesiones Wayland previas antes de inicializar backends
    malus_de_common::wayland::cleanup_stale_wayland_sockets();

    if let Err(e) = malus_de_common::config::setup_isolated_session_environment() {
        tracing::warn!(
            "Aviso al inicializar entorno aislado de configuración: {:?}",
            e
        );
    }

    let args: Vec<String> = std::env::args().collect();
    let greeter_enabled = args.iter().any(|a| a == "--greeter");
    let greeter_cmd = args
        .iter()
        .position(|r| r == "--greeter-cmd")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_else(|| "malus-de-session-lock --greeter".to_string());
    let _ = GREETER_CONFIG.set(GreeterConfig {
        enabled: greeter_enabled,
        command: greeter_cmd,
    });
    if greeter_enabled {
        info!("🔐 Modo greeter activado (sin portapapeles, sin XWayland ni atajos de escritorio).");
    }

    let default_backend =
        if std::env::var("WAYLAND_DISPLAY").is_ok() || std::env::var("DISPLAY").is_ok() {
            "winit"
        } else {
            "drm"
        };

    let backend = args
        .iter()
        .position(|r| r == "--backend")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
        .unwrap_or(default_backend);

    info!("Modo de backend seleccionado: {}", backend);

    match backend {
        "winit" => {
            info!("Iniciando backend Winit para pruebas en ventana anidada...");
            crate::backend::winit::run_winit()?;
        }
        "drm" => {
            info!("Iniciando backend DRM/KMS nativo con soporte libinput...");
            crate::backend::drm::run_drm()?;
        }
        other => {
            eprintln!("Backend no reconocido: {other}. Usa 'winit' o 'drm'.");
            std::process::exit(1);
        }
    }

    Ok(())
}

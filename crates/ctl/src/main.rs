use anyhow::Result;
use clap::{Parser, Subcommand};
use malus_de_common::i18n::{self, t, tf, LanguagePreference};
use malus_de_common::logging::init_logging;
use std::os::unix::process::CommandExt;
use std::process::Command;

#[derive(Parser, Debug)]
#[command(name = "malus-ctl")]
#[command(about = "CLI oficial de control y automatización de Malus DE", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Muestra el estado del entorno de escritorio Malus DE
    Status,

    /// Controla el modo de Auto-Tiling (ventanas en mosaico bspwm)
    Tiling {
        #[command(subcommand)]
        action: TilingAction,
    },

    /// Controla el perfil de rendimiento del procesador
    Power {
        #[command(subcommand)]
        action: PowerAction,
    },

    /// Controla los espacios de trabajo / escritorios virtuales
    Workspace {
        #[command(subcommand)]
        action: WorkspaceAction,
    },

    /// Abre o alterna la búsqueda universal Canopy
    Canopy {
        /// Directamente en la lista de aplicaciones
        #[arg(long)]
        apps: bool,
    },

    /// Activa o desactiva Picture-in-Picture en la ventana activa
    Pip,

    /// Extrae texto de la pantalla mediante OCR (Super + Shift + T)
    Ocr,

    /// Abre la barra interactiva de captura de pantalla (Super + Shift + 5)
    Screenshot,

    /// Controla la grabación de pantalla del escritorio (iniciar o detener)
    Recording {
        #[command(subcommand)]
        action: RecordingAction,
    },

    /// Controla la integración móvil con el teléfono (KDE Connect)
    Link {
        #[command(subcommand)]
        action: LinkAction,
    },

    /// Controla la compatibilidad de PollenDrop con AirDrop (AWDL/owly) para compartir con MacBook y iPhone
    #[command(name = "airdrop")]
    AirDrop {
        #[command(subcommand)]
        action: AirDropAction,
    },

    /// Recarga en caliente los componentes de la interfaz de usuario sin cerrar sesión ni ventanas
    Reload {
        /// Componente específico a reiniciar (ej: top-bar, dock, notifications, link, o 'all' por defecto)
        #[arg(short, long)]
        component: Option<String>,
    },

    /// Gestiona monitores, disposición, escalado fraccionario y enlace físico 1:1 (TrueSize Link)
    Displays {
        #[command(subcommand)]
        action: DisplaysAction,
    },

    /// Gestiona la distribución de teclado XKB en vivo (por defecto 'latam' Español Latinoamericano)
    Keyboard {
        #[command(subcommand)]
        action: KeyboardAction,
    },

    /// Muestra en JSON la fluidez del compositor desde la consulta anterior y la pone a cero
    FrameStats,

    /// Activa o desactiva el puntero por hardware, sin reiniciar la sesión
    HardwareCursor {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },

    /// Reutiliza o no el cristal ya dibujado de ventanas y Dock, hasta que se cierre la sesión
    GlassCache {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },

    /// Cierra y descarta el selector visual de aplicaciones (Alt-Tab / App Switcher)
    DismissAppSwitcher,

    /// Controla el modo de apariencia (claro, oscuro o alternar) con transición visual
    Theme {
        #[command(subcommand)]
        action: Option<ThemeAction>,
    },

    /// Consulta o cambia el idioma de la interfaz de Malus DE (`system`, `es`, `en`)
    Language {
        /// Idioma deseado: `system`, `es` o `en` (omitir para consultar el estado actual)
        value: Option<String>,
    },

    /// Cierra la sesión actual de Malus DE de forma limpia y vuelve al gestor de sesión (GDM)
    Logout,

    /// Restaura manualmente las ventanas guardadas de la sesión anterior (si existen)
    RestoreSession,

    /// Acciones sobre las VPN de NetworkManager configuradas en Ajustes
    Vpn {
        #[command(subcommand)]
        action: VpnAction,
    },

    /// Publica o limpia actividades de continuidad Graft (incluye puente Native Messaging para navegadores)
    Graft {
        #[command(subcommand)]
        action: GraftAction,
    },

    /// Controla Continuidad Espacial: Control Universal, Pantalla Externa Virtual y Ventana Remota Individual (ADR 0025)
    Spatial {
        #[command(subcommand)]
        action: SpatialAction,
    },
}

#[derive(Subcommand, Debug)]
enum SpatialAction {
    /// Muestra el estado actual de Control Universal, Pantalla Virtual y Ventana Remota
    Status,
    /// Configura Control Universal (bordes izquierdo/derecho enlazados a equipos de «Mis equipos»)
    Control {
        /// Activa o desactiva Control Universal
        #[arg(long, default_value_t = true)]
        enabled: bool,
        /// Exigir empuje en el borde antes de cruzar
        #[arg(long, default_value_t = true)]
        push_edge: bool,
        /// Huella del equipo en el borde izquierdo (o vacío/off para desactivar)
        #[arg(long, default_value = "")]
        left: String,
        /// Huella del equipo en el borde derecho (o vacío/off para desactivar)
        #[arg(long, default_value = "")]
        right: String,
    },
    /// Extiende el escritorio creando una Pantalla Externa Virtual hacia un equipo emparejado
    Extend {
        /// Alias, ID o huella del equipo en «Mis equipos»
        target: String,
        #[arg(long, default_value_t = 1920)]
        width: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Posición del monitor virtual (`left` o `right`)
        #[arg(long, default_value = "right")]
        side: String,
    },
    /// Desconecta la Pantalla Externa Virtual activa
    DisconnectDisplay,
    /// Envía la ventana activa (o `--window-id`) como Ventana Remota Individual hacia un equipo emparejado
    SendWindow {
        /// Alias, ID o huella del equipo en «Mis equipos»
        target: String,
        /// ID de ventana opcional (0 = ventana enfocada actual)
        #[arg(long, default_value_t = 0)]
        window_id: u64,
        #[arg(long, default_value_t = 30)]
        fps: u32,
    },
    /// Detiene la Ventana Remota Individual activa
    StopWindow,
}

#[derive(Subcommand, Debug)]
enum GraftAction {
    /// Publica la URL activa de un navegador (solo http/https) hacia malus-de-link
    PublishUrl {
        /// URL http:// o https:// de la pestaña activa
        url: String,
        /// Título opcional de la pestaña
        #[arg(short, long, default_value = "")]
        title: String,
        /// Identificador de la app del navegador (ej. firefox, chromium)
        #[arg(long, default_value = "web-browser")]
        app_id: String,
    },
    /// Limpia la actividad de Graft de una app
    Clear {
        /// Identificador de la app a limpiar
        #[arg(long, default_value = "web-browser")]
        app_id: String,
    },
    /// Host Native Messaging de Chrome/Firefox (lee mensajes JSON con prefijo de 4 bytes LE en stdin)
    NativeHost,
}

#[derive(Subcommand, Debug)]
enum VpnAction {
    /// Desconecta las VPN marcadas para desconectarse al cerrar la sesión o cambiar de cuenta
    /// (lo llama el script de sesión al terminar)
    SessionEnd,
}

#[derive(Subcommand, Debug)]
enum RecordingAction {
    /// Abre la barra de captura en modo grabación de pantalla
    Start,
    /// Detiene la grabación de pantalla activa inmediatamente (equivale a ⌃⌘⎋ / ⇧⌘R)
    Stop,
}

#[derive(Subcommand, Debug)]
enum ThemeAction {
    /// Activa el modo oscuro
    Dark,
    /// Activa el modo claro
    Light,
    /// Alterna entre modo oscuro y claro
    Toggle,
    /// Muestra el modo de apariencia actual
    Status,
}

#[derive(Subcommand, Debug)]
enum KeyboardAction {
    /// Muestra la distribución de teclado activa
    Status,
    /// Cambia la distribución de teclado en vivo (ej. 'latam', 'es', 'us')
    Set {
        /// Código XKB de distribución ('latam', 'es', 'us')
        layout: String,
        /// Variante opcional (ej. 'deadtilde')
        #[arg(short, long, default_value = "")]
        variant: String,
    },
}

#[derive(Subcommand, Debug)]
enum DisplaysAction {
    /// Muestra el estado físico y matemático de las pantallas conectadas (PPI, dimensiones mm, escala)
    Status,
    /// Activa o desactiva el Enlace Físico 1:1 (TrueSize Link)
    Link {
        /// 'enable' o 'disable'
        mode: String,
    },
    /// Aplica un ajuste predefinido de escala enlazada (1 = equilibrado, 2 = más espacio)
    LinkPreset {
        /// Número de ajuste (1 o 2)
        preset: u8,
    },
    /// Establece la escala maestra (ej. 1.5, 1.6667, 2.0) y recalcula todas las pantallas 1:1
    SetScale { scale: f64 },
    /// Establece la escala de un monitor específico por índice
    SetOutputScale {
        /// Índice del monitor según el orden de `malus-de-ctl displays status`
        index: usize,
        /// Factor de escala (ej. 1.25, 1.5, 1.6875, 2.0)
        scale: f64,
    },
    /// Intercambia el orden horizontal (Izquierda <-> Derecha) de las pantallas
    SwapOrder,
    /// Alinea verticalmente las pantallas ('top', 'center', 'bottom', 'desk')
    Align { mode: String },
    /// Define la diagonal real en pulgadas para una pantalla (ej. 'DP-1 27.0')
    SetDiagonal { connector: String, inches: f64 },
    /// Establece el radio de curvatura squircle de las esquinas del escritorio (border-radius en px)
    SetRadius {
        /// Radio en puntos lógicos (ej. 0.0 para recto, 32.0 por defecto)
        radius: f64,
    },
    /// Establece el radio de curvatura squircle de las ventanas (border-radius en px)
    SetWindowRadius {
        /// Radio en puntos lógicos (ej. 0.0 para recto, 32.0 por defecto)
        radius: f64,
    },
}

#[derive(Subcommand, Debug)]
enum TilingAction {
    /// Alterna entre modo flotante y mosaico (Super + Y)
    Toggle,
    /// Activa el modo mosaico binario
    Enable,
    /// Desactiva el modo mosaico (vuelve a flotante libre)
    Disable,
    /// Consulta el estado actual del auto-tiling
    Status,
}

#[derive(Subcommand, Debug)]
enum PowerAction {
    /// Consulta el perfil de rendimiento actual
    Get,
    /// Establece el modo: performance, balanced, power-saver
    Set { profile: String },
}

#[derive(Subcommand, Debug)]
enum WorkspaceAction {
    /// Cambia al siguiente espacio de trabajo
    Next,
    /// Cambia al espacio de trabajo anterior
    Prev,
    /// Salta directamente al espacio N (1..10)
    Goto { index: u32 },
}

#[derive(Subcommand, Debug)]
enum LinkAction {
    /// Muestra el estado de teléfonos Android (ADB, cámara virtual y KDE Connect)
    Status,
    /// Hace sonar el teléfono móvil emparejado (KDE Connect)
    Ring {
        /// ID del dispositivo opcional (vacío = primer teléfono emparejado conectado)
        #[arg(long, default_value = "")]
        device: String,
    },
    /// Comparte un archivo con el teléfono móvil vinculado
    Share {
        path: String,
        #[arg(long, default_value = "")]
        device: String,
    },
    /// Empareja un teléfono Android por código de 6 dígitos (Depuración inalámbrica)
    PairCode {
        /// Dirección IP:puerto mostrada por el teléfono
        host_port: String,
        /// Código de 6 dígitos
        code: String,
    },
    /// Abre la ventana de duplicación scrcpy del teléfono Android
    Mirror {
        #[arg(long, default_value = "")]
        serial: String,
        #[arg(long, default_value_t = false)]
        turn_off_screen: bool,
    },
    /// Activa o desactiva la cámara del teléfono como webcam (`on` o `off`)
    Camera {
        /// `on` o `off`
        mode: String,
        #[arg(long, default_value = "")]
        serial: String,
        #[arg(long, default_value = "back")]
        facing: String,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = false)]
        mic: bool,
    },
}

#[derive(Subcommand, Debug)]
enum AirDropAction {
    /// Muestra el estado del hardware AWDL, radio y dispositivos descubiertos
    Status,
    /// Activa AirDrop en modo "Todos durante 10 min" (levanta awdl0 y recibe en ~/Descargas)
    On,
    /// Desactiva AirDrop y restaura el Wi-Fi habitual
    Off,
    /// Busca dispositivos Apple cercanos (requiere AirDrop activo)
    Scan {
        /// Duración del escaneo en segundos
        #[arg(short, long, default_value_t = 8)]
        seconds: u32,
    },
    /// Envía un archivo a un MacBook o iPhone cercano vía AirDrop
    Send {
        /// Ruta del archivo a enviar
        path: String,
        /// Nombre, ID o dirección AWDL del receptor (si se omite envía al primero encontrado)
        #[arg(long, default_value = "auto")]
        to: String,
    },
    /// Envía un enlace URL a un MacBook o iPhone cercano vía AirDrop
    SendUrl {
        /// URL a enviar
        url: String,
        /// Nombre, ID o dirección AWDL del receptor
        #[arg(long, default_value = "auto")]
        to: String,
    },
}

fn main() -> Result<()> {
    let _ = i18n::init();
    init_logging("malus_de_ctl");
    let cli = Cli::parse();

    match cli.command {
        Commands::Status => {
            let active_lang = i18n::current_language();
            let pref = i18n::current_preference();
            let lang_line = tf(
                "ctl.status_language",
                &[
                    ("lang", active_lang.native_name()),
                    ("pref", pref.as_code()),
                ],
            );
            println!("╔═══════════════════════════════════════════════════════════╗");
            println!("║              {}                ║", t("ctl.status_title"));
            println!("╠═══════════════════════════════════════════════════════════╣");
            println!("║ {:<57} ║", t("ctl.status_version"));
            println!("║ {:<57} ║", t("ctl.status_compositor"));
            println!("║ {:<57} ║", t("ctl.status_shell"));
            println!("║ {:<57} ║", t("ctl.status_renderer"));
            println!("║ {:<57} ║", t("ctl.status_power"));
            println!("║ {:<57} ║", t("ctl.status_tiling"));
            println!("║ {:<57} ║", t("ctl.status_integration"));
            println!("║ {:<57} ║", lang_line);
            println!("╚═══════════════════════════════════════════════════════════╝");
        }
        Commands::Tiling { action } => match action {
            TilingAction::Toggle => {
                println!("{}", t("ctl.tiling_toggle"));
            }
            TilingAction::Enable => {
                println!("{}", t("ctl.tiling_enable"));
            }
            TilingAction::Disable => {
                println!("{}", t("ctl.tiling_disable"));
            }
            TilingAction::Status => {
                println!("{}", t("ctl.tiling_status"));
            }
        },
        Commands::Power { action } => match action {
            PowerAction::Get => {
                println!("{}", t("ctl.power_querying"));
                let out = Command::new("powerprofilesctl").arg("get").output();
                if let Ok(o) = out {
                    let prof = String::from_utf8_lossy(&o.stdout);
                    println!("{}", tf("ctl.power_active", &[("profile", prof.trim())]));
                } else {
                    println!("{}", t("ctl.power_fallback"));
                }
            }
            PowerAction::Set { profile } => {
                println!("{}", tf("ctl.power_setting", &[("profile", &profile)]));
                let _ = Command::new("powerprofilesctl")
                    .args(["set", &profile])
                    .status();
            }
        },
        Commands::Workspace { action } => match action {
            WorkspaceAction::Next => println!("{}", t("ctl.workspace_next")),
            WorkspaceAction::Prev => println!("{}", t("ctl.workspace_prev")),
            WorkspaceAction::Goto { index } => {
                println!(
                    "{}",
                    tf("ctl.workspace_goto", &[("index", &index.to_string())])
                );
            }
        },
        Commands::Canopy { apps } => {
            println!("{}", t(if apps { "ctl.canopy_apps_opening" } else { "ctl.canopy_opening" }));
            let _ = Command::new("malus-de-canopy").args(apps.then_some("--apps")).spawn();
        }
        Commands::Pip => {
            println!("{}", t("ctl.pip_toggling"));
        }
        Commands::Ocr => {
            if let Err(err) = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::TriggerOcrCapture,
            ) {
                eprintln!("{}", tf("ctl.screenshot_err", &[("err", &err.to_string())]));
            } else {
                println!("{}", t("ctl.ocr_starting"));
            }
        }
        Commands::Screenshot => {
            if let Err(err) = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::TriggerScreenshot {
                    interactive: true,
                    record_video: false,
                },
            ) {
                eprintln!("{}", tf("ctl.screenshot_err", &[("err", &err.to_string())]));
            } else {
                println!("{}", t("ctl.screenshot_opened"));
            }
        }
        Commands::Recording { action } => match action {
            RecordingAction::Start => {
                if let Err(err) = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::TriggerScreenshot {
                        interactive: true,
                        record_video: true,
                    },
                ) {
                    eprintln!(
                        "{}",
                        tf("ctl.recording_start_err", &[("err", &err.to_string())])
                    );
                } else {
                    println!("{}", t("ctl.recording_started"));
                }
            }
            RecordingAction::Stop => {
                if let Err(err) = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::StopScreenRecording,
                ) {
                    eprintln!(
                        "{}",
                        tf("ctl.recording_stop_err", &[("err", &err.to_string())])
                    );
                } else {
                    println!("{}", t("ctl.recording_stopped"));
                }
            }
        },
        Commands::Vpn { action } => match action {
            VpnAction::SessionEnd => {
                use malus_de_common::vpn_prefs::{
                    active_vpn_uuids, vpns_to_disconnect_on_session_end, VpnPreferences,
                };
                let prefs = VpnPreferences::load();
                for uuid in vpns_to_disconnect_on_session_end(&prefs, &active_vpn_uuids()) {
                    let _ = Command::new("nmcli")
                        .args(["connection", "down", "uuid", &uuid])
                        .status();
                }
            }
        },
        Commands::Graft { action } => handle_graft_command(action)?,
        Commands::Spatial { action } => handle_spatial_command(action)?,
        Commands::Link { action } => handle_link_phone_command(action)?,
        Commands::AirDrop { action } => {
            zbus::block_on(async {
                let conn = match zbus::Connection::session().await {
                    Ok(c) => c,
                    Err(err) => {
                        eprintln!(
                            "{}",
                            tf("ctl.dbus_session_err", &[("err", &err.to_string())])
                        );
                        return;
                    }
                };
                match action {
                    AirDropAction::Status => {
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "GetAirDropStatusJson",
                                &(),
                            )
                            .await
                        {
                            Ok(reply) => {
                                let raw: String = reply.body().deserialize().unwrap_or_default();
                                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                                    println!("{}", t("ctl.airdrop_header"));
                                    println!(
                                        "{}",
                                        tf(
                                            "ctl.airdrop_mode",
                                            &[("value", v["mode"].as_str().unwrap_or("off"))]
                                        )
                                    );
                                    println!(
                                        "{}",
                                        tf(
                                            "ctl.airdrop_radio",
                                            &[(
                                                "value",
                                                v["radio_state"].as_str().unwrap_or("off")
                                            )]
                                        )
                                    );
                                    let rem = v["remaining_seconds"].as_u64().unwrap_or(0);
                                    if rem > 0 {
                                        let mins = (rem / 60).to_string();
                                        let secs = format!("{:02}", rem % 60);
                                        println!(
                                            "{}",
                                            tf(
                                                "ctl.airdrop_remaining",
                                                &[("mins", &mins), ("secs", &secs)]
                                            )
                                        );
                                    }
                                    println!(
                                        "{}",
                                        tf(
                                            "ctl.airdrop_name",
                                            &[(
                                                "value",
                                                v["device_name"].as_str().unwrap_or("Malus DE")
                                            )]
                                        )
                                    );
                                    println!(
                                        "{}",
                                        tf(
                                            "ctl.airdrop_downloads",
                                            &[(
                                                "value",
                                                v["downloads_dir"]
                                                    .as_str()
                                                    .unwrap_or("~/Descargas")
                                            )]
                                        )
                                    );
                                    let ready = if v["hardware_ready"].as_bool().unwrap_or(false) {
                                        t("ctl.airdrop_hw_ready")
                                    } else {
                                        t("ctl.airdrop_hw_not_ready")
                                    };
                                    let ch = v["channel"]
                                        .as_u64()
                                        .map(|c| c.to_string())
                                        .unwrap_or_else(|| "-".to_string());
                                    println!(
                                        "{}",
                                        tf(
                                            "ctl.airdrop_hardware",
                                            &[
                                                ("ready", ready),
                                                ("mode", v["radio_mode"].as_str().unwrap_or("-")),
                                                ("station", v["station"].as_str().unwrap_or("-")),
                                                ("channel", &ch),
                                            ]
                                        )
                                    );
                                    if let Some(err) = v["last_error"].as_str() {
                                        println!("{}", tf("ctl.airdrop_notice", &[("err", err)]));
                                    }
                                    if let Some(peers) = v["peers"].as_array() {
                                        println!(
                                            "{}",
                                            tf(
                                                "ctl.airdrop_nearby_devices",
                                                &[("count", &peers.len().to_string())]
                                            )
                                        );
                                        for p in peers {
                                            println!(
                                                "     • {} [{}]",
                                                p["name"].as_str().unwrap_or("?"),
                                                p["address"].as_str().unwrap_or("")
                                            );
                                        }
                                    }
                                } else {
                                    println!("{}", raw);
                                }
                            }
                            Err(err) => {
                                eprintln!(
                                    "{}",
                                    tf("ctl.airdrop_no_response", &[("err", &err.to_string())])
                                );
                            }
                        }
                    }
                    AirDropAction::On => {
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "SetAirDropMode",
                                &("everyone",),
                            )
                            .await
                        {
                            Ok(reply) if reply.body().deserialize::<bool>().unwrap_or(false) => {
                                println!("{}", t("ctl.airdrop_on_ok"));
                                println!("{}", t("ctl.airdrop_on_ax210_note"));
                            }
                            Ok(_) => eprintln!("{}", t("ctl.airdrop_on_failed")),
                            Err(err) => {
                                eprintln!("{}", tf("ctl.dbus_err", &[("err", &err.to_string())]))
                            }
                        }
                    }
                    AirDropAction::Off => {
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "SetAirDropMode",
                                &("off",),
                            )
                            .await
                        {
                            Ok(_) => println!("{}", t("ctl.airdrop_off_ok")),
                            Err(err) => {
                                eprintln!("{}", tf("ctl.dbus_err", &[("err", &err.to_string())]))
                            }
                        }
                    }
                    AirDropAction::Scan { seconds } => {
                        println!(
                            "{}",
                            tf("ctl.airdrop_scanning", &[("seconds", &seconds.to_string())])
                        );
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "ScanAirDropPeers",
                                &(seconds,),
                            )
                            .await
                        {
                            Ok(reply) => {
                                let peers: Vec<(String, String, String)> =
                                    reply.body().deserialize().unwrap_or_default();
                                if peers.is_empty() {
                                    println!("{}", t("ctl.airdrop_no_peers"));
                                } else {
                                    for (id, name, addr) in peers {
                                        println!("  • {}  (id: {}, addr: {})", name, id, addr);
                                    }
                                }
                            }
                            Err(err) => eprintln!(
                                "{}",
                                tf("ctl.airdrop_scan_err", &[("err", &err.to_string())])
                            ),
                        }
                    }
                    AirDropAction::Send { path, to } => {
                        let abs = std::fs::canonicalize(&path)
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or(path);
                        println!(
                            "{}",
                            tf("ctl.airdrop_sending_file", &[("path", &abs), ("to", &to)])
                        );
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "SendAirDropFile",
                                &(to, abs),
                            )
                            .await
                        {
                            Ok(reply) => {
                                let (ok, msg): (bool, String) =
                                    reply.body().deserialize().unwrap_or((false, String::new()));
                                if ok {
                                    println!("✅ {}", msg);
                                } else {
                                    eprintln!("❌ {}", msg);
                                }
                            }
                            Err(err) => {
                                eprintln!("{}", tf("ctl.dbus_err", &[("err", &err.to_string())]))
                            }
                        }
                    }
                    AirDropAction::SendUrl { url, to } => {
                        println!(
                            "{}",
                            tf("ctl.airdrop_sending_url", &[("url", &url), ("to", &to)])
                        );
                        match conn
                            .call_method(
                                Some("org.malus_de.Link"),
                                "/org/malus_de/Link",
                                Some("org.malus_de.Link"),
                                "SendAirDropUrl",
                                &(to, url),
                            )
                            .await
                        {
                            Ok(reply) => {
                                let (ok, msg): (bool, String) =
                                    reply.body().deserialize().unwrap_or((false, String::new()));
                                if ok {
                                    println!("✅ {}", msg);
                                } else {
                                    eprintln!("❌ {}", msg);
                                }
                            }
                            Err(err) => {
                                eprintln!("{}", tf("ctl.dbus_err", &[("err", &err.to_string())]))
                            }
                        }
                    }
                }
            });
        }
        Commands::Reload { component } => {
            let comp = component.as_deref().unwrap_or("all");
            println!("{}", tf("ctl.reload_starting", &[("comp", comp)]));
            let bin_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                .unwrap_or_else(|| std::path::PathBuf::from("/usr/bin"));

            let targets = match comp {
                "shell" | "top-bar" | "topbar" | "dock" | "notifications" | "wallpaper" => {
                    vec!["malus-de-shell"]
                }
                "link" => vec!["malus-de-link"],
                _ => vec!["malus-de-shell"],
            };

            let wayland_disp =
                std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
            for binary in targets {
                println!("{}", tf("ctl.reload_restarting", &[("binary", binary)]));
                let _ = Command::new("killall").arg("-9").arg(binary).status();
                let bin_path = bin_dir.join(binary);
                let exec_cmd = if bin_path.exists() {
                    bin_path.to_str().unwrap().to_string()
                } else {
                    binary.to_string()
                };
                let mut cmd = Command::new(&exec_cmd);
                if binary == "malus-de-link" {
                    cmd.arg("--session-start");
                }
                cmd.env("WAYLAND_DISPLAY", &wayland_disp);
                cmd.env("GDK_BACKEND", "wayland");
                cmd.process_group(0);
                let _ = cmd.spawn();
            }
            println!("{}", t("ctl.reload_done"));
        }
        Commands::Displays { action } => {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            match action {
                DisplaysAction::Status => {
                    println!("╔═══════════════════════════════════════════════════════════════════════════════╗");
                    println!("║             {}              ║", t("ctl.displays_header"));
                    println!("╚═══════════════════════════════════════════════════════════════════════════════╝");
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_link_line",
                            &[(
                                "state",
                                if cfg.linked_physical_1to1 {
                                    t("ctl.displays_link_on")
                                } else {
                                    t("ctl.displays_link_off")
                                }
                            )]
                        )
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_master_scale",
                            &[
                                ("scale", &format!("{:.4}", cfg.master_scale)),
                                ("pct", &format!("{:.1}", cfg.master_scale * 100.0)),
                            ]
                        )
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_screen_radius",
                            &[("radius", &format!("{:.1}", cfg.screen_corner_radius))]
                        )
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_window_radius",
                            &[("radius", &format!("{:.1}", cfg.window_corner_radius))]
                        )
                    );
                    println!("─────────────────────────────────────────────────────────────────────────────────");
                    for (i, o) in cfg.outputs.iter().enumerate() {
                        let (lw, lh) = o.logical_size();
                        let primary_badge = if o.primary {
                            t("ctl.displays_primary_badge")
                        } else {
                            ""
                        };
                        println!(
                            "{}",
                            tf(
                                "ctl.displays_monitor_line",
                                &[
                                    ("index", &(i + 1).to_string()),
                                    ("name", &o.name),
                                    ("connector", &o.connector),
                                    ("primary", primary_badge),
                                ]
                            )
                        );
                        if let (Some(diag), Some(ppi), Some((w_mm, h_mm))) =
                            (o.effective_diagonal(), o.ppi(), o.physical_size_mm())
                        {
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_panel_known",
                                    &[
                                        ("diag", &format!("{diag:.1}")),
                                        ("w_mm", &format!("{w_mm:.1}")),
                                        ("h_mm", &format!("{h_mm:.1}")),
                                        ("ppi", &format!("{ppi:.2}")),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_resolution",
                                    &[
                                        ("w", &o.width.to_string()),
                                        ("h", &o.height.to_string()),
                                        ("hz", &format!("{:.1}", o.refresh_rate)),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_active_scale",
                                    &[
                                        ("scale", &format!("{:.4}", o.scale)),
                                        ("pct", &format!("{:.1}", o.scale * 100.0)),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_logical_space",
                                    &[
                                        ("lw", &lw.to_string()),
                                        ("lh", &lh.to_string()),
                                        ("x", &o.x.to_string()),
                                        ("y", &o.y.to_string()),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_real_density",
                                    &[("mm", &format!("{:.1}", (100.0 * o.scale / ppi) * 25.4))]
                                )
                            );
                        } else {
                            println!("{}", t("ctl.displays_panel_unknown"));
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_resolution",
                                    &[
                                        ("w", &o.width.to_string()),
                                        ("h", &o.height.to_string()),
                                        ("hz", &format!("{:.1}", o.refresh_rate)),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_active_scale",
                                    &[
                                        ("scale", &format!("{:.4}", o.scale)),
                                        ("pct", &format!("{:.1}", o.scale * 100.0)),
                                    ]
                                )
                            );
                            println!(
                                "{}",
                                tf(
                                    "ctl.displays_logical_space",
                                    &[
                                        ("lw", &lw.to_string()),
                                        ("lh", &lh.to_string()),
                                        ("x", &o.x.to_string()),
                                        ("y", &o.y.to_string()),
                                    ]
                                )
                            );
                        }
                        println!();
                    }
                }
                DisplaysAction::Link { mode } => {
                    let enable = match mode.to_lowercase().as_str() {
                        "enable" | "on" | "1" | "true" => true,
                        _ => false,
                    };
                    cfg.linked_physical_1to1 = enable;
                    if enable {
                        cfg.apply_1to1_link();
                        println!("{}", t("ctl.displays_link_enabled"));
                    } else {
                        cfg.recalculate_layout();
                        println!("{}", t("ctl.displays_link_disabled"));
                    }
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                }
                DisplaysAction::LinkPreset { preset } => {
                    if preset != 1 && preset != 2 {
                        eprintln!(
                            "{}",
                            tf(
                                "ctl.displays_preset_invalid",
                                &[("preset", &preset.to_string())]
                            )
                        );
                        eprintln!("{}", t("ctl.displays_preset_1"));
                        eprintln!("{}", t("ctl.displays_preset_2"));
                        return Ok(());
                    }
                    cfg.apply_linked_preset(preset);
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_preset_applied",
                            &[("preset", &preset.to_string())]
                        )
                    );
                    for o in &cfg.outputs {
                        let (lw, lh) = o.logical_size();
                        println!(
                            "{}",
                            tf(
                                "ctl.displays_preset_output_line",
                                &[
                                    ("name", &o.name),
                                    ("connector", &o.connector),
                                    ("scale", &format!("{:.4}", o.scale)),
                                    ("pct", &format!("{:.2}", o.scale * 100.0)),
                                    ("lw", &lw.to_string()),
                                    ("lh", &lh.to_string()),
                                    ("x", &o.x.to_string()),
                                    ("y", &o.y.to_string()),
                                ]
                            )
                        );
                    }
                }
                DisplaysAction::SetScale { scale } => {
                    if scale < 0.5 || scale > 4.0 {
                        eprintln!(
                            "{}",
                            tf(
                                "ctl.displays_scale_out_of_range",
                                &[("scale", &scale.to_string())]
                            )
                        );
                        return Ok(());
                    }
                    cfg.set_master_scale(scale);
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_master_scale_updated",
                            &[
                                ("scale", &format!("{scale:.4}")),
                                ("pct", &format!("{:.1}", scale * 100.0)),
                            ]
                        )
                    );
                    for o in &cfg.outputs {
                        println!(
                            "{}",
                            tf(
                                "ctl.displays_output_line",
                                &[
                                    ("name", &o.name),
                                    ("connector", &o.connector),
                                    ("scale", &format!("{:.4}", o.scale)),
                                    ("pct", &format!("{:.1}", o.scale * 100.0)),
                                    ("x", &o.x.to_string()),
                                    ("y", &o.y.to_string()),
                                ]
                            )
                        );
                    }
                }
                DisplaysAction::SetOutputScale { index, scale } => {
                    if scale < 0.5 || scale > 4.0 {
                        eprintln!(
                            "{}",
                            tf(
                                "ctl.displays_scale_out_of_range",
                                &[("scale", &scale.to_string())]
                            )
                        );
                        return Ok(());
                    }
                    cfg.set_output_scale(index, scale);
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_output_scale_updated",
                            &[
                                ("index", &index.to_string()),
                                ("linked", &cfg.linked_physical_1to1.to_string()),
                            ]
                        )
                    );
                    for o in &cfg.outputs {
                        println!(
                            "{}",
                            tf(
                                "ctl.displays_output_line",
                                &[
                                    ("name", &o.name),
                                    ("connector", &o.connector),
                                    ("scale", &format!("{:.4}", o.scale)),
                                    ("pct", &format!("{:.1}", o.scale * 100.0)),
                                    ("x", &o.x.to_string()),
                                    ("y", &o.y.to_string()),
                                ]
                            )
                        );
                    }
                }
                DisplaysAction::SwapOrder => {
                    cfg.swap_horizontal_order();
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!("{}", t("ctl.displays_swapped"));
                    for o in &cfg.outputs {
                        println!("   ↳ {} ({}): pos=({}, {})", o.name, o.connector, o.x, o.y);
                    }
                }
                DisplaysAction::Align { mode } => {
                    cfg.set_vertical_alignment(&mode);
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!("{}", tf("ctl.displays_aligned", &[("mode", &mode)]));
                    for o in &cfg.outputs {
                        println!("   ↳ {} ({}): pos=({}, {})", o.name, o.connector, o.x, o.y);
                    }
                }
                DisplaysAction::SetDiagonal { connector, inches } => {
                    if let Some(o) = cfg
                        .outputs
                        .iter_mut()
                        .find(|o| o.connector.eq_ignore_ascii_case(&connector))
                    {
                        o.diagonal_inches = Some(inches);
                        println!(
                            "{}",
                            tf(
                                "ctl.displays_diagonal_updated",
                                &[
                                    ("connector", &connector),
                                    ("inches", &format!("{inches:.1}")),
                                ]
                            )
                        );
                        if cfg.linked_physical_1to1 {
                            cfg.apply_1to1_link();
                        } else {
                            cfg.recalculate_layout();
                        }
                        if let Err(e) = cfg.save() {
                            eprintln!(
                                "{}",
                                tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                            );
                        }
                        let _ = malus_de_common::ipc::IpcClient::send_command(
                            malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                        );
                    } else {
                        eprintln!(
                            "{}",
                            tf("ctl.displays_connector_not_found", &[("connector", &connector)])
                        );
                    }
                }
                DisplaysAction::SetRadius { radius } => {
                    if radius < 0.0 || radius > 100.0 {
                        eprintln!(
                            "{}",
                            tf(
                                "ctl.displays_radius_out_of_range",
                                &[("radius", &radius.to_string())]
                            )
                        );
                        return Ok(());
                    }
                    cfg.screen_corner_radius = radius;
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_screen_radius_updated",
                            &[("radius", &format!("{radius:.1}"))]
                        )
                    );
                }
                DisplaysAction::SetWindowRadius { radius } => {
                    if radius < 0.0 || radius > 100.0 {
                        eprintln!(
                            "{}",
                            tf(
                                "ctl.displays_radius_out_of_range",
                                &[("radius", &radius.to_string())]
                            )
                        );
                        return Ok(());
                    }
                    cfg.window_corner_radius = radius;
                    if let Err(e) = cfg.save() {
                        eprintln!(
                            "{}",
                            tf("ctl.save_config_err", &[("err", &format!("{e:?}"))])
                        );
                    }
                    let _ = malus_de_common::ipc::IpcClient::send_command(
                        malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
                    );
                    println!(
                        "{}",
                        tf(
                            "ctl.displays_window_radius_updated",
                            &[("radius", &format!("{radius:.1}"))]
                        )
                    );
                }
            }
        }
        Commands::Keyboard { action } => match action {
            KeyboardAction::Status => {
                let cfg = malus_de_common::config::InputConfig::load();
                println!(
                    "{}",
                    tf(
                        "ctl.keyboard_active",
                        &[
                            ("layout", &cfg.keyboard_layout),
                            ("name", &cfg.layout_display_name()),
                        ]
                    )
                );
                println!(
                    "{}",
                    tf("ctl.keyboard_variant", &[("variant", &cfg.keyboard_variant)])
                );
                println!(
                    "{}",
                    tf("ctl.keyboard_model", &[("model", &cfg.keyboard_model)])
                );
            }
            KeyboardAction::Set { layout, variant } => {
                let mut cfg = malus_de_common::config::InputConfig::load();
                cfg.keyboard_layout = layout.clone();
                cfg.keyboard_variant = variant.clone();
                if let Err(e) = cfg.save() {
                    eprintln!(
                        "{}",
                        tf("ctl.keyboard_save_err", &[("err", &format!("{e:?}"))])
                    );
                }
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::SetKeyboardLayout {
                        layout: layout.clone(),
                        variant: variant.clone(),
                    },
                );
                println!(
                    "{}",
                    tf(
                        "ctl.keyboard_updated",
                        &[
                            ("layout", &cfg.keyboard_layout),
                            ("name", &cfg.layout_display_name()),
                        ]
                    )
                );
            }
        },
        Commands::FrameStats => {
            let stats = malus_de_common::ipc::IpcClient::take_frame_stats()?
                .ok_or_else(|| anyhow::anyhow!("{}", t("ctl.frame_stats_unavailable")))?;
            println!("{}", serde_json::to_string(&stats)?);
        }
        Commands::HardwareCursor { state } => {
            // El compositor vigila `input.toml` y lo aplica solo.
            let mut cfg = malus_de_common::config::InputConfig::load();
            cfg.hardware_cursor = state == "on";
            cfg.save()?;
            println!(
                "{}",
                t(if cfg.hardware_cursor {
                    "ctl.hardware_cursor_on"
                } else {
                    "ctl.hardware_cursor_off"
                })
            );
        }
        Commands::GlassCache { state } => {
            let enabled = state == "on";
            malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::SetGlassCache { enabled },
            )?;
            println!(
                "{}",
                t(if enabled {
                    "ctl.glass_cache_on"
                } else {
                    "ctl.glass_cache_off"
                })
            );
        }
        Commands::DismissAppSwitcher => {
            println!("{}", t("ctl.dismiss_app_switcher"));
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::HideAppSwitcher,
            );
        }
        Commands::Theme { action } => {
            let is_dark_now = malus_de_common::config::is_dark_mode_active();
            let to_dark = match action {
                Some(ThemeAction::Dark) => true,
                Some(ThemeAction::Light) => false,
                Some(ThemeAction::Toggle) | None => !is_dark_now,
                Some(ThemeAction::Status) => {
                    println!(
                        "{}",
                        tf(
                            "ctl.theme_status",
                            &[(
                                "mode",
                                if is_dark_now {
                                    t("ctl.theme_dark")
                                } else {
                                    t("ctl.theme_light")
                                }
                            )]
                        )
                    );
                    return Ok(());
                }
            };

            println!(
                "{}",
                tf(
                    "ctl.theme_switching",
                    &[(
                        "mode",
                        if to_dark {
                            t("ctl.theme_dark")
                        } else {
                            t("ctl.theme_light")
                        }
                    )]
                )
            );
            let _ = malus_de_common::ipc::IpcClient::prepare_theme_transition();
            malus_de_common::config::sync_system_appearance(to_dark);
            let _ = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::ThemeChanged {
                    theme_name: if to_dark {
                        "Adwaita-Dark".to_string()
                    } else {
                        "Adwaita-Light".to_string()
                    },
                    is_dark: to_dark,
                },
            );
            println!("{}", t("ctl.theme_synced"));
        }
        Commands::Language { value } => match value.as_deref().map(str::trim) {
            None | Some("") | Some("status") => {
                let lang = i18n::current_language();
                let pref = i18n::current_preference();
                println!(
                    "{}",
                    tf(
                        "ctl.language_status",
                        &[
                            ("lang", lang.native_name()),
                            ("code", lang.code()),
                            ("pref", pref.as_code()),
                        ]
                    )
                );
            }
            Some(raw) => {
                let pref = match raw.to_ascii_lowercase().as_str() {
                    "system" | "auto" => LanguagePreference::System,
                    "es" | "spanish" | "español" | "espanol" => LanguagePreference::Es,
                    "en" | "english" | "inglés" | "ingles" => LanguagePreference::En,
                    _ => {
                        eprintln!("{}", tf("ctl.language_invalid", &[("value", raw)]));
                        return Ok(());
                    }
                };
                match i18n::set_language_preference(pref) {
                    Ok(resolved) => {
                        let _ = malus_de_common::ipc::IpcClient::send_command(
                            malus_de_common::ipc::IpcMessage::LanguageChanged {
                                language: pref.as_code().to_string(),
                            },
                        );
                        println!(
                            "{}",
                            tf(
                                "ctl.language_updated",
                                &[
                                    ("lang", resolved.native_name()),
                                    ("pref", pref.as_code()),
                                ]
                            )
                        );
                    }
                    Err(err) => {
                        eprintln!(
                            "{}",
                            tf("ctl.language_save_err", &[("err", &err.to_string())])
                        );
                    }
                }
            }
        },
        Commands::Logout => {
            println!("{}", t("ctl.logout_msg"));
            malus_de_common::crash::mark_clean_session_exit();
            let reopen = malus_de_common::session_restore::load_reopen_windows_pref();
            if malus_de_common::ipc::IpcClient::prepare_session_exit(reopen).is_err() && !reopen {
                malus_de_common::session_restore::clear_session_state();
            }
            let _ = Command::new("pkill")
                .args(["-TERM", "-f", "malus-de-compositor"])
                .status();
            let _ = Command::new("killall")
                .args(["-TERM", "malus-de-compositor"])
                .status();
        }
        Commands::RestoreSession => {
            let count = malus_de_common::session_restore::restore_pending_session_blocking(None);
            println!("Session restore launched {} window(s).", count);
        }
    }

    Ok(())
}

fn publish_graft_url_dbus(app_id: &str, url: &str, title: &str) -> Result<bool> {
    if !malus_de_common::graft::is_valid_graft_url(url) {
        anyhow::bail!("URL no permitida para Graft (solo http:// o https://)");
    }
    let clean_app = if app_id.trim().is_empty() {
        "web-browser"
    } else {
        app_id.trim()
    };
    let clean_title: String = if title.trim().is_empty() {
        url.chars().take(120).collect()
    } else {
        title.trim().chars().take(180).collect()
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let activity = malus_de_common::graft::GraftActivity {
        activity_type: "malus.browser.url".to_string(),
        app_id: clean_app.to_string(),
        title: clean_title,
        target: malus_de_common::graft::GraftTarget::Url {
            url: url.to_string(),
        },
        state: serde_json::Value::Null,
        updated_at: now,
    };
    let json = serde_json::to_string(&activity)?;
    // Sin PollenDrop en marcha no hay a quién ofrecérselo: el navegador publica a cada pestaña.
    let Some((ok, err)) = malus_de_common::link::call_if_running_blocking::<_, (bool, String)>(
        "PublishGraftActivity",
        &(clean_app, json.as_str()),
    ) else {
        return Ok(false);
    };
    if !ok && !err.is_empty() {
        anyhow::bail!("{}", err);
    }
    Ok(ok)
}

fn clear_graft_activity_dbus(app_id: &str) -> Result<bool> {
    let clean_app = if app_id.trim().is_empty() {
        "web-browser"
    } else {
        app_id.trim()
    };
    Ok(malus_de_common::link::call_if_running_blocking("ClearGraftActivity", &(clean_app,)).unwrap_or(false))
}

fn handle_graft_command(action: GraftAction) -> Result<()> {
    use std::io::{Read, Write};

    match action {
        GraftAction::PublishUrl { url, title, app_id } => {
            publish_graft_url_dbus(&app_id, &url, &title)?;
        }
        GraftAction::Clear { app_id } => {
            let _ = clear_graft_activity_dbus(&app_id)?;
        }
        GraftAction::NativeHost => {
            // Protocolo estándar Native Messaging (Chrome / Firefox): prefijo u32 LE + JSON.
            let mut stdin = std::io::stdin().lock();
            let mut stdout = std::io::stdout().lock();
            let mut len_buf = [0u8; 4];
            while stdin.read_exact(&mut len_buf).is_ok() {
                let msg_len = u32::from_le_bytes(len_buf) as usize;
                if msg_len == 0 || msg_len > 32 * 1024 {
                    break;
                }
                let mut payload = vec![0u8; msg_len];
                if stdin.read_exact(&mut payload).is_err() {
                    break;
                }
                let resp = match serde_json::from_slice::<serde_json::Value>(&payload) {
                    Ok(v) => {
                        let act = v.get("action").and_then(|x| x.as_str()).unwrap_or("");
                        let app_id = v
                            .get("app_id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("web-browser");
                        if act == "clear" {
                            let ok = clear_graft_activity_dbus(app_id).unwrap_or(false);
                            serde_json::json!({ "ok": ok })
                        } else if act == "publish" {
                            let url = v.get("url").and_then(|x| x.as_str()).unwrap_or("");
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                            match publish_graft_url_dbus(app_id, url, title) {
                                Ok(ok) => serde_json::json!({ "ok": ok }),
                                Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                            }
                        } else {
                            serde_json::json!({ "ok": false, "error": "unknown action" })
                        }
                    }
                    Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
                };
                if let Ok(out) = serde_json::to_vec(&resp) {
                    let _ = stdout.write_all(&(out.len() as u32).to_le_bytes());
                    let _ = stdout.write_all(&out);
                    let _ = stdout.flush();
                }
            }
        }
    }
    Ok(())
}

fn handle_spatial_command(action: SpatialAction) -> Result<()> {
    let conn = zbus::blocking::Connection::session()?;
    match action {
        SpatialAction::Status => {
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "GetSpatialStatusJson",
                &(),
            )?;
            let json: String = reply.body().deserialize()?;
            if let Ok(st) =
                serde_json::from_str::<malus_de_common::spatial::SpatialStatusSnapshot>(&json)
            {
                println!("Control Universal: {}", if st.universal_control_enabled { "activo" } else { "desactivado" });
                println!("  Borde izquierdo: {}", st.left_edge_device.as_deref().unwrap_or("desactivado"));
                println!("  Borde derecho:   {}", st.right_edge_device.as_deref().unwrap_or("desactivado"));
                println!(
                    "Pantalla externa virtual: {}",
                    st.active_virtual_display_peer
                        .as_deref()
                        .unwrap_or("inactiva")
                );
                println!(
                    "Ventana remota individual: {}",
                    st.active_remote_window_peer
                        .as_deref()
                        .unwrap_or("inactiva")
                );
            } else {
                println!("{json}");
            }
        }
        SpatialAction::Control {
            enabled,
            push_edge,
            left,
            right,
        } => {
            let norm = |s: String| {
                let t = s.trim();
                if t.is_empty() || t.eq_ignore_ascii_case("off") || t.eq_ignore_ascii_case("none") {
                    String::new()
                } else {
                    t.to_string()
                }
            };
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "SetUniversalControlConfig",
                &(enabled, push_edge, true, norm(left), norm(right)),
            )?;
            let ok: bool = reply.body().deserialize()?;
            println!("Control Universal actualizado: {ok}");
        }
        SpatialAction::Extend {
            target,
            width,
            height,
            fps,
            side,
        } => {
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "StartVirtualDisplay",
                &(target.as_str(), width, height, fps, side.as_str()),
            )?;
            let (ok, msg): (bool, String) = reply.body().deserialize()?;
            if ok {
                println!("Pantalla externa virtual activa (sesión: {msg})");
            } else {
                anyhow::bail!("No se pudo extender la pantalla: {msg}");
            }
        }
        SpatialAction::DisconnectDisplay => {
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "StopVirtualDisplay",
                &(),
            )?;
            let ok: bool = reply.body().deserialize()?;
            println!("Pantalla externa virtual desconectada: {ok}");
        }
        SpatialAction::SendWindow {
            target,
            window_id,
            fps,
        } => {
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "StartRemoteWindow",
                &(target.as_str(), window_id, fps),
            )?;
            let (ok, msg): (bool, String) = reply.body().deserialize()?;
            if ok {
                println!("Ventana remota individual activa (sesión: {msg})");
            } else {
                anyhow::bail!("No se pudo enviar la ventana: {msg}");
            }
        }
        SpatialAction::StopWindow => {
            let reply = conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "StopRemoteWindow",
                &(),
            )?;
            let ok: bool = reply.body().deserialize()?;
            println!("Ventana remota individual detenida: {ok}");
        }
    }
    Ok(())
}

fn handle_link_phone_command(action: LinkAction) -> Result<()> {
    let conn = zbus::blocking::Connection::session()?;
    match action {
        LinkAction::Status => {
            let adb_json: String = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "GetAndroidStatusJson",
                    &(),
                )?
                .body()
                .deserialize()?;
            let cam_json: String = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "GetPhoneCameraStatusJson",
                    &(),
                )?
                .body()
                .deserialize()?;
            let kdc_json: String = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "ListKdeConnectDevicesJson",
                    &(),
                )?
                .body()
                .deserialize()?;

            if let Ok(adb) =
                serde_json::from_str::<malus_de_common::phone::AndroidMirrorStatus>(&adb_json)
            {
                println!(
                    "Android ADB: {} (adb={}, scrcpy={})",
                    adb.devices.len(),
                    adb.adb_available,
                    adb.scrcpy_available
                );
                for d in adb.devices {
                    println!("  - {} [{}] ({:?}, {})", d.model, d.serial, d.transport, d.state);
                }
            }
            if let Ok(cam) =
                serde_json::from_str::<malus_de_common::phone::PhoneCameraStatus>(&cam_json)
            {
                println!(
                    "Cámara webcam: {} (backend={:?}, v4l2={:?})",
                    if cam.active { "activa" } else { "inactiva" },
                    cam.backend,
                    cam.v4l2_state
                );
            }
            if let Ok(kdc) =
                serde_json::from_str::<malus_de_common::phone::KdeConnectStatus>(&kdc_json)
            {
                println!(
                    "KDE Connect: {} (en ejecución={}, conflicto={})",
                    if kdc.enabled { "activo" } else { "desactivado" },
                    kdc.running,
                    kdc.conflict_detected
                );
                for d in kdc.devices {
                    let bat = if d.battery_charge >= 0 {
                        format!("{}%", d.battery_charge)
                    } else {
                        "—".to_string()
                    };
                    println!(
                        "  - {} [{}] (emparejado={}, conectado={}, batería={})",
                        d.name, d.device_id, d.paired, d.reachable, bat
                    );
                }
            }
        }
        LinkAction::Ring { device } => {
            conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "RingDevice",
                &(device.as_str(),),
            )?;
            println!("{}", t("ctl.link_ring"));
        }
        LinkAction::Share { path, device } => {
            conn.call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "ShareFile",
                &(device.as_str(), path.as_str()),
            )?;
            println!("{}", tf("ctl.link_share", &[("path", &path)]));
        }
        LinkAction::PairCode { host_port, code } => {
            let (ok, msg): (bool, String) = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "PairAndroidWithCode",
                    &(host_port.as_str(), code.as_str()),
                )?
                .body()
                .deserialize()?;
            if ok {
                println!("{msg}");
            } else {
                anyhow::bail!("{msg}");
            }
        }
        LinkAction::Mirror {
            serial,
            turn_off_screen,
        } => {
            let (ok, msg): (bool, String) = conn
                .call_method(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    Some("org.malus_de.Link"),
                    "MirrorAndroidDevice",
                    &(serial.as_str(), turn_off_screen),
                )?
                .body()
                .deserialize()?;
            if ok {
                println!("{msg}");
            } else {
                anyhow::bail!("{msg}");
            }
        }
        LinkAction::Camera {
            mode,
            serial,
            facing,
            fps,
            mic,
        } => {
            if mode.eq_ignore_ascii_case("off") || mode.eq_ignore_ascii_case("stop") {
                let ok: bool = conn
                    .call_method(
                        Some("org.malus_de.Link"),
                        "/org/malus_de/Link",
                        Some("org.malus_de.Link"),
                        "StopPhoneCamera",
                        &(),
                    )?
                    .body()
                    .deserialize()?;
                println!("Cámara del teléfono detenida: {ok}");
            } else {
                let (ok, msg): (bool, String) = conn
                    .call_method(
                        Some("org.malus_de.Link"),
                        "/org/malus_de/Link",
                        Some("org.malus_de.Link"),
                        "StartPhoneCamera",
                        &(serial.as_str(), facing.as_str(), 1920u32, 1080u32, fps, mic),
                    )?
                    .body()
                    .deserialize()?;
                if ok {
                    println!("Cámara del teléfono activa.");
                } else {
                    anyhow::bail!("{msg}");
                }
            }
        }
    }
    Ok(())
}

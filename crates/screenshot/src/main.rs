use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};
use gtk4::prelude::*;
use gtk4::{
    Align, CssProvider, DrawingArea, EventControllerKey, GestureDrag, Label, Overlay,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{send_ipc_message, IpcMessage};
use malus_de_common::logging::init_logging;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;
use tracing::info;

mod preview_ui;
mod recorder;
pub mod toolbar;

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureMode {
    Toolbar,
    Area,
    Window,
    Full,
    Ocr,
    Record,
}

#[derive(Parser, Debug)]
#[command(name = "malus-de-screenshot")]
#[command(about = "Herramienta de Captura de Pantalla y Extractor OCR de Malus DE")]
struct Args {
    #[arg(
        short,
        long,
        value_enum,
        default_value_t = CaptureMode::Toolbar,
        help = "Modo de captura"
    )]
    mode: CaptureMode,

    #[arg(
        short,
        long,
        help = "Copia la captura al portapapeles sin guardarla en Imágenes"
    )]
    clipboard_only: bool,

    #[arg(long, help = "Rectángulo de recorte (x,y,w,h,surface_w,surface_h)")]
    crop: Option<String>,

    #[arg(long, help = "Directorio destino para guardar la captura")]
    save_dir: Option<PathBuf>,

    #[arg(long, help = "Nombre de salida/monitor específico a capturar")]
    output: Option<String>,

    #[arg(long, help = "ID de ventana del compositor para captura aislada RGBA transparente")]
    window_id: Option<u64>,

    #[arg(long, help = "Mostrar la tarjeta de vista previa para una grabación terminada")]
    show_recording: Option<PathBuf>,

    #[arg(long, default_value_t = 0, help = "Temporizador en segundos")]
    delay: u32,
}

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);

fn parse_crop_arg(crop_str: &str) -> Option<AreaSelection> {
    let parts: Vec<f64> = crop_str
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    if parts.len() == 6 {
        Some(AreaSelection {
            rect: SelectionRect {
                x: parts[0],
                y: parts[1],
                width: parts[2],
                height: parts[3],
                surface_width: parts[4],
                surface_height: parts[5],
            },
        })
    } else if parts.len() == 4 {
        Some(AreaSelection {
            rect: SelectionRect {
                x: parts[0],
                y: parts[1],
                width: parts[2],
                height: parts[3],
                surface_width: parts[0] + parts[2],
                surface_height: parts[1] + parts[3],
            },
        })
    } else {
        None
    }
}

fn main() -> Result<()> {
    init_logging("malus_de_screenshot");
    let _ = malus_de_common::i18n::init();
    let args = Args::parse();

    if let Some(recording_path) = args.show_recording {
        play_capture_sound();
        show_capture_ui(
            CaptureMode::Record,
            Some(recording_path),
            t("screenshot.recording_completed").to_string(),
        );
        return Ok(());
    }

    info!("Iniciando captura con modo: {:?}", args.mode);

    match args.mode {
        CaptureMode::Toolbar => {
            if let Err(e) = send_ipc_message(&IpcMessage::TriggerScreenshot {
                interactive: true,
                record_video: false,
            }) {
                tracing::warn!("No se pudo enviar solicitud nativa al compositor: {e}");
                let action = toolbar::run_interactive_toolbar(None)?;
                match action {
                    toolbar::ToolbarResult::Capture {
                        mode: _,
                        rect,
                        options,
                    } => {
                        if options.timer_seconds > 0 {
                            recorder::run_countdown(options.timer_seconds)?;
                        }
                        let source = request_compositor_capture(args.output.as_deref())?;
                        let final_source = if let Some(r) = rect {
                            let cropped = crop_capture(
                                &source,
                                &AreaSelection {
                                    rect: SelectionRect {
                                        x: r.x,
                                        y: r.y,
                                        width: r.width,
                                        height: r.height,
                                        surface_width: r.surface_width,
                                        surface_height: r.surface_height,
                                    },
                                },
                            )?;
                            remove_temporary_capture(&source);
                            cropped
                        } else {
                            source
                        };
                        let save_dir = match options.destination {
                            toolbar::SaveDestination::Desktop => {
                                let home = std::env::var_os("HOME")
                                    .map(PathBuf::from)
                                    .unwrap_or_else(|| PathBuf::from("."));
                                home.join(t("screenshot.dir_desktop"))
                            }
                            toolbar::SaveDestination::Documents => {
                                let home = std::env::var_os("HOME")
                                    .map(PathBuf::from)
                                    .unwrap_or_else(|| PathBuf::from("."));
                                home.join(t("screenshot.dir_documents"))
                            }
                            _ => screenshots_directory(),
                        };
                        let clipboard_only = options.destination
                            == toolbar::SaveDestination::Clipboard
                            || args.clipboard_only;
                        finish_capture_with_dir(
                            CaptureMode::Toolbar,
                            final_source,
                            clipboard_only,
                            &save_dir,
                        )?;
                    }
                    toolbar::ToolbarResult::Record {
                        mode: _,
                        rect,
                        options,
                    } => {
                        if options.timer_seconds > 0 {
                            recorder::run_countdown(options.timer_seconds)?;
                        }
                        let video_path = recorder::start_screen_recording(rect, &options)?;
                        play_capture_sound();
                        send_capture_notification(
                            t("screenshot.notif_recording_saved_title"),
                            &tf(
                                "screenshot.notif_saved_to",
                                &[("path", &video_path.display().to_string())],
                            ),
                        );
                        show_capture_ui(
                            CaptureMode::Record,
                            Some(video_path),
                            t("screenshot.recording_completed").to_string(),
                        );
                    }
                    toolbar::ToolbarResult::Cancel => {}
                }
            }
        }
        CaptureMode::Full => {
            if args.delay > 0 {
                std::thread::sleep(Duration::from_secs(args.delay as u64));
            }
            let source = request_compositor_capture(args.output.as_deref())?;
            let dest_dir = args.save_dir.unwrap_or_else(screenshots_directory);
            finish_capture_with_dir(args.mode, source, args.clipboard_only, &dest_dir)?;
        }
        CaptureMode::Area => {
            if args.delay > 0 {
                std::thread::sleep(Duration::from_secs(args.delay as u64));
            }
            let selection = match args.crop.as_deref().and_then(parse_crop_arg) {
                Some(sel) => sel,
                None => select_area()?,
            };
            let source = request_compositor_capture(args.output.as_deref())?;
            let crop_result = crop_capture(&source, &selection);
            remove_temporary_capture(&source);
            let dest_dir = args.save_dir.unwrap_or_else(screenshots_directory);
            finish_capture_with_dir(
                CaptureMode::Area,
                crop_result?,
                args.clipboard_only,
                &dest_dir,
            )?;
        }
        CaptureMode::Window => {
            if args.delay > 0 {
                std::thread::sleep(Duration::from_secs(args.delay as u64));
            }
            let final_source = if let Some(wid) = args.window_id {
                match request_compositor_window_capture(wid, args.output.as_deref()) {
                    Ok(isolated_path) => isolated_path,
                    Err(err) => {
                        tracing::warn!(
                            "Captura aislada de ventana {wid} falló ({err:#}); usando recorte sobre pantalla"
                        );
                        let source = request_compositor_capture(args.output.as_deref())?;
                        if let Some(selection) = args.crop.as_deref().and_then(parse_crop_arg) {
                            let cropped = crop_capture(&source, &selection);
                            remove_temporary_capture(&source);
                            cropped?
                        } else {
                            source
                        }
                    }
                }
            } else {
                let source = request_compositor_capture(args.output.as_deref())?;
                if let Some(selection) = args.crop.as_deref().and_then(parse_crop_arg) {
                    let cropped = crop_capture(&source, &selection);
                    remove_temporary_capture(&source);
                    cropped?
                } else {
                    source
                }
            };
            let dest_dir = args.save_dir.unwrap_or_else(screenshots_directory);
            finish_capture_with_dir(
                CaptureMode::Window,
                final_source,
                args.clipboard_only,
                &dest_dir,
            )?;
        }
        CaptureMode::Record => {
            let options = toolbar::ToolbarOptions {
                destination: toolbar::SaveDestination::Screenshots,
                timer_seconds: 0,
                record_audio: false,
                lossless: false,
                show_cursor: true,
            };
            let _video_path = recorder::start_screen_recording(None, &options)?;
        }
        CaptureMode::Ocr => {
            run_ocr_capture(args.crop.as_deref(), args.output.as_deref(), args.delay)?;
        }
    }

    Ok(())
}

fn finish_capture_with_dir(
    mode: CaptureMode,
    source: PathBuf,
    clipboard_only: bool,
    destination_dir: &std::path::Path,
) -> Result<()> {
    // Alerta auditiva inmediata al momento del disparo de captura
    play_capture_sound();

    if clipboard_only {
        let copy_result = copy_image_to_clipboard(&source);
        remove_temporary_capture(&source);
        copy_result?;
        info!("Captura copiada al portapapeles.");
        send_capture_notification(
            t("screenshot.notif_capture_ready_title"),
            t("screenshot.notif_copied_to_clipboard"),
        );
        show_capture_ui(mode, None, t("screenshot.clipboard_copied").to_string());
        return Ok(());
    }

    let save_result = save_capture(source.clone(), destination_dir);
    remove_temporary_capture(&source);
    let path = save_result?;
    info!("Captura guardada en {}", path.display());
    let clipboard_status = match copy_image_to_clipboard(&path) {
        Ok(()) => {
            info!("Captura copiada al portapapeles.");
            t("screenshot.clipboard_copied").to_string()
        }
        Err(error) => {
            let message = tf(
                "screenshot.clipboard_copy_error",
                &[("error", &format!("{error:#}"))],
            );
            tracing::warn!("{message}");
            message
        }
    };
    send_capture_notification(
        t("screenshot.notif_screenshot_title"),
        &tf(
            "screenshot.notif_saved_to",
            &[("path", &path.display().to_string())],
        ),
    );
    show_capture_ui(mode, Some(path), clipboard_status);
    Ok(())
}

fn send_capture_notification(summary: &str, body: &str) {
    let result = zbus::block_on(async {
        let connection = zbus::Connection::session().await?;
        connection
            .call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "Malus DE",
                    0u32,
                    "camera-photo-symbolic",
                    summary,
                    body,
                    Vec::<String>::new(),
                    HashMap::<String, zbus::zvariant::Value<'_>>::new(),
                    5000i32,
                ),
            )
            .await?;
        Ok::<(), zbus::Error>(())
    });
    if let Err(error) = result {
        tracing::warn!("No se pudo mostrar el aviso de captura: {error}");
    }
}

fn play_capture_sound() {
    std::thread::spawn(|| {
        let sound_candidates = [
            "/usr/share/sounds/freedesktop/stereo/screen-capture.oga",
            "/usr/share/sounds/freedesktop/stereo/camera-shutter.oga",
        ];
        let sound_file = sound_candidates
            .iter()
            .find(|p| std::path::Path::new(p).exists());

        // 1. pw-play (PipeWire nativo - latencia casi cero)
        if let Some(&file) = sound_file {
            if let Ok(status) = Command::new("pw-play").arg(file).status() {
                if status.success() {
                    return;
                }
            }
        }

        // 2. canberra-gtk-play (libcanberra - integración con temas de sonido de escritorio)
        for id in ["screen-capture", "camera-shutter"] {
            if let Ok(status) = Command::new("canberra-gtk-play")
                .args(["--id", id])
                .status()
            {
                if status.success() {
                    return;
                }
            }
        }

        // 3. paplay (PulseAudio / PipeWire Pulse)
        if let Some(&file) = sound_file {
            if let Ok(status) = Command::new("paplay").arg(file).status() {
                if status.success() {
                    return;
                }
            }
        }
    });
}

fn request_compositor_window_capture(
    window_id: u64,
    output_name: Option<&str>,
) -> Result<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR no está definido")?;
    let token = format!(
        "malus-screenshot-window-{}-{}-{}",
        window_id,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("El reloj del sistema está antes de UNIX_EPOCH")?
            .as_nanos()
    );
    let destination = runtime_dir.join(format!("{token}.png"));
    let message = IpcMessage::CaptureWindowScreenshot {
        destination: destination.to_string_lossy().into_owned(),
        window_id,
        output_name: output_name.map(str::to_string),
    };
    send_ipc_message(&message).context("No se pudo enviar la solicitud al compositor Malus")?;

    let started = std::time::Instant::now();
    info!("Solicitud de captura aislada de ventana {window_id} enviada al compositor...");
    let error_path = destination.with_extension("error");
    let deadline = started + CAPTURE_TIMEOUT;
    while std::time::Instant::now() < deadline {
        if destination.is_file() {
            info!(
                "Captura aislada de ventana {window_id} completada en {} ms",
                started.elapsed().as_millis()
            );
            return Ok(destination);
        }
        if let Ok(error) = fs::read_to_string(&error_path) {
            let _ = fs::remove_file(&error_path);
            anyhow::bail!("El compositor no pudo capturar la ventana aislada: {error}");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    anyhow::bail!(
        "El compositor no respondió a la captura de ventana en {} segundos",
        CAPTURE_TIMEOUT.as_secs()
    );
}

fn select_ocr_language_from_list(langs_output: &str) -> Option<String> {
    let langs: Vec<&str> = langs_output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("List of available"))
        .collect();
    let has_spa = langs.iter().any(|&l| l == "spa");
    let has_eng = langs.iter().any(|&l| l == "eng");
    match (has_spa, has_eng) {
        (true, true) => Some("spa+eng".to_string()),
        (true, false) => Some("spa".to_string()),
        (false, true) => Some("eng".to_string()),
        (false, false) => langs.first().map(|s| (*s).to_string()),
    }
}

fn format_ocr_preview(text: &str, max_chars: usize) -> String {
    let normalized = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = normalized.chars();
    let preview: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

fn prepare_ocr_image(source_path: &std::path::Path) -> PathBuf {
    let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file(source_path) else {
        return source_path.to_path_buf();
    };
    let w = pixbuf.width();
    let h = pixbuf.height();
    // Escalar 2× recortes pequeños (< 900 px) mejora notablemente la precisión de Tesseract en texto UI
    if w > 0 && h > 0 && w < 900 && h < 900 {
        if let Some(scaled) = pixbuf.scale_simple(
            w * 2,
            h * 2,
            gtk4::gdk_pixbuf::InterpType::Bilinear,
        ) {
            let upscaled_path = source_path.with_extension("ocr2x.png");
            if scaled.savev(&upscaled_path, "png", &[]).is_ok() {
                return upscaled_path;
            }
        }
    }
    source_path.to_path_buf()
}

fn copy_text_to_clipboard(text: &str) -> Result<()> {
    let mut child = Command::new("wl-copy")
        .args(["--type", "text/plain;charset=utf-8"])
        .stdin(Stdio::piped())
        .spawn()
        .context("No se pudo iniciar wl-copy; instala wl-clipboard para copiar texto OCR")?;
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!("wl-copy no abrió la entrada de datos");
    };
    let write_res = stdin.write_all(text.as_bytes()).and_then(|_| stdin.flush());
    drop(stdin);
    if let Err(error) = write_res {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("No se pudo enviar el texto OCR a wl-copy");
    }
    let status = child.wait().context("No se pudo esperar a wl-copy")?;
    if !status.success() {
        anyhow::bail!("wl-copy terminó con error: {status}");
    }
    Ok(())
}

fn run_ocr_capture(
    crop_arg: Option<&str>,
    output_name: Option<&str>,
    delay_secs: u32,
) -> Result<()> {
    let selection = if let Some(sel) = crop_arg.and_then(parse_crop_arg) {
        sel
    } else {
        select_area()?
    };

    if delay_secs > 0 {
        std::thread::sleep(Duration::from_secs(delay_secs as u64));
    }

    let source = request_compositor_capture(output_name)?;
    let cropped = match crop_capture(&source, &selection) {
        Ok(path) => {
            remove_temporary_capture(&source);
            path
        }
        Err(err) => {
            remove_temporary_capture(&source);
            return Err(err);
        }
    };

    let ocr_input = prepare_ocr_image(&cropped);

    let langs_out = Command::new("tesseract")
        .arg("--list-langs")
        .output();

    let lang_arg = match langs_out {
        Ok(out) => {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            select_ocr_language_from_list(&combined)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if ocr_input != cropped {
                remove_temporary_capture(&ocr_input);
            }
            remove_temporary_capture(&cropped);
            send_capture_notification(
                t("screenshot.notif_ocr_missing_title"),
                t("screenshot.notif_ocr_missing_body"),
            );
            anyhow::bail!(
                "tesseract no está instalado; instala 'tesseract' y 'tesseract-langpack-spa'"
            );
        }
        Err(_) => None,
    };

    let mut cmd = Command::new("tesseract");
    cmd.arg(&ocr_input).arg("stdout");
    if let Some(ref lang) = lang_arg {
        cmd.args(["-l", lang]);
    }
    cmd.args(["--psm", "6"]);

    let output = cmd.output().context("Error al ejecutar tesseract para OCR")?;
    if ocr_input != cropped {
        remove_temporary_capture(&ocr_input);
    }
    remove_temporary_capture(&cropped);

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        send_capture_notification(t("screenshot.notif_ocr_error_title"), stderr.trim());
        anyhow::bail!("tesseract finalizó con error: {}", stderr.trim());
    }

    let extracted = String::from_utf8_lossy(&output.stdout).trim().to_string();
    play_capture_sound();

    if extracted.is_empty() {
        send_capture_notification(
            t("screenshot.notif_ocr_empty_title"),
            t("screenshot.notif_ocr_empty_body"),
        );
        info!("OCR completado sin texto legible.");
        return Ok(());
    }

    copy_text_to_clipboard(&extracted)?;
    let preview = format_ocr_preview(&extracted, 120);
    info!("Texto OCR copiado al portapapeles ({} caracteres)", extracted.chars().count());
    send_capture_notification(t("screenshot.notif_ocr_copied_title"), &preview);
    Ok(())
}

fn request_compositor_capture(output_name: Option<&str>) -> Result<PathBuf> {
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .context("XDG_RUNTIME_DIR no está definido")?;
    let token = format!(
        "malus-screenshot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("El reloj del sistema está antes de UNIX_EPOCH")?
            .as_nanos()
    );
    let destination = runtime_dir.join(format!("{token}.png"));
    let message = if let Some(out) = output_name {
        IpcMessage::CaptureScreenshotForOutput {
            destination: destination.to_string_lossy().into_owned(),
            output_name: out.to_string(),
        }
    } else {
        IpcMessage::CaptureScreenshot {
            destination: destination.to_string_lossy().into_owned(),
        }
    };
    send_ipc_message(&message).context("No se pudo enviar la solicitud al compositor Malus")?;

    let started = std::time::Instant::now();
    info!("Solicitud enviada al compositor; esperando el fotograma capturado...");
    let error_path = destination.with_extension("error");
    let deadline = started + CAPTURE_TIMEOUT;
    while std::time::Instant::now() < deadline {
        if destination.is_file() {
            info!(
                "Fotograma recibido del compositor en {} ms",
                started.elapsed().as_millis()
            );
            return Ok(destination);
        }
        if let Ok(error) = fs::read_to_string(&error_path) {
            let _ = fs::remove_file(&error_path);
            anyhow::bail!("El compositor no pudo capturar la pantalla: {error}");
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    anyhow::bail!(
        "El compositor no respondió a la solicitud de captura en {} segundos. \
         Recompila y reinicia el compositor Malus para habilitar la captura IPC",
        CAPTURE_TIMEOUT.as_secs()
    );
}

#[derive(Clone, Copy)]
struct SelectionRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    surface_width: f64,
    surface_height: f64,
}

struct AreaSelection {
    rect: SelectionRect,
}

fn select_area() -> Result<AreaSelection> {
    gtk4::init().context(
        "No se pudo inicializar GTK para seleccionar el área; verifica que haya una sesión gráfica activa",
    )?;
    let display = gtk4::gdk::Display::default()
        .context("No se pudo acceder a la pantalla para seleccionar el área")?;
    let monitors = display.monitors();
    let monitor = monitors
        .item(0)
        .and_then(|monitor| monitor.downcast::<gtk4::gdk::Monitor>().ok())
        .context("No se encontró una pantalla para seleccionar el área")?;
    let selected = Rc::new(RefCell::new(None));

    let provider = CssProvider::new();
    provider.load_from_string(include_str!("styles/selector.css"));
    gtk4::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let window = gtk4::Window::builder()
        .title(t("screenshot.selector_window_title"))
        .decorated(false)
        .css_classes(["malus-screenshot-selector"])
        .build();

    let main_loop = glib::MainLoop::new(None, false);

    let state = Rc::new(RefCell::new(None::<(f64, f64, f64, f64)>));
    let drawing_area = DrawingArea::new();
    drawing_area.set_hexpand(true);
    drawing_area.set_vexpand(true);
    drawing_area.set_draw_func({
        let state = state.clone();
        move |_, context, _, _| {
            context.set_source_rgba(0.0, 0.0, 0.0, 0.42);
            let _ = context.paint();
            if let Some((start_x, start_y, end_x, end_y)) = *state.borrow() {
                let x = start_x.min(end_x);
                let y = start_y.min(end_y);
                let rect_width = (start_x - end_x).abs();
                let rect_height = (start_y - end_y).abs();
                context.set_operator(gtk4::cairo::Operator::Clear);
                context.rectangle(x, y, rect_width, rect_height);
                let _ = context.fill();
                context.set_operator(gtk4::cairo::Operator::Over);
                context.set_source_rgba(1.0, 1.0, 1.0, 0.95);
                context.set_line_width(2.0);
                context.rectangle(x, y, rect_width, rect_height);
                let _ = context.stroke();
            }
        }
    });

    let overlay = Overlay::new();
    overlay.set_child(Some(&drawing_area));
    let hint = Label::new(Some(t("screenshot.selector_hint")));
    hint.set_halign(Align::Center);
    hint.set_valign(Align::Start);
    hint.set_margin_top(28);
    hint.set_can_target(false);
    hint.add_css_class("screenshot-selector-hint");
    overlay.add_overlay(&hint);
    window.set_child(Some(&overlay));

    let drag = GestureDrag::new();
    let state_begin = state.clone();
    drag.connect_drag_begin(move |_, x, y| {
        *state_begin.borrow_mut() = Some((x, y, x, y));
    });
    let state_update = state.clone();
    let area_update = drawing_area.clone();
    drag.connect_drag_update(move |_, offset_x, offset_y| {
        let current = *state_update.borrow();
        if let Some((start_x, start_y, _, _)) = current {
            *state_update.borrow_mut() =
                Some((start_x, start_y, start_x + offset_x, start_y + offset_y));
            area_update.queue_draw();
        }
    });
    let state_end = state.clone();
    let area_end = drawing_area.clone();
    let selected_end = selected.clone();
    let window_end = window.clone();
    let loop_drag = main_loop.clone();
    drag.connect_drag_end(move |_, offset_x, offset_y| {
        let current = *state_end.borrow();
        let Some((start_x, start_y, _, _)) = current else {
            return;
        };
        let end_x = start_x + offset_x;
        let end_y = start_y + offset_y;
        let surface_width = area_end.width().max(0) as f64;
        let surface_height = area_end.height().max(0) as f64;
        let x = start_x.min(end_x).clamp(0.0, surface_width);
        let y = start_y.min(end_y).clamp(0.0, surface_height);
        let right = start_x.max(end_x).clamp(0.0, surface_width);
        let bottom = start_y.max(end_y).clamp(0.0, surface_height);
        if right > x && bottom > y {
            *selected_end.borrow_mut() = Some(AreaSelection {
                rect: SelectionRect {
                    x,
                    y,
                    width: right - x,
                    height: bottom - y,
                    surface_width,
                    surface_height,
                },
            });
            window_end.close();
            loop_drag.quit();
        }
    });
    drawing_area.add_controller(drag);

    let keys = EventControllerKey::new();
    let window_escape = window.clone();
    let loop_escape = main_loop.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk4::gdk::Key::Escape {
            window_escape.close();
            loop_escape.quit();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);

    let loop_destroy = main_loop.clone();
    window.connect_destroy(move |_| {
        loop_destroy.quit();
    });

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-screenshot-selector");
        window.set_monitor(&monitor);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
    } else {
        window.fullscreen();
    }
    window.present();

    main_loop.run();

    let selection = selected
        .borrow_mut()
        .take()
        .context("Se canceló la selección del área de captura")?;
    // Let the selector unmap before the compositor captures the next frame.
    std::thread::sleep(Duration::from_millis(100));
    Ok(selection)
}

fn crop_capture(source: &std::path::Path, selection: &AreaSelection) -> Result<PathBuf> {
    let file = File::open(source)
        .with_context(|| format!("No se pudo abrir la captura temporal {}", source.display()))?;
    let decoder = png::Decoder::new(file);
    let mut reader = decoder
        .read_info()
        .context("No se pudo leer la captura PNG")?;
    let mut input = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut input)
        .context("No se pudo decodificar la captura PNG")?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        anyhow::bail!("El formato de la captura PNG no es RGBA de 8 bits");
    }
    let expected_len = (info.width as usize)
        .checked_mul(info.height as usize)
        .and_then(|pixel_count| pixel_count.checked_mul(4))
        .context("La resolución de pantalla excede el tamaño permitido")?;
    if info.buffer_size() != expected_len {
        anyhow::bail!("La captura PNG tiene un tamaño de píxeles inesperado");
    }

    let (left, top, right, bottom) = pixel_bounds(selection.rect, info.width, info.height)?;
    let crop_width = right - left;
    let crop_height = bottom - top;
    let row_bytes = crop_width as usize * 4;
    let mut pixels = Vec::with_capacity(row_bytes * crop_height as usize);
    for row in top..bottom {
        let start = (row as usize * info.width as usize + left as usize) * 4;
        pixels.extend_from_slice(&input[start..start + row_bytes]);
    }

    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .context("El nombre de la captura temporal no es válido")?;
    let destination = source.with_file_name(format!("{stem}-area.png"));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)
        .with_context(|| format!("No se pudo crear {}", destination.display()))?;
    let write_result = (|| -> Result<()> {
        let mut encoder = png::Encoder::new(file, crop_width, crop_height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .context("No se pudo iniciar la escritura de la captura recortada")?;
        writer
            .write_image_data(&pixels)
            .context("No se pudo escribir la captura recortada")?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&destination);
        return Err(error);
    }
    Ok(destination)
}

fn pixel_bounds(
    rect: SelectionRect,
    image_width: u32,
    image_height: u32,
) -> Result<(u32, u32, u32, u32)> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.surface_width <= 0.0
        || rect.surface_height <= 0.0
        || image_width == 0
        || image_height == 0
    {
        anyhow::bail!("La selección del área de captura no tiene dimensiones válidas");
    }
    let scale_x = image_width as f64 / rect.surface_width;
    let scale_y = image_height as f64 / rect.surface_height;
    let left = (rect.x * scale_x).floor().clamp(0.0, image_width as f64) as u32;
    let top = (rect.y * scale_y).floor().clamp(0.0, image_height as f64) as u32;
    let right = ((rect.x + rect.width) * scale_x)
        .ceil()
        .clamp(0.0, image_width as f64) as u32;
    let bottom = ((rect.y + rect.height) * scale_y)
        .ceil()
        .clamp(0.0, image_height as f64) as u32;
    if right <= left || bottom <= top {
        anyhow::bail!("La selección del área de captura está vacía");
    }
    Ok((left, top, right, bottom))
}

#[cfg(test)]
mod tests {
    use super::{
        crop_capture, format_ocr_preview, pixel_bounds, select_ocr_language_from_list,
        AreaSelection, SelectionRect,
    };
    use std::fs::{self, File, OpenOptions};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_png_path(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "malus-screenshot-{label}-{}-{nonce}.png",
            std::process::id()
        ))
    }

    #[test]
    fn pixel_bounds_scales_selection_to_capture_resolution() {
        let selection = SelectionRect {
            x: 10.0,
            y: 20.0,
            width: 30.0,
            height: 40.0,
            surface_width: 100.0,
            surface_height: 100.0,
        };

        assert_eq!(
            pixel_bounds(selection, 200, 300).unwrap(),
            (20, 60, 80, 180)
        );
    }

    #[test]
    fn pixel_bounds_rejects_empty_selection() {
        let selection = SelectionRect {
            x: 10.0,
            y: 20.0,
            width: 0.0,
            height: 40.0,
            surface_width: 100.0,
            surface_height: 100.0,
        };

        assert!(pixel_bounds(selection, 200, 300).is_err());
    }

    #[test]
    fn ocr_language_selection_prefers_spanish_plus_english() {
        assert_eq!(
            select_ocr_language_from_list("List of available languages in /usr/share/tessdata:\neng\nosd\nspa\n"),
            Some("spa+eng".to_string())
        );
        assert_eq!(
            select_ocr_language_from_list("List of available languages:\neng\n"),
            Some("eng".to_string())
        );
        assert_eq!(
            select_ocr_language_from_list("List of available languages:\nspa\n"),
            Some("spa".to_string())
        );
        assert_eq!(select_ocr_language_from_list(""), None);
    }

    #[test]
    fn ocr_preview_normalizes_whitespace_and_truncates() {
        assert_eq!(
            format_ocr_preview("  Hola\n   Malus   DE  ", 40),
            "Hola Malus DE"
        );
        assert_eq!(format_ocr_preview("abcdefghij", 5), "abcde…");
    }

    #[test]
    fn crop_capture_encodes_only_selected_pixels() {
        let source = temporary_png_path("source");
        let mut encoder = png::Encoder::new(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&source)
                .unwrap(),
            2,
            2,
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255])
            .unwrap();

        let selection = AreaSelection {
            rect: SelectionRect {
                x: 1.0,
                y: 1.0,
                width: 1.0,
                height: 1.0,
                surface_width: 2.0,
                surface_height: 2.0,
            },
        };
        let cropped = crop_capture(&source, &selection).unwrap();
        let mut reader = png::Decoder::new(File::open(&cropped).unwrap())
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).unwrap();

        assert_eq!((info.width, info.height), (1, 1));
        assert_eq!(&pixels[..info.buffer_size()], &[10, 11, 12, 255]);

        fs::remove_file(cropped).unwrap();
        fs::remove_file(source).unwrap();
    }

    #[test]
    fn toolbar_css_matches_44px_height_concentric_accent_button_and_5s_thumbnail() {
        let css = crate::toolbar::TOOLBAR_CSS;
        assert!(css.contains("border-radius: 22px;"));
        assert!(css.contains("border-radius: 16px;"));
        assert!(css.contains("min-height: 32px;"));
        assert!(css.contains("background-color: @accent_bg_color;"));
        assert_eq!(crate::preview_ui::THUMBNAIL_DISPLAY_SECS, 5);
        assert!(super::parse_crop_arg("10,20,300,200,1920,1080").is_some());
    }
}

fn save_capture(source: PathBuf, destination_dir: &std::path::Path) -> Result<PathBuf> {
    fs::create_dir_all(destination_dir)
        .with_context(|| format!("No se pudo crear {}", destination_dir.display()))?;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("El reloj del sistema está antes de UNIX_EPOCH")?
        .as_secs();
    let stem = format!("{}-{timestamp}", t("screenshot.filename_screenshot_prefix"));
    for index in 0..=u32::MAX {
        let name = if index == 0 {
            format!("{stem}.png")
        } else {
            format!("{stem}-{index}.png")
        };
        let destination = destination_dir.join(name);
        let mut target = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
        {
            Ok(target) => target,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("No se pudo crear {}", destination.display()));
            }
        };
        let mut input = fs::File::open(&source).with_context(|| {
            format!("No se pudo abrir la captura temporal {}", source.display())
        })?;
        if let Err(error) = std::io::copy(&mut input, &mut target).and_then(|_| target.flush()) {
            let _ = fs::remove_file(&destination);
            return Err(error).with_context(|| {
                format!("No se pudo guardar la captura en {}", destination.display())
            });
        }
        return Ok(destination);
    }
    anyhow::bail!("No se encontró un nombre libre para guardar la captura")
}

fn screenshots_directory() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let pictures_dir = std::env::var_os("XDG_PICTURES_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| read_xdg_pictures_dir(&config_dir.join("user-dirs.dirs"), &home))
        .unwrap_or_else(|| home.join(t("screenshot.dir_pictures")));
    pictures_dir.join(t("screenshot.dir_screenshots"))
}

fn read_xdg_pictures_dir(path: &std::path::Path, home: &std::path::Path) -> Option<PathBuf> {
    let contents = fs::read_to_string(path).ok()?;
    let value = contents
        .lines()
        .find_map(|line| line.strip_prefix("XDG_PICTURES_DIR=\""))?
        .strip_suffix('"')?;

    let resolved = value
        .strip_prefix("$HOME")
        .map(|suffix| home.join(suffix.strip_prefix('/').unwrap_or(suffix)))
        .unwrap_or_else(|| PathBuf::from(value));
    resolved.is_absolute().then_some(resolved)
}

fn remove_temporary_capture(path: &std::path::Path) {
    if let Err(error) = fs::remove_file(path) {
        tracing::warn!(
            "No se pudo eliminar el archivo temporal {}: {error}",
            path.display()
        );
    }
}

fn copy_image_to_clipboard(path: &std::path::Path) -> Result<()> {
    let mut source = fs::File::open(path)
        .with_context(|| format!("No se pudo abrir la captura {}", path.display()))?;
    let mut child = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .spawn()
        .context("No se pudo iniciar wl-copy; instala wl-clipboard para copiar capturas")?;
    let Some(mut stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!("wl-copy no abrió la entrada de datos");
    };
    let write_result = std::io::copy(&mut source, &mut stdin).and_then(|_| stdin.flush());
    drop(stdin);
    if let Err(error) = write_result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("No se pudo transferir la captura a wl-copy");
    }
    let status = child.wait().context("No se pudo esperar a wl-copy")?;
    if !status.success() {
        anyhow::bail!("wl-copy terminó con error: {status}");
    }
    Ok(())
}

fn show_capture_ui(mode: CaptureMode, capture_path: Option<PathBuf>, _clipboard_status: String) {
    let is_video = mode == CaptureMode::Record
        || capture_path.as_ref().is_some_and(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e == "webm" || e == "mp4" || e == "mkv")
        });
    let kind = if is_video {
        preview_ui::PreviewKind::Video
    } else {
        preview_ui::PreviewKind::Image
    };
    preview_ui::show_capture_preview_flow(kind, capture_path, !is_video, copy_image_to_clipboard);
}

//! Visor nativo GTK4 de **Continuidad Espacial** (ADR 0025):
//! - `--mode display`: muestra una Pantalla Externa Virtual (estilo Sidecar) a pantalla completa
//!   con barra flotante discreta de desconexión y retorno completo de ratón, rueda y teclado.
//! - `--mode window`: muestra una Ventana Remota Individual flotante redimensionable que
//!   sincroniza título, tamaño e input con la ventana original en el equipo emisor.

use clap::Parser;
use gdk_pixbuf::prelude::*;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, ContentFit, CssProvider,
    EventControllerKey, EventControllerMotion, EventControllerScroll, EventControllerScrollFlags,
    GestureClick, Label, Orientation, Overlay, Picture, Revealer, RevealerTransitionType,
};
use malus_de_common::logging::init_logging;
use malus_de_common::spatial::{
    connect_verified_spatial_socket, read_spatial_packet, write_spatial_packet, SpatialPacket,
    VideoCodec,
};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[derive(Parser, Debug, Clone)]
#[command(name = "malus-de-spatial-viewer")]
#[command(about = "Visor nativo de Pantalla Externa Virtual y Ventana Remota Individual (Malus DE)")]
struct Args {
    /// Modo de operación: `display` (pantalla completa) o `window` (ventana independiente)
    #[arg(long, default_value = "display")]
    mode: String,

    /// Ruta del socket Unix privado (`0600`) abierto por `malus-de-link`
    #[arg(long)]
    socket: PathBuf,

    /// Identificador de la sesión espacial
    #[arg(long, default_value = "spatial")]
    session_id: String,

    /// Título inicial de la ventana
    #[arg(long, default_value = "Malus DE Graft")]
    title: String,

    /// Ancho lógico inicial
    #[arg(long, default_value_t = 1280)]
    width: u32,

    /// Alto lógico inicial
    #[arg(long, default_value_t = 720)]
    height: u32,
}

enum UiIncoming {
    Frame {
        width: u32,
        height: u32,
        texture: gdk::Texture,
    },
    Meta {
        title: String,
    },
    Closed(String),
}

fn decode_frame_to_texture(
    width: u32,
    height: u32,
    stride: u32,
    codec: VideoCodec,
    payload: &[u8],
) -> Option<gdk::Texture> {
    let pixbuf = match codec {
        VideoCodec::Jpeg => {
            let loader = gdk_pixbuf::PixbufLoader::with_type("jpeg").ok()?;
            loader.write(payload).ok()?;
            loader.close().ok()?;
            loader.pixbuf()?
        }
        VideoCodec::RawRgba => {
            let expected = (stride as usize).checked_mul(height as usize)?;
            if payload.len() < expected || width == 0 || height == 0 {
                return None;
            }
            let bytes = glib::Bytes::from(payload);
            gdk_pixbuf::Pixbuf::from_bytes(
                &bytes,
                gdk_pixbuf::Colorspace::Rgb,
                true,
                8,
                width as i32,
                height as i32,
                stride as i32,
            )
        }
    };
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

fn gtk_button_to_evdev(btn: u32) -> u32 {
    match btn {
        1 => 0x110, // BTN_LEFT
        2 => 0x112, // BTN_MIDDLE
        3 => 0x111, // BTN_RIGHT
        8 => 0x113, // BTN_SIDE
        9 => 0x114, // BTN_EXTRA
        other => 0x110 + other.saturating_sub(1),
    }
}

/// Convierte coordenadas `(wx, wy)` del widget `Picture` (con `ContentFit::Contain`) a
/// coordenadas lógicas del frame remoto `(0..frame_w, 0..frame_h)`.
fn map_widget_to_frame(
    wx: f64,
    wy: f64,
    widget_w: f64,
    widget_h: f64,
    frame_w: f64,
    frame_h: f64,
) -> (f64, f64) {
    if widget_w <= 1.0 || widget_h <= 1.0 || frame_w <= 1.0 || frame_h <= 1.0 {
        return (0.0, 0.0);
    }
    let scale = (widget_w / frame_w).min(widget_h / frame_h);
    let rendered_w = frame_w * scale;
    let rendered_h = frame_h * scale;
    let off_x = (widget_w - rendered_w) * 0.5;
    let off_y = (widget_h - rendered_h) * 0.5;
    let fx = ((wx - off_x) / scale).clamp(0.0, frame_w - 1.0);
    let fy = ((wy - off_y) / scale).clamp(0.0, frame_h - 1.0);
    (fx, fy)
}

fn load_viewer_css() {
    let provider = CssProvider::new();
    provider.load_from_string(
        "window.spatial-display-window { background-color: #0b0d12; }
         .spatial-hud {
             background-color: rgba(18, 20, 26, 0.82);
             color: #f4f6fa;
             border-radius: 999px;
             border: 1px solid rgba(255, 255, 255, 0.16);
             padding: 6px 14px;
             box-shadow: 0 6px 20px rgba(0, 0, 0, 0.45);
         }
         .spatial-hud-btn {
             background-color: rgba(255, 69, 58, 0.86);
             color: #ffffff;
             border-radius: 999px;
             padding: 4px 12px;
             font-weight: 600;
         }
         .spatial-hud-btn:hover {
             background-color: rgba(255, 85, 74, 0.96);
         }
         .spatial-waiting {
             color: rgba(255, 255, 255, 0.72);
             font-size: 14px;
         }",
    );
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn main() {
    init_logging("malus_de_spatial_viewer");
    let args = Args::parse();
    let is_display_mode = args.mode.eq_ignore_ascii_case("display");

    let app = Application::builder()
        .application_id(if is_display_mode {
            "dev.malus.SpatialDisplay"
        } else {
            "dev.malus.SpatialWindow"
        })
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let args_activate = args.clone();
    app.connect_activate(move |app| {
        load_viewer_css();
        let stream = match connect_verified_spatial_socket(&args_activate.socket) {
            Ok(s) => s,
            Err(err) => {
                warn!("No se pudo conectar al socket espacial {:?}: {}", args_activate.socket, err);
                app.quit();
                return;
            }
        };
        let Ok(mut read_stream) = stream.try_clone() else {
            app.quit();
            return;
        };
        let mut write_stream = stream;

        let (in_tx, in_rx) = async_channel::bounded::<UiIncoming>(2);
        let (out_tx, out_rx) = async_channel::bounded::<SpatialPacket>(256);

        // Hilo escritor: envía eventos de input, resize, Pong y CloseSession al socket.
        std::thread::spawn(move || {
            while let Ok(pkt) = out_rx.recv_blocking() {
                if write_spatial_packet(&mut write_stream, &pkt).is_err() {
                    break;
                }
            }
        });

        // Hilo lector: decodifica frames de vídeo y reenvía metadatos/cierre al hilo GTK.
        let out_tx_pong = out_tx.clone();
        std::thread::spawn(move || {
            loop {
                match read_spatial_packet(&mut read_stream) {
                    Ok(SpatialPacket::VideoFrame {
                        width,
                        height,
                        stride,
                        codec,
                        payload,
                        ..
                    }) => {
                        if let Some(texture) =
                            decode_frame_to_texture(width, height, stride, codec, &payload)
                        {
                            // Descartar frame antiguo si la interfaz aún está pintando para latencia mínima.
                            let _ = in_tx.try_send(UiIncoming::Frame {
                                width,
                                height,
                                texture,
                            });
                        }
                    }
                    Ok(SpatialPacket::WindowMeta { title, .. }) => {
                        let _ = in_tx.send_blocking(UiIncoming::Meta { title });
                    }
                    Ok(SpatialPacket::Ping { seq }) => {
                        let _ = out_tx_pong.try_send(SpatialPacket::Pong { seq });
                    }
                    Ok(SpatialPacket::CloseSession { reason, .. }) => {
                        let _ = in_tx.send_blocking(UiIncoming::Closed(reason));
                        break;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        let _ = in_tx.send_blocking(UiIncoming::Closed(err.to_string()));
                        break;
                    }
                }
            }
        });

        let window = ApplicationWindow::builder()
            .application(app)
            .title(&args_activate.title)
            .default_width(args_activate.width.clamp(360, 3840) as i32)
            .default_height(args_activate.height.clamp(240, 2160) as i32)
            .build();
        if is_display_mode {
            window.add_css_class("spatial-display-window");
        }

        let overlay = Overlay::new();
        let picture = Picture::builder()
            .content_fit(ContentFit::Contain)
            .can_shrink(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        overlay.set_child(Some(&picture));

        let waiting_lbl = Label::builder()
            .label("Conectando con el equipo remoto…")
            .css_classes(["spatial-waiting"])
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        overlay.add_overlay(&waiting_lbl);

        // Barra flotante discreta en modo Pantalla Externa Virtual.
        let hud_revealer = if is_display_mode {
            let hud = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["spatial-hud"])
                .margin_top(14)
                .build();
            hud.append(
                &Label::builder()
                    .label(&format!("{} · Ctrl+Alt+Esc para salir", args_activate.title))
                    .build(),
            );
            let close_btn = Button::builder()
                .label("Desconectar")
                .css_classes(["spatial-hud-btn"])
                .build();
            let out_close = out_tx.clone();
            let sid_close = args_activate.session_id.clone();
            let win_close = window.clone();
            close_btn.connect_clicked(move |_| {
                let _ = out_close.try_send(SpatialPacket::CloseSession {
                    session_id: sid_close.clone(),
                    reason: "user_disconnect".to_string(),
                });
                win_close.close();
            });
            hud.append(&close_btn);

            let rev = Revealer::builder()
                .transition_type(RevealerTransitionType::SlideDown)
                .transition_duration(180)
                .reveal_child(true)
                .halign(Align::Center)
                .valign(Align::Start)
                .child(&hud)
                .build();
            overlay.add_overlay(&rev);
            // Ocultar la barra tras 3 s; reaparece cuando el puntero sube al borde superior.
            let rev_hide = rev.clone();
            glib::timeout_add_local_once(Duration::from_secs(3), move || {
                rev_hide.set_reveal_child(false);
            });
            Some(rev)
        } else {
            None
        };

        let frame_w = Rc::new(Cell::new(args_activate.width.max(1) as f64));
        let frame_h = Rc::new(Cell::new(args_activate.height.max(1) as f64));
        let last_motion_sent = Rc::new(Cell::new(Instant::now() - Duration::from_secs(1)));

        // Movimiento de puntero -> PointerMotion absoluto en coordenadas del frame remoto.
        {
            let motion = EventControllerMotion::new();
            let pic_c = picture.clone();
            let fw = frame_w.clone();
            let fh = frame_h.clone();
            let out_m = out_tx.clone();
            let sid = args_activate.session_id.clone();
            let hud_rev = hud_revealer.clone();
            let last_sent = last_motion_sent.clone();
            motion.connect_motion(move |_, x, y| {
                if let Some(ref rev) = hud_rev {
                    rev.set_reveal_child(y < 48.0);
                }
                if last_sent.get().elapsed() < Duration::from_millis(8) {
                    return;
                }
                last_sent.set(Instant::now());
                let (fx, fy) = map_widget_to_frame(
                    x,
                    y,
                    f64::from(pic_c.width()),
                    f64::from(pic_c.height()),
                    fw.get(),
                    fh.get(),
                );
                let _ = out_m.try_send(SpatialPacket::PointerMotion {
                    dx: 0.0,
                    dy: 0.0,
                    abs_x: fx,
                    abs_y: fy,
                    is_absolute: true,
                    session_id: sid.clone(),
                });
            });
            picture.add_controller(motion);
        }

        // Botones de ratón (izquierdo, derecho, central y laterales).
        {
            let click = GestureClick::new();
            click.set_button(0);
            let pic_p = picture.clone();
            let fw_p = frame_w.clone();
            let fh_p = frame_h.clone();
            let out_p = out_tx.clone();
            let sid_p = args_activate.session_id.clone();
            click.connect_pressed(move |g, _, x, y| {
                let (fx, fy) = map_widget_to_frame(
                    x,
                    y,
                    f64::from(pic_p.width()),
                    f64::from(pic_p.height()),
                    fw_p.get(),
                    fh_p.get(),
                );
                let _ = out_p.try_send(SpatialPacket::PointerMotion {
                    dx: 0.0,
                    dy: 0.0,
                    abs_x: fx,
                    abs_y: fy,
                    is_absolute: true,
                    session_id: sid_p.clone(),
                });
                let _ = out_p.try_send(SpatialPacket::PointerButton {
                    button: gtk_button_to_evdev(g.current_button()),
                    pressed: true,
                    session_id: sid_p.clone(),
                });
            });
            let out_r = out_tx.clone();
            let sid_r = args_activate.session_id.clone();
            click.connect_released(move |g, _, _, _| {
                let _ = out_r.try_send(SpatialPacket::PointerButton {
                    button: gtk_button_to_evdev(g.current_button()),
                    pressed: false,
                    session_id: sid_r.clone(),
                });
            });
            picture.add_controller(click);
        }

        // Rueda / scroll.
        {
            let scroll = EventControllerScroll::new(
                EventControllerScrollFlags::BOTH_AXES | EventControllerScrollFlags::DISCRETE,
            );
            let out_s = out_tx.clone();
            let sid_s = args_activate.session_id.clone();
            scroll.connect_scroll(move |_, dx, dy| {
                let _ = out_s.try_send(SpatialPacket::PointerAxis {
                    dx: dx * 15.0,
                    dy: dy * 15.0,
                    discrete_x: dx.round() as i32,
                    discrete_y: dy.round() as i32,
                    session_id: sid_s.clone(),
                });
                glib::Propagation::Stop
            });
            picture.add_controller(scroll);
        }

        // Teclado + atajo local de escape `Ctrl+Alt+Esc`.
        {
            let keys = EventControllerKey::new();
            let out_kp = out_tx.clone();
            let sid_kp = args_activate.session_id.clone();
            let win_kp = window.clone();
            keys.connect_key_pressed(move |_, keyval, keycode, mods| {
                if is_display_mode
                    && keyval == gdk::Key::Escape
                    && mods.contains(gdk::ModifierType::CONTROL_MASK)
                    && mods.contains(gdk::ModifierType::ALT_MASK)
                {
                    let _ = out_kp.try_send(SpatialPacket::CloseSession {
                        session_id: sid_kp.clone(),
                        reason: "escape_shortcut".to_string(),
                    });
                    win_kp.close();
                    return glib::Propagation::Stop;
                }
                let _ = out_kp.try_send(SpatialPacket::KeyEvent {
                    keycode,
                    pressed: true,
                    is_evdev: false,
                    session_id: sid_kp.clone(),
                });
                glib::Propagation::Stop
            });
            let out_kr = out_tx.clone();
            let sid_kr = args_activate.session_id.clone();
            keys.connect_key_released(move |_, _, keycode, _| {
                let _ = out_kr.try_send(SpatialPacket::KeyEvent {
                    keycode,
                    pressed: false,
                    is_evdev: false,
                    session_id: sid_kr.clone(),
                });
            });
            window.add_controller(keys);
        }

        // En modo Ventana Remota Individual: enviar ResizeRequest al redimensionar la ventana.
        if !is_display_mode {
            let last_sent_size = Rc::new(Cell::new((args_activate.width, args_activate.height)));
            let out_rs = out_tx.clone();
            let sid_rs = args_activate.session_id.clone();
            let win_weak = window.downgrade();
            glib::timeout_add_local(Duration::from_millis(180), move || {
                let Some(win) = win_weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let w = win.width().max(0) as u32;
                let h = win.height().max(0) as u32;
                if w >= 320 && h >= 240 && (w, h) != last_sent_size.get() {
                    last_sent_size.set((w, h));
                    let _ = out_rs.try_send(SpatialPacket::ResizeRequest {
                        session_id: sid_rs.clone(),
                        width: w,
                        height: h,
                        scale: f64::from(win.scale_factor()).clamp(1.0, 4.0),
                    });
                }
                glib::ControlFlow::Continue
            });
        }

        // Cierre limpio de ventana -> notificar CloseSession al equipo emisor.
        {
            let out_cl = out_tx.clone();
            let sid_cl = args_activate.session_id.clone();
            window.connect_close_request(move |_| {
                let _ = out_cl.try_send(SpatialPacket::CloseSession {
                    session_id: sid_cl.clone(),
                    reason: "window_closed".to_string(),
                });
                glib::Propagation::Proceed
            });
        }

        // Bucle reactivo en GTK4 que pinta cada frame recibido.
        {
            let pic = picture.clone();
            let wait_lbl = waiting_lbl.clone();
            let fw = frame_w.clone();
            let fh = frame_h.clone();
            let win = window.clone();
            glib::spawn_future_local(async move {
                while let Ok(msg) = in_rx.recv().await {
                    match msg {
                        UiIncoming::Frame {
                            width,
                            height,
                            texture,
                        } => {
                            fw.set(f64::from(width));
                            fh.set(f64::from(height));
                            pic.set_paintable(Some(&texture));
                            if wait_lbl.is_visible() {
                                wait_lbl.set_visible(false);
                            }
                        }
                        UiIncoming::Meta { title } => {
                            if !title.trim().is_empty() {
                                win.set_title(Some(&title));
                            }
                        }
                        UiIncoming::Closed(reason) => {
                            info!("Sesión espacial finalizada: {}", reason);
                            win.close();
                            break;
                        }
                    }
                }
            });
        }

        window.set_child(Some(&overlay));
        window.present();
        if is_display_mode {
            window.fullscreen();
        }
    });

    app.run_with_args::<&str>(&[]);
}

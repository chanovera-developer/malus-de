//! Diálogo bajo demanda del agente de autenticación de polkit de Malus DE.
//!
//! Lo lanza el demonio headless `malus-de-polkit-agent` únicamente cuando llega una petición
//! real de polkit. Recibe el `AuthRequest` en JSON por `stdin` (nunca en argumentos CLI, para
//! no exponer la `cookie` en `/proc/<pid>/cmdline`), gestiona biometría/contraseña con
//! `polkit-agent-helper-1` y sale con código `0` si la autenticación tuvo éxito o `1` si se
//! cancela o cierra la tubería `stdin`.

mod describe;
mod helper;
mod squircle;

use std::cell::RefCell;
use std::io::{self, BufRead};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, Image, Label, Orientation, Overlay, PasswordEntry};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use helper::{HelperEvent, HelperSession};
use malus_de_biometrics as biometrics;
use malus_de_common::i18n::t;
use serde::{Deserialize, Serialize};

const SHAKE_ROOM: i32 = 14;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Identity {
    uid: u32,
    username: String,
    full_name: String,
    home: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AuthRequest {
    message: String,
    cookie: String,
    identities: Vec<Identity>,
    #[serde(default)]
    action_id: String,
    /// Orden que `pkexec` ejecutará, con sus argumentos; vacía si la petición no es suya.
    #[serde(default)]
    command: Vec<String>,
    /// Programa de Malus que lo pide, si es uno.
    #[serde(default)]
    requester: Option<String>,
}

fn find_identity<'a>(identities: &'a [Identity], typed: &str) -> Option<&'a Identity> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    identities.iter().find(|id| {
        id.username.eq_ignore_ascii_case(typed)
            || (!id.full_name.is_empty() && id.full_name.to_lowercase() == typed.to_lowercase())
    })
}

fn display_name(id: &Identity) -> String {
    if id.full_name.is_empty() {
        id.username.clone()
    } else {
        id.full_name.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Biometric,
    Password,
}

struct Ui {
    window: gtk4::Window,
    card: Overlay,
    icon: Image,
    subtitle: Label,
    bio_box: GtkBox,
    pw_box: GtkBox,
    user_entry: Entry,
    pw_entry: PasswordEntry,
    confirm: Button,
}

struct Active {
    request: AuthRequest,
    identity: Identity,
    ui: Ui,
    mode: Mode,
    /// PAM pregunta por la huella: para que pida la contraseña hay que tener el lector reservado.
    asks_finger: bool,
    helper: Option<HelperSession>,
    awaiting_answer: bool,
    queued_password: Option<String>,
    held: Option<biometrics::Held>,
}

impl Drop for Active {
    fn drop(&mut self) {
        if let Some(ref mut pw) = self.queued_password {
            malus_de_common::pam_auth::zeroize_string(pw);
        }
    }
}

#[derive(Default)]
struct Controller {
    app: Option<gtk4::Application>,
    active: Option<Active>,
    generation: u64,
    helper_tx: Option<async_channel::Sender<(u64, HelperEvent)>>,
    succeeded: bool,
    finished: bool,
}

thread_local! {
    static CTRL: RefCell<Controller> = RefCell::new(Controller::default());
}

fn with_ctrl<R>(f: impl FnOnce(&mut Controller) -> R) -> R {
    CTRL.with(|c| f(&mut c.borrow_mut()))
}

fn main() {
    malus_de_common::logging::init_logging("malus_de_polkit_dialog");
    let _ = malus_de_common::i18n::init();

    // Leer exactamente una línea JSON con el AuthRequest desde stdin antes de iniciar GTK.
    let mut line = String::new();
    let mut reader = io::BufReader::new(io::stdin());
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        std::process::exit(1);
    }
    let request: AuthRequest = match serde_json::from_str(line.trim()) {
        Ok(req) => req,
        Err(err) => {
            tracing::error!("🛡️ [PolkitDialog] Petición inválida por stdin: {err}");
            std::process::exit(1);
        }
    };
    malus_de_common::pam_auth::zeroize_string(&mut line);
    if request.identities.is_empty() {
        std::process::exit(1);
    }

    let (cancel_tx, cancel_rx) = async_channel::bounded::<()>(1);
    let cancelled_early = Arc::new(AtomicBool::new(false));
    {
        let cancelled_early = cancelled_early.clone();
        std::thread::spawn(move || {
            // Si el demonio padre cierra stdin (CancelAuthentication o salida), cancelar limpiamente.
            let mut extra = String::new();
            let _ = reader.read_line(&mut extra);
            cancelled_early.store(true, Ordering::SeqCst);
            let _ = cancel_tx.send_blocking(());
        });
    }

    let app = gtk4::Application::builder()
        .application_id("org.malusde.PolkitDialog")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    let req_cell = RefCell::new(Some(request));
    let cancel_rx_cell = RefCell::new(Some(cancel_rx));
    let cancelled_early_act = cancelled_early.clone();

    app.connect_activate(move |app| {
        load_css();
        let (helper_tx, helper_rx) = async_channel::unbounded::<(u64, HelperEvent)>();
        with_ctrl(|c| {
            c.app = Some(app.clone());
            c.helper_tx = Some(helper_tx);
        });

        glib::unix_signal_add_local(libc::SIGTERM, || {
            finish(false);
            glib::ControlFlow::Break
        });

        if let Some(rx) = cancel_rx_cell.borrow_mut().take() {
            glib::spawn_future_local(async move {
                if rx.recv().await.is_ok() {
                    finish(false);
                }
            });
        }
        glib::spawn_future_local(async move {
            while let Ok((generation, ev)) = helper_rx.recv().await {
                on_helper_event(generation, ev);
            }
        });

        let Some(request) = req_cell.borrow_mut().take() else {
            return;
        };
        let identity = request.identities[0].clone();
        let app_clone = app.clone();
        let cancelled_early = cancelled_early_act.clone();
        // Al volver de `activate` aún no hay ventana: sin retenerla, GTK daría la aplicación por
        // terminada y polkit lo entendería como una cancelación.
        let hold = app.hold();
        glib::spawn_future_local(async move {
            let _hold = hold;
            let user = identity.username.clone();
            // La huella la comprueba PAM, dentro del ayudante de polkit: si su pila no la pide, aquí no
            // se ofrece.
            let asks_finger = biometrics::uses_reader(biometrics::POLKIT_SERVICE);
            let offers_finger = asks_finger
                && biometrics::Purpose::Authorize.allowed()
                && biometrics::fingers(&user).await.is_ok_and(|fingers| !fingers.is_empty());
            let parent = gio::spawn_blocking(|| {
                malus_de_common::ipc::IpcClient::query_focused_window().ok().flatten()
            })
            .await
            .ok()
            .flatten();
            if cancelled_early.load(Ordering::SeqCst) || with_ctrl(|c| c.finished) {
                finish(false);
                return;
            }
            let mode = if offers_finger { Mode::Biometric } else { Mode::Password };
            let ui = build_ui(&app_clone, &request, &identity, mode, parent.as_ref());
            ui.window.present();
            if mode == Mode::Password {
                ui.pw_entry.grab_focus();
            }
            with_ctrl(|c| {
                c.active = Some(Active {
                    request,
                    identity,
                    ui,
                    mode,
                    asks_finger,
                    helper: None,
                    awaiting_answer: false,
                    queued_password: None,
                    held: None,
                });
            });
            // Con la huella desactivada en Ajustes, PAM tiene que ir directo a la contraseña.
            if offers_finger { start_helper() } else { restart_for_password() }
        });
    });

    app.run_with_args::<&str>(&[]);
    let ok = with_ctrl(|c| c.succeeded);
    std::process::exit(if ok { 0 } else { 1 });
}

fn load_css() {
    let provider = gtk4::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

fn start_helper() {
    let failed = with_ctrl(|c| {
        c.generation += 1;
        let generation = c.generation;
        let tx = c.helper_tx.clone()?;
        let active = c.active.as_mut()?;
        if let Some(mut old) = active.helper.take() {
            old.stop();
        }
        active.awaiting_answer = false;
        match HelperSession::start(
            &active.identity.username,
            &active.request.cookie,
            generation,
            tx,
        ) {
            Ok(session) => {
                active.helper = Some(session);
                Some(false)
            }
            Err(err) => {
                tracing::error!("🛡️ [Polkit] No se pudo iniciar el ayudante: {err}");
                Some(true)
            }
        }
    });
    if failed == Some(true) {
        finish(false);
    }
}

fn restart_for_password() {
    let need_hold = with_ctrl(|c| {
        c.active
            .as_ref()
            .map(|a| a.asks_finger && a.held.is_none())
    });
    let Some(need_hold) = need_hold else { return };
    if !need_hold {
        start_helper();
        return;
    }
    with_ctrl(|c| {
        c.generation += 1;
        if let Some(active) = c.active.as_mut() {
            if let Some(mut h) = active.helper.take() {
                h.stop();
            }
        }
    });
    glib::spawn_future_local(async move {
        let held = gio::spawn_blocking(biometrics::hold).await.ok().flatten();
        let still_active = with_ctrl(|c| match c.active.as_mut() {
            Some(active) => {
                active.held = held;
                true
            }
            None => false,
        });
        if still_active {
            start_helper();
        }
    });
}

fn on_helper_event(generation: u64, ev: HelperEvent) {
    if with_ctrl(|c| c.generation != generation || c.active.is_none()) {
        return;
    }
    match ev {
        HelperEvent::Prompt { echo: true, .. } => {
            with_ctrl(|c| {
                if let Some(active) = c.active.as_mut() {
                    let user = active.identity.username.clone();
                    if let Some(h) = active.helper.as_mut() {
                        h.respond(&user);
                    }
                }
            });
        }
        HelperEvent::Prompt { echo: false, .. } => {
            let switched = with_ctrl(|c| {
                let active = c.active.as_mut()?;
                let switched = active.mode == Mode::Biometric;
                active.mode = Mode::Password;
                active.awaiting_answer = true;
                if let Some(mut pw) = active.queued_password.take() {
                    active.awaiting_answer = false;
                    if let Some(h) = active.helper.as_mut() {
                        h.respond(&pw);
                    }
                    malus_de_common::pam_auth::zeroize_string(&mut pw);
                }
                Some(switched)
            });
            if switched == Some(true) {
                show_password_view();
            }
        }
        HelperEvent::Error(msg) => {
            tracing::info!("🛡️ [Polkit] PAM: {msg}");
            if with_ctrl(|c| c.active.as_ref().is_some_and(|a| a.mode == Mode::Biometric)) {
                shake();
            }
        }
        HelperEvent::Info(msg) => tracing::debug!("🛡️ [Polkit] PAM: {msg}"),
        HelperEvent::Done(true) => finish(true),
        HelperEvent::Done(false) => {
            with_ctrl(|c| {
                if let Some(active) = c.active.as_mut() {
                    active.mode = Mode::Password;
                    if let Some(mut pw) = active.queued_password.take() {
                        malus_de_common::pam_auth::zeroize_string(&mut pw);
                    }
                    set_inputs_sensitive(&active.ui, true);
                    active.ui.pw_entry.set_text("");
                    active.ui.pw_entry.grab_focus();
                }
            });
            show_password_view();
            shake();
            restart_for_password();
        }
    }
}

fn submit() {
    enum Next {
        Nothing,
        Shake,
        Restart,
    }
    let next = with_ctrl(|c| {
        let Some(active) = c.active.as_mut() else { return Next::Nothing };
        let mut password = active.ui.pw_entry.text().to_string();
        let typed_user = active.ui.user_entry.text().to_string();
        let Some(identity) = find_identity(&active.request.identities, &typed_user).cloned() else {
            malus_de_common::pam_auth::zeroize_string(&mut password);
            return Next::Shake;
        };
        set_inputs_sensitive(&active.ui, false);
        if identity.uid != active.identity.uid {
            active.identity = identity;
            if let Some(mut old) = active.queued_password.replace(password) {
                malus_de_common::pam_auth::zeroize_string(&mut old);
            }
            return Next::Restart;
        }
        if active.awaiting_answer {
            active.awaiting_answer = false;
            if let Some(h) = active.helper.as_mut() {
                h.respond(&password);
            }
            malus_de_common::pam_auth::zeroize_string(&mut password);
        } else if let Some(mut old) = active.queued_password.replace(password) {
            malus_de_common::pam_auth::zeroize_string(&mut old);
        }
        Next::Nothing
    });
    match next {
        Next::Nothing => {}
        Next::Shake => shake(),
        Next::Restart => restart_for_password(),
    }
}

fn finish(success: bool) {
    let (active, app) = with_ctrl(|c| {
        if c.finished {
            return (None, None);
        }
        c.finished = true;
        c.succeeded = success;
        c.generation += 1;
        (c.active.take(), c.app.clone())
    });
    if let Some(mut active) = active {
        if let Some(mut h) = active.helper.take() {
            h.stop();
        }
        drop(active.held.take());
        active.ui.window.destroy();
    }
    if let Some(app) = app {
        app.quit();
    }
}

fn show_password_view() {
    with_ctrl(|c| {
        if let Some(active) = c.active.as_ref() {
            let ui = &active.ui;
            ui.bio_box.set_visible(false);
            ui.pw_box.set_visible(true);
            ui.icon.set_icon_name(Some("system-lock-screen-symbolic"));
            ui.subtitle.set_label(t("polkit_agent.subtitle_password"));
            ui.pw_entry.grab_focus();
        }
    });
}

fn set_inputs_sensitive(ui: &Ui, on: bool) {
    ui.user_entry.set_sensitive(on);
    ui.pw_entry.set_sensitive(on);
    ui.confirm.set_sensitive(on);
}

fn shake() {
    let Some(card) = with_ctrl(|c| c.active.as_ref().map(|a| a.ui.card.clone())) else {
        return;
    };
    let start = std::time::Instant::now();
    glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        let t = start.elapsed().as_secs_f64() / 0.42;
        if t >= 1.0 {
            card.set_margin_start(SHAKE_ROOM);
            card.set_margin_end(SHAKE_ROOM);
            return glib::ControlFlow::Break;
        }
        let offset = ((t * std::f64::consts::PI * 6.0).sin() * 12.0 * (1.0 - t)).round() as i32;
        card.set_margin_start(SHAKE_ROOM + offset);
        card.set_margin_end(SHAKE_ROOM - offset);
        glib::ControlFlow::Continue
    });
}

fn build_ui(
    app: &gtk4::Application,
    request: &AuthRequest,
    identity: &Identity,
    mode: Mode,
    parent: Option<&malus_de_common::ipc::WindowGeometry>,
) -> Ui {
    let dark = malus_de_common::config::is_dark_mode_active();
    let window = gtk4::Window::builder()
        .application(app)
        .title(t("polkit_agent.window_title"))
        .decorated(false)
        .resizable(false)
        .css_classes(["pk-window"])
        .build();
    if dark {
        window.add_css_class("pk-dark");
    }
    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-polkit-agent");
        window.set_keyboard_mode(KeyboardMode::Exclusive);
    }

    // Contenido centrado sobre una hoja squircle como la de los modales de Ajustes.
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .width_request(228)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    let card = Overlay::builder()
        .child(&squircle::card_background(dark))
        .margin_start(SHAKE_ROOM)
        .margin_end(SHAKE_ROOM)
        .margin_top(SHAKE_ROOM)
        .margin_bottom(SHAKE_ROOM)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    card.add_overlay(&content);
    card.set_measure_overlay(&content, true);

    // Foto del administrador en un círculo, con el candado o la huella como insignia.
    let avatar = squircle::avatar(&identity.username, &identity.full_name, &identity.home, 54);
    let icon = Image::builder()
        .icon_name(if mode == Mode::Biometric {
            "auth-fingerprint-symbolic"
        } else {
            "system-lock-screen-symbolic"
        })
        .pixel_size(13)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .build();
    let badge = GtkBox::builder()
        .css_classes(["pk-badge"])
        .width_request(22)
        .height_request(22)
        .halign(Align::End)
        .valign(Align::End)
        .build();
    badge.append(&icon);
    let avatar_box = Overlay::builder()
        .width_request(62)
        .height_request(58)
        .halign(Align::Center)
        .child(&avatar)
        .build();
    avatar.set_halign(Align::Start);
    avatar.set_valign(Align::Start);
    avatar_box.add_overlay(&badge);
    content.append(&avatar_box);

    let prompt = describe::describe(&describe::Facts {
        action_id: &request.action_id,
        message: &request.message,
        command: &request.command,
        requester: request.requester.as_deref(),
    });
    let title = Label::builder()
        .label(&prompt.title)
        .css_classes(["pk-title"])
        .justify(gtk4::Justification::Center)
        .xalign(0.5)
        .wrap(true)
        // Una ruta o un nombre largo no debe ensanchar la hoja.
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .max_width_chars(28)
        .build();
    if let Some(detail) = &prompt.detail {
        title.set_tooltip_text(Some(&describe::detail_label(detail)));
    }
    content.append(&title);
    let subtitle = Label::builder()
        .label(if mode == Mode::Biometric {
            t("polkit_agent.subtitle_biometric")
        } else {
            t("polkit_agent.subtitle_password")
        })
        .css_classes(["pk-subtitle"])
        .justify(gtk4::Justification::Center)
        .xalign(0.5)
        .wrap(true)
        .max_width_chars(28)
        .build();
    content.append(&subtitle);

    let button = |label: &str, primary: bool| {
        let b = Button::builder()
            .label(label)
            .css_classes(["pk-button"])
            .build();
        if primary {
            b.add_css_class("pk-primary");
        }
        let wrap = squircle::squircle_button(&b, primary, dark);
        (b, wrap)
    };

    // Contraseña: usuario, contraseña, «Modificar configuración» y «Cancelar».
    let pw_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["pk-actions"])
        .visible(mode == Mode::Password)
        .build();
    let user_entry = Entry::builder()
        .text(display_name(identity))
        .placeholder_text(t("polkit_agent.username_placeholder"))
        .css_classes(["pk-entry"])
        .build();
    let pw_entry = PasswordEntry::builder()
        .placeholder_text(t("polkit_agent.password_placeholder"))
        .css_classes(["pk-entry"])
        .build();
    let (confirm, confirm_wrap) = button(&prompt.confirm, true);
    let (cancel_pw, cancel_pw_wrap) = button(t("polkit_agent.cancel"), false);
    let fields = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .css_classes(["pk-fields"])
        .build();
    fields.append(&squircle::squircle_entry(&user_entry, dark));
    fields.append(&squircle::squircle_entry(&pw_entry, dark));
    pw_box.append(&fields);
    pw_box.append(&confirm_wrap);
    pw_box.append(&cancel_pw_wrap);
    content.append(&pw_box);

    // Biometría: «Usar contraseña…» y «Cancelar».
    let bio_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["pk-actions"])
        .visible(mode == Mode::Biometric)
        .build();
    let (use_password, use_password_wrap) = button(t("polkit_agent.use_password"), false);
    let (cancel_bio, cancel_bio_wrap) = button(t("polkit_agent.cancel"), false);
    bio_box.append(&use_password_wrap);
    bio_box.append(&cancel_bio_wrap);
    content.append(&bio_box);

    if let Some(geo) = parent.filter(|_| gtk4_layer_shell::is_supported()) {
        // Capa oscura sobre la app y la hoja centrada encima, como los modales anclados.
        let scrim = squircle::parent_scrim();
        let holder = GtkBox::builder().halign(Align::Start).valign(Align::Start).build();
        card.set_hexpand(true);
        card.set_vexpand(true);
        holder.append(&card);
        let root = Overlay::builder().child(&scrim).build();
        root.add_overlay(&holder);
        window.set_child(Some(&root));

        // El hueco se reserva para la vista de contraseña, la más alta, aunque se empiece por la
        // huella: así la hoja no se recorta al cambiar de una a otra.
        bio_box.set_visible(false);
        pw_box.set_visible(true);
        let (_, card_w, _, _) = card.measure(Orientation::Horizontal, -1);
        let (_, card_h, _, _) = card.measure(Orientation::Vertical, card_w);
        bio_box.set_visible(mode == Mode::Biometric);
        pw_box.set_visible(mode == Mode::Password);

        let monitor = monitor_for_output(&geo.output);
        let app_rect = Rect { x: geo.x, y: geo.y, w: geo.width, h: geo.height };
        let screen = monitor.as_ref().map(|m| (m.geometry().width(), m.geometry().height()));
        let (surface, sheet) = place_sheet(app_rect, (card_w, card_h), screen);

        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_margin(Edge::Top, surface.y);
        window.set_margin(Edge::Left, surface.x);
        window.set_default_size(surface.w, surface.h);
        window.set_size_request(surface.w, surface.h);
        if let Some(monitor) = &monitor {
            window.set_monitor(monitor);
        }
        put(&scrim, app_rect, surface);
        put(&holder, sheet, surface);
    } else {
        window.set_child(Some(&card));
    }
    confirm.connect_clicked(|_| submit());
    pw_entry.connect_activate(|_| submit());
    {
        let pw = pw_entry.clone();
        user_entry.connect_activate(move |_| {
            pw.grab_focus();
        });
    }
    cancel_pw.connect_clicked(|_| finish(false));
    cancel_bio.connect_clicked(|_| finish(false));
    use_password.connect_clicked(|_| {
        with_ctrl(|c| {
            if let Some(active) = c.active.as_mut() {
                active.mode = Mode::Password;
            }
        });
        show_password_view();
        restart_for_password();
    });

    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(|_, key, _, _| {
        if key == gtk4::gdk::Key::Escape {
            glib::idle_add_local_once(|| finish(false));
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    window.connect_close_request(|_| {
        glib::idle_add_local_once(|| finish(false));
        glib::Propagation::Stop
    });

    Ui {
        window,
        card,
        icon,
        subtitle,
        bio_box,
        pw_box,
        user_entry,
        pw_entry,
        confirm,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// Dónde va la hoja, centrada en la ventana de la app pero sin salirse de la pantalla, y la
/// superficie que abarca a las dos: la ventana puede ser más pequeña que la hoja (un modal).
fn place_sheet(app: Rect, (w, h): (i32, i32), screen: Option<(i32, i32)>) -> (Rect, Rect) {
    let fit = |pos: i32, len: i32, max: Option<i32>| match max {
        Some(max) => pos.min(max - len).max(0),
        None => pos,
    };
    let sheet = Rect {
        x: fit(app.x + (app.w - w) / 2, w, screen.map(|s| s.0)),
        y: fit(app.y + (app.h - h) / 2, h, screen.map(|s| s.1)),
        w,
        h,
    };
    let (x, y) = (app.x.min(sheet.x), app.y.min(sheet.y));
    let surface = Rect {
        x,
        y,
        w: (app.x + app.w).max(sheet.x + w) - x,
        h: (app.y + app.h).max(sheet.y + h) - y,
    };
    (surface, sheet)
}

/// Coloca un widget en `rect`, en coordenadas de la salida, dentro de la superficie.
fn put(widget: &impl IsA<gtk4::Widget>, rect: Rect, surface: Rect) {
    widget.set_halign(Align::Start);
    widget.set_valign(Align::Start);
    widget.set_margin_start(rect.x - surface.x);
    widget.set_margin_top(rect.y - surface.y);
    widget.set_size_request(rect.w, rect.h);
}

/// Monitor de GDK cuyo conector coincide con el nombre de salida del compositor.
fn monitor_for_output(name: &str) -> Option<gtk4::gdk::Monitor> {
    let display = gtk4::gdk::Display::default()?;
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gtk4::gdk::Monitor>())
        .find(|m| m.connector().is_some_and(|c| c == name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Option<(i32, i32)> = Some((1920, 1080));

    #[test]
    fn a_big_window_is_covered_exactly() {
        let app = Rect { x: 100, y: 50, w: 1000, h: 800 };
        let (surface, sheet) = place_sheet(app, (300, 400), SCREEN);
        assert_eq!(surface, app);
        assert_eq!(sheet, Rect { x: 450, y: 250, w: 300, h: 400 });
    }

    #[test]
    fn a_small_modal_does_not_crop_the_sheet() {
        let app = Rect { x: 600, y: 400, w: 352, h: 251 };
        let (surface, sheet) = place_sheet(app, (288, 401), SCREEN);
        assert_eq!(sheet, Rect { x: 632, y: 325, w: 288, h: 401 });
        assert_eq!(surface, Rect { x: 600, y: 325, w: 352, h: 401 });
    }

    #[test]
    fn the_sheet_stays_on_screen() {
        let app = Rect { x: 1800, y: 0, w: 352, h: 100 };
        let (surface, sheet) = place_sheet(app, (288, 400), SCREEN);
        assert_eq!(sheet, Rect { x: 1632, y: 0, w: 288, h: 400 });
        assert_eq!(surface, Rect { x: 1632, y: 0, w: 520, h: 400 });
    }
}

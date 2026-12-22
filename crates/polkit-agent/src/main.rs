//! Agente de autenticación de polkit de Malus DE.
//!
//! Muestra el cuadro «… está intentando modificar la configuración del sistema» de macOS Tahoe:
//! si el usuario tiene huellas registradas ofrece primero la biometría («Usar contraseña…» /
//! «Cancelar»); si no, pide directamente la contraseña (usuario, contraseña, «Modificar
//! configuración» / «Cancelar»).

mod agent;
mod fprint;
mod helper;
mod squircle;

use std::cell::RefCell;
use std::collections::VecDeque;

use agent::{AgentEvent, AuthRequest, Identity};
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, Entry, Image, Label, Orientation, Overlay, PasswordEntry};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use helper::{HelperEvent, HelperSession};
use malus_de_common::i18n::t;

/// Margen lateral extra para la sacudida al fallar la autenticación.
const SHAKE_ROOM: i32 = 14;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Biometric,
    Password,
}

struct Ui {
    window: gtk4::Window,
    card: Overlay,
    /// Insignia sobre el avatar: candado (contraseña) o huella (biometría).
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
    reply: async_channel::Sender<bool>,
    identity: Identity,
    ui: Ui,
    mode: Mode,
    has_fingerprint: bool,
    helper: Option<HelperSession>,
    /// El ayudante espera la contraseña.
    awaiting_answer: bool,
    /// Contraseña escrita antes de que el ayudante la pidiera.
    queued_password: Option<String>,
    claim: Option<fprint::FprintClaim>,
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
    queue: VecDeque<(AuthRequest, async_channel::Sender<bool>)>,
    active: Option<Active>,
    preparing: bool,
    /// Cookie actualmente en preparación asíncrona y marca de cancelación (ADR 0024, B13).
    preparing_cookie: Option<String>,
    preparing_cancelled: bool,
    generation: u64,
    helper_tx: Option<async_channel::Sender<(u64, HelperEvent)>>,
}

thread_local! {
    static CTRL: RefCell<Controller> = RefCell::new(Controller::default());
}

fn with_ctrl<R>(f: impl FnOnce(&mut Controller) -> R) -> R {
    CTRL.with(|c| f(&mut c.borrow_mut()))
}

fn main() {
    malus_de_common::logging::init_logging("malus_de_polkit_agent");
    let _ = malus_de_common::i18n::init();

    let app = gtk4::Application::builder()
        .application_id("org.malusde.PolkitAgent")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_activate(|app| {
        // Sin ventanas abiertas el agente sigue vivo esperando peticiones.
        std::mem::forget(app.hold());
        load_css();

        let (agent_tx, agent_rx) = async_channel::bounded::<AgentEvent>(MAX_PENDING_REQUESTS);
        let (helper_tx, helper_rx) = async_channel::unbounded::<(u64, HelperEvent)>();
        with_ctrl(|c| {
            c.app = Some(app.clone());
            c.helper_tx = Some(helper_tx);
        });
        agent::spawn(agent_tx);

        glib::spawn_future_local(async move {
            while let Ok(ev) = agent_rx.recv().await {
                on_agent_event(ev);
            }
        });
        glib::spawn_future_local(async move {
            while let Ok((generation, ev)) = helper_rx.recv().await {
                on_helper_event(generation, ev);
            }
        });
    });
    app.run_with_args::<&str>(&[]);
}

const MAX_PENDING_REQUESTS: usize = 64;

fn enqueue_request(
    queue: &mut VecDeque<(AuthRequest, async_channel::Sender<bool>)>,
    request: AuthRequest,
    reply: async_channel::Sender<bool>,
) -> bool {
    if queue.len() >= MAX_PENDING_REQUESTS {
        tracing::warn!(
            "🛡️ [Polkit] Cola de peticiones llena (máx. {MAX_PENDING_REQUESTS}), rechazando solicitud"
        );
        let _ = reply.try_send(false);
        return false;
    }
    queue.push_back((request, reply));
    true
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

fn on_agent_event(ev: AgentEvent) {
    match ev {
        AgentEvent::Begin { request, reply } => {
            if with_ctrl(|c| enqueue_request(&mut c.queue, request, reply)) {
                show_next();
            }
        }
        AgentEvent::Cancel { cookie } => {
            let is_active = with_ctrl(|c| {
                c.queue.retain(|(req, reply)| {
                    let keep = req.cookie != cookie;
                    if !keep {
                        let _ = reply.try_send(false);
                    }
                    keep
                });
                if c.preparing && c.preparing_cookie.as_deref() == Some(cookie.as_str()) {
                    c.preparing_cancelled = true;
                }
                c.active.as_ref().is_some_and(|a| a.request.cookie == cookie)
            });
            if is_active {
                finish(false);
            }
        }
    }
}

/// Muestra la siguiente petición en cola: primero comprueba si hay huellas registradas.
fn show_next() {
    let next = with_ctrl(|c| {
        if c.active.is_some() || c.preparing {
            return None;
        }
        let next = c.queue.pop_front();
        if let Some((ref req, _)) = next {
            c.preparing = true;
            c.preparing_cookie = Some(req.cookie.clone());
            c.preparing_cancelled = false;
        }
        next
    });
    let Some((request, reply)) = next else { return };
    let identity = request.identities[0].clone();
    glib::spawn_future_local(async move {
        let user = identity.username.clone();
        let has_fingerprint = gio::spawn_blocking(move || fprint::has_enrolled_fingerprint(&user))
            .await
            .unwrap_or(false);
        // Ventana de la app que pidió la autorización (la enfocada), para anclar la hoja.
        let parent = gio::spawn_blocking(|| {
            malus_de_common::ipc::IpcClient::query_focused_window().ok().flatten()
        })
        .await
        .ok()
        .flatten();
        let was_cancelled = with_ctrl(|c| {
            let cancelled = c.preparing_cancelled;
            if cancelled {
                c.preparing = false;
                c.preparing_cookie = None;
                c.preparing_cancelled = false;
            }
            cancelled
        });
        if was_cancelled {
            let _ = reply.try_send(false);
            show_next();
            return;
        }
        let mode = if has_fingerprint { Mode::Biometric } else { Mode::Password };
        let Some(app) = with_ctrl(|c| c.app.clone()) else {
            with_ctrl(|c| {
                c.preparing = false;
                c.preparing_cookie = None;
                c.preparing_cancelled = false;
            });
            let _ = reply.try_send(false);
            return;
        };
        let ui = build_ui(&app, &request, &identity, mode, parent.as_ref());
        ui.window.present();
        if mode == Mode::Password {
            ui.pw_entry.grab_focus();
        }
        with_ctrl(|c| {
            c.preparing = false;
            c.preparing_cookie = None;
            c.preparing_cancelled = false;
            c.active = Some(Active {
                request,
                reply,
                identity,
                ui,
                mode,
                has_fingerprint,
                helper: None,
                awaiting_answer: false,
                queued_password: None,
                claim: None,
            });
        });
        start_helper();
    });
}

/// (Re)inicia la conversación con el ayudante para la cuenta elegida.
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

/// Pasa a pedir la contraseña: reserva el lector de huellas (si lo hay) para que `pam_fprintd`
/// no lo use y reinicia la conversación, que irá directa a la contraseña.
fn restart_for_password() {
    let need_claim = with_ctrl(|c| {
        c.active
            .as_ref()
            .map(|a| (a.has_fingerprint && a.claim.is_none(), a.identity.username.clone()))
    });
    let Some((need_claim, user)) = need_claim else { return };
    if !need_claim {
        start_helper();
        return;
    }
    // Detener ya el ayudante actual libera el lector que tenía `pam_fprintd`; la nueva
    // generación descarta el «FAILURE» que emite al cerrarse.
    with_ctrl(|c| {
        c.generation += 1;
        if let Some(active) = c.active.as_mut() {
            if let Some(mut h) = active.helper.take() {
                h.stop();
            }
        }
    });
    glib::spawn_future_local(async move {
        let claim = gio::spawn_blocking(move || fprint::claim(&user)).await.ok().flatten();
        let still_active = with_ctrl(|c| match c.active.as_mut() {
            Some(active) => {
                active.claim = claim;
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
            // Algún módulo PAM pide el usuario: es el de la cuenta elegida.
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
            // Con la biometría activa, que llegue la pregunta de contraseña significa que la
            // huella no se validó (tiempo agotado o demasiados intentos): se pasa a la contraseña.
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
            // Contraseña incorrecta: se sacude el cuadro y se vuelve a preguntar.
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
        let Some(identity) = agent::find_identity(&active.request.identities, &typed_user).cloned()
        else {
            malus_de_common::pam_auth::zeroize_string(&mut password);
            return Next::Shake;
        };
        set_inputs_sensitive(&active.ui, false);
        if identity.uid != active.identity.uid {
            // Otra cuenta administradora: nueva conversación para ella.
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

/// Cierra la petición actual, contesta a polkit y pasa a la siguiente de la cola.
fn finish(success: bool) {
    let active = with_ctrl(|c| {
        c.generation += 1;
        c.active.take()
    });
    let Some(mut active) = active else { return };
    if let Some(mut h) = active.helper.take() {
        h.stop();
    }
    drop(active.claim.take());
    let _ = active.reply.try_send(success);
    active.ui.window.destroy();
    show_next();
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

/// Sacudida horizontal amortiguada, como en macOS al fallar la contraseña o la huella.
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
        if let Some(geo) = parent {
            // Cubre exactamente la ventana de la app (coordenadas absolutas de la salida).
            window.set_exclusive_zone(-1);
            window.set_anchor(Edge::Top, true);
            window.set_anchor(Edge::Left, true);
            window.set_margin(Edge::Top, geo.y);
            window.set_margin(Edge::Left, geo.x);
            window.set_default_size(geo.width, geo.height);
            window.set_size_request(geo.width, geo.height);
            if let Some(monitor) = monitor_for_output(&geo.output) {
                window.set_monitor(&monitor);
            }
        }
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

    let title = Label::builder()
        .label(&request.message)
        .css_classes(["pk-title"])
        .justify(gtk4::Justification::Center)
        .xalign(0.5)
        .wrap(true)
        .max_width_chars(28)
        .build();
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
        .text(agent::display_name(identity))
        .placeholder_text(t("polkit_agent.username_placeholder"))
        .css_classes(["pk-entry"])
        .build();
    let pw_entry = PasswordEntry::builder()
        .placeholder_text(t("polkit_agent.password_placeholder"))
        .css_classes(["pk-entry"])
        .build();
    let (confirm, confirm_wrap) = button(t("polkit_agent.confirm"), true);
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

    if parent.is_some() && gtk4_layer_shell::is_supported() {
        // Capa oscura sobre la app y la hoja centrada encima, como los modales anclados.
        let root = Overlay::builder().child(&squircle::parent_scrim()).build();
        root.add_overlay(&card);
        window.set_child(Some(&root));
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

    fn dummy_request(cookie: &str) -> AuthRequest {
        AuthRequest {
            message: "Autorizar".into(),
            cookie: cookie.into(),
            identities: Vec::new(),
        }
    }

    #[test]
    fn enqueue_request_caps_pending_queue_and_rejects_overflow() {
        let mut queue = VecDeque::new();
        for i in 0..MAX_PENDING_REQUESTS {
            let (tx, _rx) = async_channel::bounded(1);
            assert!(enqueue_request(
                &mut queue,
                dummy_request(&format!("c-{i}")),
                tx
            ));
        }
        assert_eq!(queue.len(), MAX_PENDING_REQUESTS);

        let (overflow_tx, overflow_rx) = async_channel::bounded(1);
        assert!(!enqueue_request(
            &mut queue,
            dummy_request("c-overflow"),
            overflow_tx,
        ));
        assert_eq!(queue.len(), MAX_PENDING_REQUESTS);
        assert_eq!(overflow_rx.try_recv(), Ok(false));
    }
}

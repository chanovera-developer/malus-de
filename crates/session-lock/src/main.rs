mod activities;
mod notices;
mod aids;
mod auth;
mod blur_bg;
mod card_layout;
mod greeter;
mod intrusion;
mod lock_protocol;
mod scale_fade;
mod screen_keyboard;
mod touch;
mod users;

use anyhow::Result;
use glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, ContentFit, CssProvider,
    DrawingArea, Entry, EventControllerFocus, EventControllerKey, EventControllerMotion,
    GestureClick, Image, Label, MenuButton, Orientation, Overlay, PasswordEntry, Picture, Popover,
    Spinner,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use libadwaita as adw;
use malus_de_common::accounts;
use malus_de_common::{
    config::{DisplaysConfig, InputConfig, KeyboardPrefsConfig, LockScreenConfig, LoginWindowMode},
    focus::FocusConfig,
    keyboard_layouts::InputSource,
    i18n::{t, tf},
    logging::init_logging,
    login_window::{Aid, LoginWindow},
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use tracing::{error, info};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppMode {
    Lock,
    Greeter { demo: bool },
}

impl AppMode {
    fn is_greeter(self) -> bool {
        matches!(self, AppMode::Greeter { .. })
    }

    fn is_demo(self) -> bool {
        matches!(self, AppMode::Greeter { demo: true })
    }
}

struct GreeterContext {
    users: Vec<users::LoginUser>,
    sessions: Vec<users::WaylandSessionEntry>,
    selected_user_idx: Cell<usize>,
    selected_session_idx: Cell<usize>,
    manual_user_mode: Cell<bool>,
    /// Lo que se eligió en Ajustes para esta ventana.
    login: LoginWindow,
}

impl GreeterContext {
    /// No se enseña quién usa el equipo: hay que escribir el nombre.
    fn asks_name(&self) -> bool {
        self.login.mode == LoginWindowMode::NameAndPassword
    }
}

const LOCK_CSS: &str = include_str!("styles/lock.css");
const MENU_CSS: &str = include_str!("styles/menu.css");
const CONTROL_HEIGHT: i32 = 34;
const MAX_CONTROL_HEIGHT: i32 = 37;
const AVATAR_START_SIZE: f64 = 38.0;
const AVATAR_END_SIZE: f64 = 58.0;
const SQUIRCLE_EXPONENT: f64 = 4.2;
const SQUIRCLE_SEGMENTS: usize = 24;
const CONTROL_SQUIRCLE_RADIUS: f64 = 11.0;

struct LockSessionState {
    mode: AppMode,
    greeter: Option<GreeterContext>,
    unlocked: Cell<bool>,
    verifying: Cell<bool>,
    revealed: Cell<bool>,
    windows: RefCell<Vec<ApplicationWindow>>,
    backdrop_overlays: RefCell<Vec<Overlay>>,
    primary_entry: RefCell<Option<PasswordEntry>>,
    reveal_login_cb: RefCell<Option<Rc<dyn Fn()>>>,
    protocol_lock: RefCell<Option<lock_protocol::SessionLockGuard>>,
    intrusion: RefCell<intrusion::IntrusionState>,
    touch: touch::Touch,
    aids: aids::Aids,
}

impl LockSessionState {
    fn new(
        mode: AppMode,
        greeter: Option<GreeterContext>,
        protocol_lock: Option<lock_protocol::SessionLockGuard>,
        intrusion: intrusion::IntrusionState,
    ) -> Rc<Self> {
        let has_intrusion = intrusion.failed_attempts > 0;
        let aids = match &greeter {
            Some(ctx) => aids::Aids::for_login(&ctx.login, mode.is_demo()),
            None => aids::Aids::for_lock(),
        };
        let revealed = mode.is_greeter() || has_intrusion;
        Rc::new(Self {
            mode,
            greeter,
            unlocked: Cell::new(false),
            verifying: Cell::new(false),
            revealed: Cell::new(revealed),
            windows: RefCell::new(Vec::new()),
            backdrop_overlays: RefCell::new(Vec::new()),
            primary_entry: RefCell::new(None),
            reveal_login_cb: RefCell::new(None),
            protocol_lock: RefCell::new(protocol_lock),
            intrusion: RefCell::new(intrusion),
            touch: touch::Touch::default(),
            aids,
        })
    }

    fn selected_greeter_user(&self) -> Option<&users::LoginUser> {
        let g = self.greeter.as_ref()?;
        g.users.get(g.selected_user_idx.get()).or_else(|| g.users.first())
    }

    fn selected_greeter_session(&self) -> Option<&users::WaylandSessionEntry> {
        let g = self.greeter.as_ref()?;
        g.sessions
            .get(g.selected_session_idx.get())
            .or_else(|| g.sessions.first())
    }

    fn close_all_windows(&self) {
        self.backdrop_overlays.borrow_mut().clear();
        for win in self.windows.borrow_mut().drain(..) {
            // `close` no sirve: `connect_close_request` lo impide con la sesión bloqueada, y la
            // ventana vieja seguiría debajo de la nueva, quedándose con el teclado.
            win.destroy();
        }
        *self.primary_entry.borrow_mut() = None;
        *self.reveal_login_cb.borrow_mut() = None;
        self.touch.forget_window();
        self.aids.forget_window();
    }
}

/// El invitado entra sin contraseña: basta con Intro o con la flecha.
fn password_placeholder(username: &str) -> &'static str {
    t(if username == accounts::GUEST { "session_lock.guest_placeholder" } else { "session_lock.password_placeholder" })
}

fn parse_app_mode_from_args<I, S>(args: I) -> AppMode
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut is_greeter = false;
    let mut is_demo = false;
    for arg in args {
        match arg.as_ref() {
            "--greeter" => is_greeter = true,
            "--demo" => is_demo = true,
            _ => {}
        }
    }
    if is_greeter {
        AppMode::Greeter { demo: is_demo }
    } else {
        AppMode::Lock
    }
}

/// Ejecuta una acción de energía (`suspend`, `reboot`, `poweroff`) prefiriendo `org.freedesktop.login1`
/// vía D-Bus (compatible con el usuario `greeter` sin privilegios) con respaldo en `systemctl`.
fn trigger_power_action(action: &'static str) {
    let method = match action {
        "suspend" => "Suspend",
        "reboot" => "Reboot",
        "poweroff" => "PowerOff",
        _ => return,
    };
    std::thread::spawn(move || {
        let dbus_ok = zbus::block_on(async move {
            let conn = zbus::Connection::system().await.ok()?;
            conn.call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                method,
                &(true,),
            )
            .await
            .ok()
        })
        .is_some();
        if !dbus_ok {
            let _ = std::process::Command::new("systemctl").arg(action).spawn();
        }
    });
}

/// Las fuentes de entrada elegidas; en la pantalla de inicio de sesión no hay ninguna y se ofrecen
/// las más usadas, para que nadie se quede sin poder escribir su contraseña.
fn keyboard_prefs() -> KeyboardPrefsConfig {
    let mut prefs = KeyboardPrefsConfig::load();
    if prefs.sources.is_empty() {
        prefs.sources = ["latam", "es", "us"].map(|layout| InputSource::new(layout, "")).to_vec();
    }
    prefs
}

fn main() -> Result<()> {
    let mode = parse_app_mode_from_args(std::env::args().skip(1));
    init_logging(if mode.is_greeter() {
        "malus_de_greeter"
    } else {
        "malus_de_session_lock"
    });
    let _ = malus_de_common::i18n::init();

    let (protocol_lock, initial_intrusion, greeter_ctx) = if mode.is_greeter() {
        info!(
            "Iniciando Malus DE Login Greeter (demo={})...",
            mode.is_demo()
        );
        let users_list = users::discover_login_users();
        let sessions_list = users::discover_wayland_sessions();
        let last = users::load_greeter_last_state();
        let selected_user_idx = last
            .last_user
            .as_deref()
            .and_then(|u| users_list.iter().position(|entry| entry.username == u))
            .unwrap_or(0);
        let selected_session_idx = last
            .last_session_id
            .as_deref()
            .and_then(|id| sessions_list.iter().position(|s| s.id == id))
            .unwrap_or(0);
        let login = LoginWindow::load();
        let ctx = GreeterContext {
            users: users_list,
            sessions: sessions_list,
            selected_user_idx: Cell::new(selected_user_idx),
            selected_session_idx: Cell::new(selected_session_idx),
            manual_user_mode: Cell::new(login.mode == LoginWindowMode::NameAndPassword),
            login,
        };
        (None, intrusion::IntrusionState::default(), Some(ctx))
    } else {
        info!("Iniciando Malus DE Session Lock (Lock Screen)...");
        let guard = match lock_protocol::SessionLockGuard::acquire() {
            Ok(guard) => guard,
            Err(lock_protocol::LockRejection::AlreadyLocked) => {
                tracing::warn!(
                    "La sesión ya cuenta con un bloqueo ext-session-lock-v1 activo; saliendo."
                );
                return Ok(());
            }
            Err(lock_protocol::LockRejection::ConnectionFailed(err)) => {
                tracing::warn!(
                    "No se pudo adquirir ext-session-lock-v1 ({err}); continuando con respaldo layer-shell"
                );
                None
            }
        };
        let intr = intrusion::load_state_from(&intrusion::intrusion_state_path());
        (guard, intr, None)
    };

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

    let app_id = if mode.is_greeter() {
        "org.malus_de.Greeter"
    } else {
        "org.malus_de.SessionLock"
    };
    let app = Application::builder().application_id(app_id).build();

    app.connect_startup(|_| {
        let Some(display) = gtk4::gdk::Display::default() else { return };
        for (css, priority) in [
            (LOCK_CSS, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION),
            (MENU_CSS, gtk4::STYLE_PROVIDER_PRIORITY_USER + 1),
        ] {
            let provider = CssProvider::new();
            provider.load_from_string(css);
            gtk4::style_context_add_provider_for_display(&display, &provider, priority);
        }
    });

    let state = LockSessionState::new(mode, greeter_ctx, protocol_lock, initial_intrusion);
    let state_act = state.clone();
    app.connect_activate(move |application| {
        if !state_act.windows.borrow().is_empty() {
            if let Some(entry) = state_act.primary_entry.borrow().as_ref() {
                if state_act.revealed.get() {
                    entry.grab_focus();
                }
            }
            return;
        }
        build_lock_ui(application, &state_act);
        if state_act.mode == AppMode::Lock {
            state_act.touch.listen(std::env::args().any(|arg| arg == "--user-switch"));
        }
    });

    app.run_with_args(&["malus-de-session-lock"]);
    Ok(())
}

fn enumerate_monitors(display: &gtk4::gdk::Display) -> (Vec<gtk4::gdk::Monitor>, usize) {
    let model = display.monitors();
    let monitors: Vec<gtk4::gdk::Monitor> = (0..model.n_items())
        .filter_map(|index| model.item(index))
        .filter_map(|monitor| monitor.downcast().ok())
        .collect();

    let displays_config = DisplaysConfig::load();
    let primary_config = displays_config.outputs.iter().find(|output| output.primary);
    let primary_index = primary_config
        .and_then(|config| {
            monitors.iter().position(|monitor| {
                if monitor
                    .connector()
                    .is_some_and(|connector| connector.as_str() == config.connector)
                {
                    return true;
                }
                if monitor.model().is_some_and(|model| {
                    model.as_str() == config.name || model.as_str() == config.connector
                }) {
                    return true;
                }
                if monitor.description().is_some_and(|description| {
                    description.contains(&config.name) || description.contains(&config.connector)
                }) {
                    return true;
                }
                let geometry = monitor.geometry();
                geometry.x() == config.x && geometry.y() == config.y
            })
        })
        .unwrap_or(0);

    (monitors, primary_index)
}

fn build_lock_ui(app: &Application, state: &Rc<LockSessionState>) {
    let Some(display) = gtk4::gdk::Display::default() else {
        build_lock_window(app, None, true, state);
        return;
    };

    rebuild_lock_windows(app, &display, state);

    let app_weak = app.downgrade();
    let state_mon = state.clone();
    let display_mon = display.clone();
    let waiting = Rc::new(Cell::new(false));
    display.monitors().connect_items_changed(move |_, _, _, _| {
        if state_mon.unlocked.get() || waiting.replace(true) {
            return;
        }
        // Un monitor recién conectado mide 0×0 hasta que llegan sus datos: sin esperar, el fondo
        // se prepararía a 1×1 píxel y la pantalla quedaría de un color liso.
        let app_weak = app_weak.clone();
        let state = state_mon.clone();
        let display = display_mon.clone();
        let waiting = waiting.clone();
        let tries = Cell::new(0u32);
        glib::timeout_add_local(MONITOR_POLL, move || {
            tries.set(tries.get() + 1);
            if !monitors_have_size(&display) && tries.get() < MONITOR_POLL_MAX {
                return ControlFlow::Continue;
            }
            waiting.set(false);
            if let Some(app) = app_weak.upgrade().filter(|_| !state.unlocked.get()) {
                rebuild_lock_windows(&app, &display, &state);
            }
            ControlFlow::Break
        });
    });
}

const MONITOR_POLL: Duration = Duration::from_millis(20);
/// Un segundo.
const MONITOR_POLL_MAX: u32 = 50;

fn monitors_have_size(display: &gtk4::gdk::Display) -> bool {
    let (monitors, _) = enumerate_monitors(display);
    monitors.iter().all(|m| {
        let size = m.geometry();
        size.width() > 0 && size.height() > 0
    })
}

fn rebuild_lock_windows(
    app: &Application,
    display: &gtk4::gdk::Display,
    state: &Rc<LockSessionState>,
) {
    state.close_all_windows();
    let (monitors, primary_index) = enumerate_monitors(display);
    if monitors.is_empty() {
        build_lock_window(app, None, true, state);
        return;
    }

    for (idx, monitor) in monitors.iter().enumerate() {
        if idx != primary_index {
            build_lock_window(app, Some(monitor), false, state);
        }
    }
    if let Some(primary) = monitors.get(primary_index) {
        build_lock_window(app, Some(primary), true, state);
    }
}

fn squircle_path(context: &gtk4::cairo::Context, width: f64, height: f64, radius: f64) {
    let radius = radius.min(width / 2.0).min(height / 2.0);
    let power = 2.0 / SQUIRCLE_EXPONENT;
    let quarter_turn = std::f64::consts::FRAC_PI_2;

    context.move_to(radius, 0.0);
    context.line_to(width - radius, 0.0);

    for step in 1..=SQUIRCLE_SEGMENTS {
        let angle = quarter_turn * step as f64 / SQUIRCLE_SEGMENTS as f64;
        context.line_to(
            width - radius + radius * angle.sin().powf(power),
            radius - radius * angle.cos().powf(power),
        );
    }
    context.line_to(width, height - radius);

    for step in 1..=SQUIRCLE_SEGMENTS {
        let angle = quarter_turn * step as f64 / SQUIRCLE_SEGMENTS as f64;
        context.line_to(
            width - radius + radius * angle.cos().powf(power),
            height - radius + radius * angle.sin().powf(power),
        );
    }
    context.line_to(radius, height);

    for step in 1..=SQUIRCLE_SEGMENTS {
        let angle = quarter_turn * step as f64 / SQUIRCLE_SEGMENTS as f64;
        context.line_to(
            radius - radius * angle.sin().powf(power),
            height - radius + radius * angle.cos().powf(power),
        );
    }
    context.line_to(0.0, radius);

    for step in 1..=SQUIRCLE_SEGMENTS {
        let angle = quarter_turn * step as f64 / SQUIRCLE_SEGMENTS as f64;
        context.line_to(
            radius - radius * angle.cos().powf(power),
            radius - radius * angle.sin().powf(power),
        );
    }
    context.close_path();
}

/// Pinta la región correspondiente del wallpaper difuminado debajo del control squircle
/// para lograr un efecto vidrio/blur real independiente de las ventanas detrás.
fn paint_frosted_backdrop(
    cr: &gtk4::cairo::Context,
    widget: &impl IsA<gtk4::Widget>,
    root_overlay: &Overlay,
    assets: Option<&blur_bg::LockWallpaperAssets>,
) {
    let Some(assets) = assets else { return };
    let Some(bounds) = widget.compute_bounds(root_overlay) else {
        return;
    };
    let root_w = root_overlay.width().max(1) as f64;
    let root_h = root_overlay.height().max(1) as f64;
    let sx = root_w / (assets.blur_width.max(1) as f64);
    let sy = root_h / (assets.blur_height.max(1) as f64);

    if cr.save().is_ok() {
        cr.translate(-(bounds.x() as f64), -(bounds.y() as f64));
        cr.scale(sx, sy);
        if cr
            .set_source_surface(&assets.blurred_surface, 0.0, 0.0)
            .is_ok()
        {
            cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
            let _ = cr.paint();
        }
        let _ = cr.restore();
    }
}

/// `content` sobre un cristal con las esquinas squircle.
fn glass_card(
    content: &impl IsA<gtk4::Widget>,
    radius: f64,
    root: glib::WeakRef<Overlay>,
    assets: Option<blur_bg::LockWallpaperAssets>,
) -> Overlay {
    let card = Overlay::builder().halign(Align::Center).build();
    let glass = DrawingArea::new();
    let weak = card.downgrade();
    glass.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let _ = cr.save();
        squircle_path(cr, w, h, radius);
        cr.clip();
        if let (Some(card), Some(root)) = (weak.upgrade(), root.upgrade()) {
            paint_frosted_backdrop(cr, &card, &root, assets.as_ref());
        }
        cr.set_source_rgba(0.10, 0.12, 0.17, 0.42);
        let _ = cr.paint();
        let _ = cr.restore();
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        squircle_path(cr, w - 1.0, h - 1.0, radius - 0.5);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.20);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });
    card.set_child(Some(&glass));
    card.add_overlay(content);
    card.set_measure_overlay(content, true);
    card
}

fn create_squircle_entry_shell(
    entry: &PasswordEntry,
    is_error: &Rc<Cell<bool>>,
    root_overlay: &Overlay,
    assets: Option<blur_bg::LockWallpaperAssets>,
) -> Overlay {
    debug_assert!(CONTROL_HEIGHT <= MAX_CONTROL_HEIGHT);
    let shell = Overlay::builder()
        .width_request(232)
        .height_request(CONTROL_HEIGHT)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(false)
        .css_classes(["lock-squircle-shell"])
        .build();

    let bg = DrawingArea::builder().hexpand(true).vexpand(true).build();
    let entry_focus = entry.clone();
    let err_flag = is_error.clone();
    let shell_weak = shell.downgrade();
    let root_weak = root_overlay.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let w = w as f64;
        let h = h as f64;
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let focused = entry_focus.has_focus();
        let has_err = err_flag.get();

        if cr.save().is_ok() {
            squircle_path(cr, w, h, CONTROL_SQUIRCLE_RADIUS);
            cr.clip();
            if let (Some(sh), Some(root)) = (shell_weak.upgrade(), root_weak.upgrade()) {
                paint_frosted_backdrop(cr, &sh, &root, assets.as_ref());
            }
            // Velo claro translúcido tipo macOS Vibrancy + leve tinte oscuro de contraste
            cr.set_source_rgba(0.12, 0.14, 0.20, 0.22);
            let _ = cr.paint();
            if focused {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            }
            let _ = cr.paint();
            let _ = cr.restore();
        }

        if cr.save().is_ok() {
            let inset = 0.75;
            cr.translate(inset, inset);
            squircle_path(
                cr,
                (w - inset * 2.0).max(1.0),
                (h - inset * 2.0).max(1.0),
                (CONTROL_SQUIRCLE_RADIUS - inset).max(2.0),
            );
            if has_err {
                cr.set_source_rgba(1.0, 0.32, 0.28, 0.95);
                cr.set_line_width(1.6);
            } else if focused {
                cr.set_source_rgba(0.28, 0.65, 1.0, 0.95);
                cr.set_line_width(1.5);
            } else {
                let border_grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
                border_grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.52);
                border_grad.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.18);
                let _ = cr.set_source(&border_grad);
                cr.set_line_width(1.1);
            }
            let _ = cr.stroke();
            let _ = cr.restore();
        }
    });

    let bg_focus = bg.clone();
    entry.connect_has_focus_notify(move |_| {
        bg_focus.queue_draw();
    });

    shell.set_child(Some(&bg));
    shell.add_overlay(entry);
    shell
}

fn create_squircle_button_shell(
    btn: &Button,
    root_overlay: &Overlay,
    assets: Option<blur_bg::LockWallpaperAssets>,
) -> Overlay {
    debug_assert!(CONTROL_HEIGHT <= MAX_CONTROL_HEIGHT);
    let shell = Overlay::builder()
        .width_request(CONTROL_HEIGHT)
        .height_request(CONTROL_HEIGHT)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(false)
        .css_classes(["lock-squircle-shell"])
        .build();

    let hovered = Rc::new(Cell::new(false));
    let bg = DrawingArea::builder().hexpand(true).vexpand(true).build();
    let hov_draw = hovered.clone();
    let btn_draw = btn.clone();
    let shell_weak = shell.downgrade();
    let root_weak = root_overlay.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let w = w as f64;
        let h = h as f64;
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let sensitive = btn_draw.is_sensitive();
        let active = btn_draw.state_flags().contains(gtk4::StateFlags::ACTIVE);
        if cr.save().is_ok() {
            squircle_path(cr, w, h, CONTROL_SQUIRCLE_RADIUS);
            cr.clip();
            if let (Some(sh), Some(root)) = (shell_weak.upgrade(), root_weak.upgrade()) {
                paint_frosted_backdrop(cr, &sh, &root, assets.as_ref());
            }
            if !sensitive {
                cr.set_source_rgba(0.14, 0.52, 0.98, 0.45);
            } else if active {
                cr.set_source_rgba(0.05, 0.42, 0.90, 0.88);
            } else if hov_draw.get() {
                cr.set_source_rgba(0.16, 0.58, 1.0, 0.88);
            } else {
                cr.set_source_rgba(0.10, 0.50, 0.98, 0.78);
            }
            let _ = cr.paint();
            let _ = cr.restore();
        }

        if cr.save().is_ok() {
            let inset = 0.6;
            cr.translate(inset, inset);
            squircle_path(
                cr,
                (w - inset * 2.0).max(1.0),
                (h - inset * 2.0).max(1.0),
                (CONTROL_SQUIRCLE_RADIUS - inset).max(2.0),
            );
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.32);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
    });

    let motion = EventControllerMotion::new();
    let hov_enter = hovered.clone();
    let bg_enter = bg.clone();
    motion.connect_enter(move |_, _, _| {
        hov_enter.set(true);
        bg_enter.queue_draw();
    });
    let hov_leave = hovered;
    let bg_leave = bg.clone();
    motion.connect_leave(move |_| {
        hov_leave.set(false);
        bg_leave.queue_draw();
    });
    btn.add_controller(motion);

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    shell.set_child(Some(&bg));
    shell.add_overlay(btn);
    shell
}

fn load_avatar_pixbuf(path: &std::path::Path, target_px: i32) -> Option<gdk_pixbuf::Pixbuf> {
    let loaded = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let pixbuf = loaded.apply_embedded_orientation().unwrap_or(loaded);
    let (sw, sh, cx, cy) =
        blur_bg::compute_cover_crop_geometry(pixbuf.width(), pixbuf.height(), target_px, target_px);
    let scaled = pixbuf.scale_simple(sw, sh, gdk_pixbuf::InterpType::Bilinear)?;
    scaled.new_subpixbuf(cx, cy, target_px, target_px).copy()
}

fn create_squircle_text_entry_shell(
    entry: &Entry,
    is_error: &Rc<Cell<bool>>,
    root_overlay: &Overlay,
    assets: Option<blur_bg::LockWallpaperAssets>,
) -> Overlay {
    let shell = Overlay::builder()
        .width_request(232)
        .height_request(CONTROL_HEIGHT)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(false)
        .css_classes(["lock-squircle-shell"])
        .build();

    let bg = DrawingArea::builder().hexpand(true).vexpand(true).build();
    let entry_focus = entry.clone();
    let err_flag = is_error.clone();
    let shell_weak = shell.downgrade();
    let root_weak = root_overlay.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let w = w as f64;
        let h = h as f64;
        if w <= 2.0 || h <= 2.0 {
            return;
        }
        let focused = entry_focus.has_focus();
        let has_err = err_flag.get();

        if cr.save().is_ok() {
            squircle_path(cr, w, h, CONTROL_SQUIRCLE_RADIUS);
            cr.clip();
            if let (Some(sh), Some(root)) = (shell_weak.upgrade(), root_weak.upgrade()) {
                paint_frosted_backdrop(cr, &sh, &root, assets.as_ref());
            }
            cr.set_source_rgba(0.12, 0.14, 0.20, 0.22);
            let _ = cr.paint();
            if focused {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            }
            let _ = cr.paint();
            let _ = cr.restore();
        }

        if cr.save().is_ok() {
            let inset = 0.75;
            cr.translate(inset, inset);
            squircle_path(
                cr,
                (w - inset * 2.0).max(1.0),
                (h - inset * 2.0).max(1.0),
                (CONTROL_SQUIRCLE_RADIUS - inset).max(2.0),
            );
            if has_err {
                cr.set_source_rgba(1.0, 0.32, 0.28, 0.95);
                cr.set_line_width(1.6);
            } else if focused {
                cr.set_source_rgba(0.28, 0.65, 1.0, 0.95);
                cr.set_line_width(1.5);
            } else {
                let border_grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
                border_grad.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.52);
                border_grad.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.18);
                let _ = cr.set_source(&border_grad);
                cr.set_line_width(1.1);
            }
            let _ = cr.stroke();
            let _ = cr.restore();
        }
    });

    let bg_focus = bg.clone();
    entry.connect_has_focus_notify(move |_| {
        bg_focus.queue_draw();
    });

    shell.set_child(Some(&bg));
    shell.add_overlay(entry);
    shell
}

fn create_avatar_circle(avatar_path: Option<&std::path::Path>, size_px: i32) -> DrawingArea {
    let pixbuf = avatar_path.and_then(|p| load_avatar_pixbuf(p, size_px * 2));
    let area = DrawingArea::builder()
        .width_request(size_px)
        .height_request(size_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(false)
        .hexpand(false)
        .build();

    area.set_draw_func(move |_, cr, w, h| {
        let size = (w.min(h) as f64).max(2.0);
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.5;
        let radius = (size * 0.5) - 1.5;
        if radius <= 1.0 {
            return;
        }
        if cr.save().is_ok() {
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            cr.clip();
            if let Some(ref pb) = pixbuf {
                let scale = (radius * 2.0) / (pb.width().max(1) as f64);
                cr.translate(cx - radius, cy - radius);
                cr.scale(scale, scale);
                cr.set_source_pixbuf(pb, 0.0, 0.0);
                cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
                let _ = cr.paint();
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                let _ = cr.paint();
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.90);
                cr.arc(
                    cx,
                    cy - radius * 0.20,
                    radius * 0.28,
                    0.0,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
                cr.arc(
                    cx,
                    cy + radius * 0.72,
                    radius * 0.56,
                    std::f64::consts::PI,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
            }
            let _ = cr.restore();
        }
        if cr.save().is_ok() {
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.45);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
    });
    area
}

fn create_animated_avatar_widget(username: &str, scale_progress: &Rc<Cell<f64>>) -> DrawingArea {
    let px = (AVATAR_END_SIZE.round() as i32) * 2;
    let pixbuf = find_user_avatar_path(username).and_then(|p| load_avatar_pixbuf(&p, px));
    let initial = AVATAR_START_SIZE.round() as i32;
    let area = DrawingArea::builder()
        .width_request(initial)
        .height_request(initial)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(false)
        .hexpand(false)
        .build();

    let prog = scale_progress.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let size = (w.min(h) as f64).max(2.0);
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.5;
        let radius = (size * 0.5) - 1.5;
        if radius <= 1.0 {
            return;
        }
        let _ = prog.get();

        if cr.save().is_ok() {
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            cr.clip();
            if let Some(ref pb) = pixbuf {
                let scale = (radius * 2.0) / (pb.width().max(1) as f64);
                cr.translate(cx - radius, cy - radius);
                cr.scale(scale, scale);
                cr.set_source_pixbuf(pb, 0.0, 0.0);
                cr.source().set_filter(gtk4::cairo::Filter::Bilinear);
                let _ = cr.paint();
            } else {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                let _ = cr.paint();
                // Silueta simple si no hay foto configurada
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.90);
                cr.arc(
                    cx,
                    cy - radius * 0.20,
                    radius * 0.28,
                    0.0,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
                cr.arc(
                    cx,
                    cy + radius * 0.72,
                    radius * 0.56,
                    std::f64::consts::PI,
                    std::f64::consts::TAU,
                );
                let _ = cr.fill();
            }
            let _ = cr.restore();
        }

        if cr.save().is_ok() {
            cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.45);
            cr.set_line_width(1.5);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
    });
    area
}

/// Curva elástica amortiguada estilo macOS Sequoia (ligero sobreimpulso orgánico ~1.04).
fn sequoia_spring(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let raw = 1.0 - (-7.2 * t).exp() * (8.6 * t).cos();
    let end = 1.0 - (-7.2_f64).exp() * (8.6_f64).cos();
    raw / end
}

/// Entrada estilo macOS Sequoia: el fondo hace cross-dissolve limpio (`scale = 1.0`),
/// mientras la UI del reloj entra con un leve asentamiento (`scale 1.04 → 1.0` + `opacity 0 → 1`).
fn animate_lock_enter(
    window: &ApplicationWindow,
    backdrop: &Overlay,
    ui_container: Option<&scale_fade::ScaleFadeBox>,
) {
    backdrop.set_opacity(0.0);
    if let Some(ui) = ui_container {
        ui.set_scale_and_opacity(1.04, 0.0);
    }
    let start_time: Cell<Option<i64>> = Cell::new(None);
    let bg_tick = backdrop.clone();
    let ui_tick = ui_container.cloned();
    window.add_tick_callback(move |_, clock| {
        const BG_US: f64 = 240_000.0;
        const UI_US: f64 = 320_000.0;
        let now = clock.frame_time();
        let t0 = match start_time.get() {
            Some(v) => v,
            None => {
                start_time.set(Some(now));
                now
            }
        };
        let dt = (now - t0) as f64;
        let bg_t = (dt / BG_US).clamp(0.0, 1.0);
        let bg_eased = 1.0 - (1.0 - bg_t).powi(3);
        bg_tick.set_opacity(bg_eased);

        let ui_t = (dt / UI_US).clamp(0.0, 1.0);
        let ui_eased = 1.0 - (1.0 - ui_t).powi(3);
        if let Some(ref ui) = ui_tick {
            let scale = 1.04 - 0.04 * (ui_eased as f32);
            ui.set_scale_and_opacity(scale, ui_eased);
        }

        if ui_t >= 1.0 {
            bg_tick.set_opacity(1.0);
            if let Some(ref ui) = ui_tick {
                ui.set_scale_and_opacity(1.0, 1.0);
            }
            ControlFlow::Break
        } else {
            ControlFlow::Continue
        }
    });
}

/// Oscurece el fondo mientras el enfoque activo pida atenuar la pantalla bloqueada.
fn focus_veil() -> DrawingArea {
    let veil = DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
    veil.set_draw_func(|_, cr, _, _| {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
        let _ = cr.paint();
    });
    let dims = || FocusConfig::load().active_mode_now().is_some_and(|mode| mode.dim_lock_screen);
    veil.set_visible(dims());
    let weak = veil.downgrade();
    glib::timeout_add_seconds_local(5, move || match weak.upgrade() {
        Some(veil) => {
            veil.set_visible(dims());
            ControlFlow::Continue
        }
        None => ControlFlow::Break,
    });
    veil
}

/// Salida estilo macOS Sequoia: el reloj y el login se elevan y desvanecen (`scale 1.0 → 1.045` + `opacity 1 → 0`),
/// y el wallpaper hace cross-dissolve puro hacia el escritorio (`opacity 1 → 0`).
fn animate_unlock_and_quit(
    app: &Application,
    state: &Rc<LockSessionState>,
    primary_win: &ApplicationWindow,
    primary_ui: &scale_fade::ScaleFadeBox,
) {
    state.unlocked.set(true);
    let windows: Vec<ApplicationWindow> = state.windows.borrow().clone();
    let backdrops: Vec<Overlay> = state.backdrop_overlays.borrow().clone();
    for win in &windows {
        if gtk4_layer_shell::is_supported() {
            win.set_keyboard_mode(KeyboardMode::None);
        }
    }

    let finished = Rc::new(Cell::new(false));
    let finish_app = app.clone();
    let finish_state = state.clone();
    let finish_flag = finished.clone();
    let finish_fn: Rc<dyn Fn()> = Rc::new(move || {
        if finish_flag.replace(true) {
            return;
        }
        if let Some(mut guard) = finish_state.protocol_lock.borrow_mut().take() {
            guard.unlock_and_destroy();
        }
        finish_state.close_all_windows();
        finish_app.quit();
    });

    let fallback_done = finish_fn.clone();
    glib::timeout_add_local_once(Duration::from_millis(340), move || {
        fallback_done();
    });

    let start_time: Cell<Option<i64>> = Cell::new(None);
    let ui = primary_ui.clone();
    let tick_done = finish_fn;
    primary_win.add_tick_callback(move |_, clock| {
        const UI_US: f64 = 190_000.0;
        const BG_US: f64 = 240_000.0;
        let now = clock.frame_time();
        let t0 = match start_time.get() {
            Some(v) => v,
            None => {
                start_time.set(Some(now));
                now
            }
        };
        let dt = (now - t0) as f64;
        let ui_t = (dt / UI_US).clamp(0.0, 1.0);
        let ui_eased = 1.0 - (1.0 - ui_t).powi(2);
        let ui_scale = 1.0 + 0.045 * (ui_eased as f32);
        let ui_alpha = (1.0 - ui_eased).clamp(0.0, 1.0);
        ui.set_scale_and_opacity(ui_scale, ui_alpha);

        let bg_t = (dt / BG_US).clamp(0.0, 1.0);
        let bg_eased = 1.0 - (1.0 - bg_t).powi(3);
        let bg_alpha = (1.0 - bg_eased).clamp(0.0, 1.0);
        for bg in &backdrops {
            bg.set_opacity(bg_alpha);
        }

        if bg_t >= 1.0 {
            tick_done();
            ControlFlow::Break
        } else {
            ControlFlow::Continue
        }
    });
}

fn find_user_avatar_path(username: &str) -> Option<PathBuf> {
    let mut candidates = vec![PathBuf::from("/var/lib/AccountsService/icons").join(username)];
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".face"));
        candidates.push(h.join(".face.icon"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn trigger_shake(widget: &impl IsA<gtk4::Widget>) {
    let widget = widget.as_ref().clone();
    let offsets = [12, -12, 9, -9, 5, -5, 2, 0];
    let step = Rc::new(Cell::new(0usize));
    glib::timeout_add_local(Duration::from_millis(32), move || {
        let idx = step.get();
        if idx >= offsets.len() {
            widget.set_margin_start(0);
            widget.set_margin_end(0);
            return ControlFlow::Break;
        }
        let x = offsets[idx];
        if x >= 0 {
            widget.set_margin_start(x);
            widget.set_margin_end(0);
        } else {
            widget.set_margin_start(0);
            widget.set_margin_end(-x);
        }
        step.set(idx + 1);
        ControlFlow::Continue
    });
}

/// Escala exacta del monitor, también fraccionaria. `scale_factor` la redondea hacia arriba
/// (1,75 → 2) y el fondo se prepararía a un tamaño que no es el de la pantalla.
fn monitor_scale(monitor: &gtk4::gdk::Monitor) -> f64 {
    // GTK 4.14 o posterior; en las anteriores solo existe la entera.
    if monitor.find_property("scale").is_some() {
        monitor.property::<f64>("scale")
    } else {
        f64::from(monitor.scale_factor().max(1))
    }
}

fn build_lock_window(
    app: &Application,
    monitor: Option<&gtk4::gdk::Monitor>,
    is_primary: bool,
    state: &Rc<LockSessionState>,
) {
    let is_greeter = state.mode.is_greeter();
    let window = ApplicationWindow::builder()
        .application(app)
        .title(if is_greeter {
            t("session_lock.greeter_window_title")
        } else {
            t("session_lock.window_title")
        })
        .css_classes(["malus-lock-window"])
        .build();

    let state_close = state.clone();
    window.connect_close_request(move |_| {
        if state_close.unlocked.get() || state_close.mode.is_demo() {
            glib::Propagation::Proceed
        } else {
            glib::Propagation::Stop
        }
    });

    if gtk4_layer_shell::is_supported() {
        info!(
            "Mostrando pantalla {} (principal={}) con Layer::Overlay...",
            if is_greeter { "greeter" } else { "lock" },
            is_primary
        );
        window.init_layer_shell();
        if let Some(monitor) = monitor {
            window.set_monitor(monitor);
        }
        window.set_layer(Layer::Overlay);
        window.set_namespace(if is_greeter {
            "malus-greeter"
        } else {
            "malus-lock"
        });
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Bottom, true);
        window.set_anchor(Edge::Left, true);
        window.set_anchor(Edge::Right, true);
        window.set_keyboard_mode(if is_primary {
            KeyboardMode::Exclusive
        } else {
            KeyboardMode::None
        });
        window.set_exclusive_zone(-1);
    } else {
        if let Some(monitor) = monitor {
            window.set_monitor(monitor);
        }
        window.set_decorated(false);
        window.maximize();
    }

    let (mon_w, mon_h) = monitor
        .map(|m| {
            let g = m.geometry();
            blur_bg::physical_size(g.width(), g.height(), monitor_scale(m))
        })
        .unwrap_or((1920, 1080));

    let root_overlay = Overlay::builder().hexpand(true).vexpand(true).build();

    let asks_name = state.greeter.as_ref().is_some_and(GreeterContext::asks_name);
    let assets = if is_greeter {
        // El fondo de quien entró la última vez también diría quién usa el equipo.
        let initial_user = state
            .selected_greeter_user()
            .filter(|_| !asks_name)
            .map(|u| u.username.as_str());
        blur_bg::build_greeter_wallpaper_assets(mon_w, mon_h, initial_user)
    } else {
        blur_bg::build_lock_wallpaper_assets(mon_w, mon_h)
    };
    if let Some(ref wp) = assets {
        let bg_pic = Picture::builder()
            .paintable(&wp.crisp_texture)
            .content_fit(ContentFit::Cover)
            .hexpand(true)
            .vexpand(true)
            .can_shrink(true)
            .build();
        root_overlay.set_child(Some(&bg_pic));
    }
    if !is_greeter {
        root_overlay.add_overlay(&focus_veil());
    }

    if is_primary {
        // Viñeta inferior sutil estilo Sequoia: solo aparece al despertar el login para dar contraste
        let bottom_scrim = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .can_target(false)
            .opacity(if state.revealed.get() { 1.0 } else { 0.0 })
            .build();
        bottom_scrim.set_draw_func(|_, cr, w, h| {
            let w = w as f64;
            let h = h as f64;
            let grad = gtk4::cairo::LinearGradient::new(0.0, h * 0.55, 0.0, h);
            grad.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.0);
            grad.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.34);
            let _ = cr.set_source(&grad);
            let _ = cr.rectangle(0.0, h * 0.55, w, h * 0.45);
            let _ = cr.fill();
        });
        root_overlay.add_overlay(&bottom_scrim);

        let lock_cfg = LockScreenConfig::load();
        let root_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .valign(Align::Fill)
            .halign(Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["lock-primary-layout"])
            .build();

        // 1. Parte superior: Fecha y Reloj grande (visible desde el inicio)
        let top_clock_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Center)
            .valign(Align::Start)
            .vexpand(true)
            .spacing(2)
            .css_classes(["lock-top-clock"])
            .build();

        let date_label = Label::builder().css_classes(["lock-date"]).build();
        let clock_label = Label::builder().css_classes(["giant-clock"]).build();

        update_lock_time(&clock_label, &date_label);
        fn schedule_lock_clock_tick(clock: Label, date: Label) {
            let delay_secs = glib::DateTime::now_local()
                .map(|now| (60 - now.second().clamp(0, 59)) as u64)
                .unwrap_or(60)
                .max(1);
            glib::timeout_add_local_once(Duration::from_secs(delay_secs), move || {
                if clock.root().is_none() {
                    return;
                }
                update_lock_time(&clock, &date);
                schedule_lock_clock_tick(clock, date);
            });
        }
        schedule_lock_clock_tick(clock_label.clone(), date_label.clone());

        top_clock_box.append(&date_label);
        top_clock_box.append(&clock_label);
        root_box.append(&top_clock_box);

        // 2. Bloque inferior de login: en greeter visible de inmediato; en lock aparece al despertar
        let bottom_login_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Center)
            .valign(Align::End)
            .spacing(6)
            .visible(state.revealed.get())
            .opacity(if state.revealed.get() { 1.0 } else { 0.0 })
            .css_classes(["lock-bottom-login"])
            .build();

        let (initial_username, initial_display_name) = if is_greeter {
            state
                .selected_greeter_user()
                .map(|u| (u.username.clone(), u.display_name.clone()))
                .unwrap_or_else(|| {
                    let u = auth::current_username();
                    (u.clone(), u)
                })
        } else {
            let u = auth::current_username();
            (u.clone(), u)
        };

        let avatar_progress = Rc::new(Cell::new(if state.revealed.get() { 1.0 } else { 0.0 }));
        let avatar_widget = create_animated_avatar_widget(&initial_username, &avatar_progress);
        if state.revealed.get() {
            let end_sz = AVATAR_END_SIZE.round() as i32;
            avatar_widget.set_size_request(end_sz, end_sz);
        }

        let user_label = Label::builder()
            .label(&initial_display_name)
            .css_classes(["username-label"])
            .build();

        // En modo greeter con múltiples usuarios, mostramos una fila seleccionable estilo macOS Login Window.
        let manual_username_entry = Entry::builder()
            .placeholder_text(t("session_lock.greeter_username_placeholder"))
            .css_classes(["greeter-username-entry"])
            .valign(Align::Center)
            .vexpand(false)
            .build();
        let is_user_error = Rc::new(Cell::new(false));
        let manual_username_shell = create_squircle_text_entry_shell(
            &manual_username_entry,
            &is_user_error,
            &root_overlay,
            assets.clone(),
        );
        manual_username_shell.set_visible(false);

        let user_chip_buttons: Rc<RefCell<Vec<Button>>> = Rc::new(RefCell::new(Vec::new()));
        let multi_user_greeter = is_greeter
            && !asks_name
            && state
                .greeter
                .as_ref()
                .is_some_and(|g| g.users.len() >= 2);

        if multi_user_greeter {
            let users_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::Center)
                .valign(Align::Center)
                .spacing(12)
                .css_classes(["greeter-users-row"])
                .build();

            if let Some(ref g) = state.greeter {
                let selected_idx = g.selected_user_idx.get();
                for (idx, u) in g.users.iter().enumerate() {
                    let chip_box = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .halign(Align::Center)
                        .spacing(5)
                        .build();
                    let av = create_avatar_circle(u.avatar_path.as_deref(), 54);
                    let lbl = Label::builder()
                        .label(&u.display_name)
                        .css_classes(["greeter-user-chip-name"])
                        .ellipsize(gtk4::pango::EllipsizeMode::End)
                        .max_width_chars(16)
                        .build();
                    chip_box.append(&av);
                    chip_box.append(&lbl);

                    let chip_btn = Button::builder()
                        .child(&chip_box)
                        .has_frame(false)
                        .css_classes(if idx == selected_idx {
                            ["greeter-user-chip", "greeter-user-chip-active"].as_slice()
                        } else {
                            ["greeter-user-chip"].as_slice()
                        })
                        .build();
                    users_row.append(&chip_btn);
                    user_chip_buttons.borrow_mut().push(chip_btn);
                }

                // Opción discreta «Otro usuario...» para cuentas no listadas
                let other_box = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .halign(Align::Center)
                    .spacing(5)
                    .build();
                let other_av = create_avatar_circle(None, 54);
                let other_lbl = Label::builder()
                    .label(t("session_lock.greeter_other_user"))
                    .css_classes(["greeter-user-chip-name"])
                    .max_width_chars(16)
                    .build();
                other_box.append(&other_av);
                other_box.append(&other_lbl);
                let other_btn = Button::builder()
                    .child(&other_box)
                    .has_frame(false)
                    .css_classes(["greeter-user-chip"])
                    .build();
                users_row.append(&other_btn);
                user_chip_buttons.borrow_mut().push(other_btn);
            }
            bottom_login_box.append(&users_row);
            bottom_login_box.append(&manual_username_shell);
        } else if asks_name {
            manual_username_shell.set_visible(true);
            // La flecha de entrar está solo junto a la contraseña: así quedan los dos campos en columna.
            manual_username_shell.set_margin_end(CONTROL_HEIGHT + 8);
            bottom_login_box.append(&manual_username_shell);
        } else {
            bottom_login_box.append(&avatar_widget);
            bottom_login_box.append(&user_label);
        }

        // 3. Input + Botón squircle (<= 37px) con blur detrás del fondo
        let input_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Center)
            .valign(Align::Center)
            .spacing(8)
            .build();

        let is_error = Rc::new(Cell::new(false));
        let password_entry = PasswordEntry::builder()
            .placeholder_text(if asks_name { t("session_lock.password_placeholder") } else { password_placeholder(&initial_username) })
            .css_classes(["lock-password-entry"])
            .show_peek_icon(true)
            .valign(Align::Center)
            .vexpand(false)
            .build();

        let unlock_spinner = Spinner::builder()
            .spinning(false)
            .width_request(15)
            .height_request(15)
            .build();
        let unlock_arrow = Image::from_icon_name("go-next-symbolic");
        let unlock_btn = Button::builder()
            .child(&unlock_arrow)
            .css_classes(["unlock-btn"])
            .valign(Align::Center)
            .vexpand(false)
            .tooltip_text(if is_greeter {
                t("session_lock.greeter_login_tooltip")
            } else {
                t("session_lock.unlock_tooltip")
            })
            .build();

        let entry_shell =
            create_squircle_entry_shell(&password_entry, &is_error, &root_overlay, assets.clone());
        let btn_shell = create_squircle_button_shell(&unlock_btn, &root_overlay, assets.clone());
        input_row.append(&entry_shell);
        input_row.append(&btn_shell);
        bottom_login_box.append(&input_row);

        let error_label = Label::builder()
            .css_classes(["lock-error-label"])
            .halign(Align::Center)
            .visible(false)
            .build();
        bottom_login_box.append(&error_label);

        let hint_label = Label::builder()
            .css_classes(["lock-hint-label"])
            .halign(Align::Center)
            .visible(false)
            .build();
        bottom_login_box.append(&hint_label);

        let touch_label = Label::builder()
            .css_classes(["lock-hint-label"])
            .halign(Align::Center)
            .visible(false)
            .build();
        bottom_login_box.append(&touch_label);

        let intrusion_label = Label::builder()
            .css_classes(["lock-intrusion-warning"])
            .halign(Align::Center)
            .visible(false)
            .build();
        bottom_login_box.append(&intrusion_label);
        if state.mode == AppMode::Lock {
            let state_open = Rc::downgrade(state);
            root_box.append(&notices::build(&root_overlay, assets.clone(), move || {
                let reveal = state_open.upgrade().and_then(|state| state.reveal_login_cb.borrow().clone());
                if let Some(reveal) = reveal {
                    reveal();
                }
            }));
        }
        if state.mode == AppMode::Lock && lock_cfg.show_live_activities {
            root_box.append(&activities::build(&root_overlay, assets.clone()));
        }
        root_box.append(&bottom_login_box);

        // Conectar selección de usuario en modo greeter multi-usuario
        if multi_user_greeter {
            let chips = user_chip_buttons.borrow().clone();
            let user_count = state.greeter.as_ref().map(|g| g.users.len()).unwrap_or(0);
            for (idx, chip_btn) in chips.iter().enumerate() {
                let st_c = state.clone();
                let chips_all = user_chip_buttons.clone();
                let manual_shell_c = manual_username_shell.clone();
                let manual_entry_c = manual_username_entry.clone();
                let pwd_c = password_entry.clone();
                let err_c = error_label.clone();
                let err_flag_c = is_error.clone();
                let hint_c = hint_label.clone();
                chip_btn.connect_clicked(move |_| {
                    if let Some(ref g) = st_c.greeter {
                        let is_other = idx >= user_count;
                        g.manual_user_mode.set(is_other);
                        if !is_other {
                            g.selected_user_idx.set(idx);
                        }
                        for (i, b) in chips_all.borrow().iter().enumerate() {
                            if i == idx {
                                b.add_css_class("greeter-user-chip-active");
                            } else {
                                b.remove_css_class("greeter-user-chip-active");
                            }
                        }
                        manual_shell_c.set_visible(is_other);
                        err_c.set_visible(false);
                        hint_c.set_visible(false);
                        let user = g.users.get(idx).map_or("", |u| u.username.as_str());
                        pwd_c.set_placeholder_text(Some(password_placeholder(user)));
                        err_flag_c.set(false);
                        pwd_c.set_text("");
                        if is_other {
                            manual_entry_c.grab_focus();
                        } else {
                            pwd_c.grab_focus();
                        }
                    }
                });
            }
        }
        let pwd_next = password_entry.clone();
        manual_username_entry.connect_activate(move |_| {
            pwd_next.grab_focus();
        });
        let (bg, wrong) = (manual_username_shell.child(), is_user_error.clone());
        manual_username_entry.connect_changed(move |_| {
            if wrong.replace(false) {
                if let Some(bg) = &bg {
                    bg.queue_draw();
                }
            }
        });

        // 2b. El mensaje y los botones de apagado: los de quien bloqueó, o los del equipo antes de entrar.
        let (message, shows_power) = match &state.greeter {
            Some(g) => (g.login.message.as_deref(), g.login.power_buttons),
            None => (lock_cfg.effective_lock_message(), lock_cfg.show_power_buttons),
        };
        if let Some(message) = message {
            let msg_lbl = Label::builder()
                .label(message)
                .css_classes(["lock-custom-message"])
                .halign(Align::Center)
                .justify(gtk4::Justification::Center)
                .wrap(true)
                .max_width_chars(68)
                .build();
            root_box.append(&msg_lbl);
        }

        // 2c. Botones Reposo, Reiniciar y Apagar
        let power_bar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Center)
            .valign(Align::End)
            .spacing(28)
            .css_classes(["lock-power-bar"])
            .build();
        if shows_power {
            let make_power_btn = |icon: &str, text: &str, action: &'static str| -> GtkBox {
                let col = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .halign(Align::Center)
                    .spacing(6)
                    .build();
                let btn = Button::builder()
                    .icon_name(icon)
                    .css_classes(["lock-power-circle-btn"])
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .tooltip_text(text)
                    .build();
                let demo_mode = state.mode.is_demo();
                btn.connect_clicked(move |_| {
                    if demo_mode {
                        info!("Modo vista previa greeter: acción de energía '{}' simulada", action);
                    } else {
                        trigger_power_action(action);
                    }
                });
                let lbl = Label::builder()
                    .label(text)
                    .css_classes(["lock-power-label"])
                    .halign(Align::Center)
                    .build();
                col.append(&btn);
                col.append(&lbl);
                col
            };

            power_bar.append(&make_power_btn(
                "weather-clear-night-symbolic",
                t("session_lock.power_sleep"),
                "suspend",
            ));
            power_bar.append(&make_power_btn(
                "system-reboot-symbolic",
                t("session_lock.power_restart"),
                "reboot",
            ));
            power_bar.append(&make_power_btn(
                "system-shutdown-symbolic",
                t("session_lock.power_shutdown"),
                "poweroff",
            ));
            root_box.append(&power_bar);
            // Con el campo de contraseña oculto o desactivado, GTK daría el foco a «Suspender» y un
            // Intro suspendería el equipo. Solo se llega aquí con el teclado pulsando Tab.
            power_bar.set_can_focus(false);
            let pwd_focus = EventControllerFocus::new();
            let bar_focus = power_bar.clone();
            pwd_focus.connect_enter(move |_| bar_focus.set_can_focus(false));
            password_entry.add_controller(pwd_focus);
        }

        let keyboard = glass_card(&screen_keyboard::build(&window), 20.0, root_overlay.downgrade(), assets.clone());
        keyboard.set_margin_top(14);
        root_box.append(&keyboard);
        state.aids.show_keyboard_in(&keyboard);
        let state_say = state.clone();
        window.connect_focus_widget_notify(move |window| {
            let name = gtk4::prelude::GtkWindowExt::focus(window).as_ref().and_then(aids::describe);
            if let Some(name) = name {
                state_say.aids.say(&name);
            }
        });
        let state_say = state.clone();
        error_label.connect_visible_notify(move |label| {
            if label.is_visible() {
                state_say.aids.say(&label.text());
            }
        });

        // Animación estilo Sequoia al despertar: viñeta sutil + resorte orgánico en login y avatar
        let anim_gen = Rc::new(Cell::new(0u64));
        let reveal_login: Rc<dyn Fn()> = {
            let state_rev = state.clone();
            let box_rev = bottom_login_box.clone();
            let scrim_rev = bottom_scrim.clone();
            let avatar_rev = avatar_widget.clone();
            let avatar_prog = avatar_progress.clone();
            let pwd_rev = password_entry.clone();
            let entry_bg = entry_shell.child();
            let btn_bg = btn_shell.child();
            let gen_slot = anim_gen.clone();
            Rc::new(move || {
                if state_rev.revealed.get() {
                    pwd_rev.grab_focus();
                    return;
                }
                state_rev.revealed.set(true);
                box_rev.set_visible(true);
                box_rev.set_opacity(0.0);
                box_rev.set_margin_bottom(0);
                scrim_rev.set_opacity(0.0);
                // Ya, sin esperar a la animación: lo que se teclee mientras tanto va al campo.
                pwd_rev.grab_focus();
                avatar_prog.set(0.0);
                let start_sz = AVATAR_START_SIZE.round() as i32;
                avatar_rev.set_size_request(start_sz, start_sz);

                let gen = gen_slot.get().wrapping_add(1);
                gen_slot.set(gen);
                let start_time: Cell<Option<i64>> = Cell::new(None);
                let gen_tick = gen_slot.clone();
                let scrim_tick = scrim_rev.clone();
                let avatar_tick = avatar_rev.clone();
                let prog_tick = avatar_prog.clone();
                let pwd_tick = pwd_rev.clone();
                let entry_bg_tick = entry_bg.clone();
                let btn_bg_tick = btn_bg.clone();

                box_rev.add_tick_callback(move |b, clock| {
                    const DURATION_US: f64 = 380_000.0;
                    if gen_tick.get() != gen {
                        return ControlFlow::Break;
                    }
                    let now = clock.frame_time();
                    let t0 = match start_time.get() {
                        Some(v) => v,
                        None => {
                            start_time.set(Some(now));
                            now
                        }
                    };
                    let t = ((now - t0) as f64 / DURATION_US).clamp(0.0, 1.0);
                    let spring = sequoia_spring(t);
                    let fade = (1.0 - (1.0 - (t * 1.4).min(1.0)).powi(3)).clamp(0.0, 1.0);

                    b.set_opacity(fade);
                    scrim_tick.set_opacity(fade);
                    let lift = (spring * 14.0).round().max(0.0) as i32;
                    b.set_margin_bottom(lift);

                    // El avatar crece con resorte Sequoia de 38px a 58px
                    let cur_sz = (AVATAR_START_SIZE
                        + (AVATAR_END_SIZE - AVATAR_START_SIZE) * spring)
                        .round()
                        .max(AVATAR_START_SIZE) as i32;
                    avatar_tick.set_size_request(cur_sz, cur_sz);
                    prog_tick.set(spring);
                    avatar_tick.queue_draw();

                    if let Some(ref w) = entry_bg_tick {
                        w.queue_draw();
                    }
                    if let Some(ref w) = btn_bg_tick {
                        w.queue_draw();
                    }

                    if t >= 1.0 {
                        b.set_opacity(1.0);
                        scrim_tick.set_opacity(1.0);
                        b.set_margin_bottom(14);
                        let end_sz = AVATAR_END_SIZE.round() as i32;
                        avatar_tick.set_size_request(end_sz, end_sz);
                        pwd_tick.grab_focus();
                        ControlFlow::Break
                    } else {
                        ControlFlow::Continue
                    }
                });
            })
        };
        *state.reveal_login_cb.borrow_mut() = Some(reveal_login.clone());

        // Presionar en cualquier parte de la pantalla o cualquier tecla despierta el login
        let screen_click = GestureClick::new();
        screen_click.set_button(0);
        let rev_click = reveal_login.clone();
        let state_click = state.clone();
        screen_click.connect_pressed(move |gesture, _, x, y| {
            let on_card = gesture.widget().is_some_and(|window| activities::at(&window, x, y));
            if !state_click.revealed.get() && !on_card {
                rev_click();
            }
        });
        window.add_controller(screen_click);

        let key_ctrl = EventControllerKey::new();
        let rev_key = reveal_login;
        let state_key = state.clone();
        let pwd_key = password_entry.clone();
        let box_key = bottom_login_box.clone();
        let scrim_key = bottom_scrim;
        let chips_key = user_chip_buttons.clone();
        let bar_key = power_bar.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            if !state_key.revealed.get() {
                rev_key();
                return glib::Propagation::Stop;
            }
            // En modo greeter multi-usuario, Alt+Izquierda/Derecha cambia de usuario
            if state_key.mode.is_greeter()
                && mods.contains(gtk4::gdk::ModifierType::ALT_MASK)
                && matches!(key, gtk4::gdk::Key::Left | gtk4::gdk::Key::Right)
            {
                let chips = chips_key.borrow();
                if chips.len() >= 2 {
                    let current = chips
                        .iter()
                        .position(|b| b.has_css_class("greeter-user-chip-active"))
                        .unwrap_or(0);
                    let next = if key == gtk4::gdk::Key::Right {
                        (current + 1) % chips.len()
                    } else {
                        (current + chips.len() - 1) % chips.len()
                    };
                    chips[next].emit_clicked();
                    return glib::Propagation::Stop;
                }
            }
            if key == gtk4::gdk::Key::Escape && !state_key.verifying.get() {
                if state_key.mode.is_greeter() {
                    if !pwd_key.text().is_empty() {
                        pwd_key.set_text("");
                        return glib::Propagation::Stop;
                    }
                    return glib::Propagation::Proceed;
                }
                if pwd_key.text().is_empty() {
                    state_key.revealed.set(false);
                    bar_key.set_can_focus(false);
                    box_key.set_visible(false);
                    box_key.set_opacity(0.0);
                    scrim_key.set_opacity(0.0);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        window.add_controller(key_ctrl);

        let tab_ctrl = EventControllerKey::new();
        tab_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let state_tab = state.clone();
        tab_ctrl.connect_key_pressed(move |_, key, _, _| {
            if state_tab.revealed.get()
                && matches!(key, gtk4::gdk::Key::Tab | gtk4::gdk::Key::ISO_Left_Tab)
            {
                power_bar.set_can_focus(true);
            }
            glib::Propagation::Proceed
        });
        window.add_controller(tab_ctrl);

        // Limpiar el borde de error cuando el usuario vuelve a escribir
        let err_clear = is_error.clone();
        let lbl_clear = error_label.clone();
        let shell_clear = entry_shell.clone();
        let touch_clear = touch_label.clone();
        password_entry.connect_changed(move |entry| {
            if !entry.text().is_empty() {
                touch_clear.set_visible(false);
            }
            // Al fallar se vacía el campo: el aviso se queda hasta que se vuelve a escribir.
            if err_clear.get() && !entry.text().is_empty() {
                err_clear.set(false);
                lbl_clear.set_visible(false);
                if let Some(bg) = shell_clear.child() {
                    bg.queue_draw();
                }
            }
        });

        let app_unlock = app.clone();
        let state_unlock = state.clone();
        let pwd_clone = password_entry.clone();
        let btn_clone = unlock_btn.clone();
        let arrow_clone = unlock_arrow;
        let spin_clone = unlock_spinner;
        let err_lbl_clone = error_label;
        let hint_lbl_clone = hint_label;
        let configured_hint: Option<String> =
            lock_cfg.effective_password_hint().map(str::to_string);
        let intr_lbl_clone = intrusion_label;
        let err_flag_clone = is_error;
        let entry_shell_clone = entry_shell;
        let input_row_clone = input_row;
        let ui_scale_box = scale_fade::ScaleFadeBox::new();
        ui_scale_box.set_child(&root_box);
        let auth_user = initial_username;
        let manual_user_entry_attempt = manual_username_entry.clone();
        let manual_user_err_flag = is_user_error.clone();
        let manual_user_shell_attempt = manual_username_shell.clone();
        let win_attempt = window.clone();
        let ui_attempt = ui_scale_box.clone();

        let update_intrusion_banner: Rc<dyn Fn()> = {
            let st = state_unlock.clone();
            let lbl = intr_lbl_clone.clone();
            Rc::new(move || {
                let intr = st.intrusion.borrow();
                if intr.failed_attempts == 0 {
                    lbl.set_visible(false);
                    return;
                }
                let count_str = intr.failed_attempts.to_string();
                let text = match intr.last_failed_local.as_deref() {
                    Some(ts) => tf(
                        "session_lock.intrusion_banner_with_time",
                        &[("count", &count_str), ("time", ts)],
                    ),
                    None => tf("session_lock.intrusion_banner", &[("count", &count_str)]),
                };
                lbl.set_text(&text);
                lbl.set_visible(true);
            })
        };

        let start_cooldown_countdown: Rc<dyn Fn()> = {
            let st = state_unlock.clone();
            let pwd = pwd_clone.clone();
            let btn = btn_clone.clone();
            let err_lbl = err_lbl_clone.clone();
            let err_flag = err_flag_clone.clone();
            let shell = entry_shell_clone.clone();
            let win = window.downgrade();
            // De esta ventana: si se rehace durante la espera, la nueva necesita su propia cuenta.
            let timer_active = Rc::new(Cell::new(false));
            Rc::new(move || {
                let rem = intrusion::remaining_cooldown_secs(
                    &st.intrusion.borrow(),
                    intrusion::now_unix_secs(),
                );
                if rem == 0 {
                    return;
                }
                pwd.set_sensitive(false);
                btn.set_sensitive(false);
                err_flag.set(true);
                err_lbl.set_text(&tf(
                    "session_lock.cooldown_wait",
                    &[("seconds", &rem.to_string())],
                ));
                err_lbl.set_visible(true);
                if let Some(bg) = shell.child() {
                    bg.queue_draw();
                }

                if timer_active.replace(true) {
                    return;
                }
                let st_t = st.clone();
                let pwd_t = pwd.clone();
                let btn_t = btn.clone();
                let err_lbl_t = err_lbl.clone();
                let err_flag_t = err_flag.clone();
                let shell_t = shell.clone();
                let win_t = win.clone();
                let active_t = timer_active.clone();
                glib::timeout_add_local(Duration::from_secs(1), move || {
                    let closed = win_t.upgrade().is_none_or(|w| !w.is_visible());
                    if st_t.unlocked.get() || closed {
                        active_t.set(false);
                        return ControlFlow::Break;
                    }
                    let rem = intrusion::remaining_cooldown_secs(
                        &st_t.intrusion.borrow(),
                        intrusion::now_unix_secs(),
                    );
                    if rem == 0 {
                        active_t.set(false);
                        err_flag_t.set(false);
                        err_lbl_t.set_visible(false);
                        if !st_t.verifying.get() {
                            pwd_t.set_sensitive(true);
                            btn_t.set_sensitive(true);
                            pwd_t.grab_focus();
                        }
                        if let Some(bg) = shell_t.child() {
                            bg.queue_draw();
                        }
                        return ControlFlow::Break;
                    }
                    err_lbl_t.set_text(&tf(
                        "session_lock.cooldown_wait",
                        &[("seconds", &rem.to_string())],
                    ));
                    ControlFlow::Continue
                });
            })
        };

        update_intrusion_banner();
        start_cooldown_countdown();

        // Contraseña o huella correctas.
        let open_session: Rc<dyn Fn()> = {
            let (app, state, window, ui) = (app.clone(), state.clone(), window.clone(), ui_scale_box.clone());
            Rc::new(move || {
                if state.unlocked.get() {
                    return;
                }
                info!("Desbloqueo autenticado; animando salida del lockscreen...");
                let prev = intrusion::clear_state_at(&intrusion::intrusion_state_path());
                *state.intrusion.borrow_mut() = intrusion::IntrusionState::default();
                if prev.failed_attempts > 0 {
                    gio::spawn_blocking(move || {
                        intrusion::dispatch_intrusion_alert(prev.failed_attempts, prev.last_failed_local.as_deref());
                    });
                }
                animate_unlock_and_quit(&app, &state, &window, &ui);
            })
        };
        if state.mode == AppMode::Lock {
            let (state_touch, open, entry, row, label) =
                (state.clone(), open_session.clone(), pwd_clone.clone(), input_row_clone.clone(), touch_label);
            let plain = password_placeholder(&auth_user);
            state.touch.show_in(Rc::new(move |event| {
                use malus_de_biometrics::Event;
                if state_touch.unlocked.get() {
                    return;
                }
                let listening = !matches!(event, Event::Away | Event::TooMany | Event::Match);
                entry.set_placeholder_text(Some(if listening { t("session_lock.touch_or_password") } else { plain }));
                let said = match event {
                    Event::Match => return open(),
                    Event::NoMatch => Some(t("session_lock.touch_no_match")),
                    Event::TooMany => Some(t("session_lock.touch_too_many")),
                    Event::Retry(_) => Some(t("session_lock.touch_retry")),
                    // Vuelve a escuchar tras una huella equivocada: el aviso se queda.
                    Event::Ready => return,
                    Event::Away => None,
                };
                label.set_visible(said.is_some());
                let Some(said) = said else { return };
                label.set_text(said);
                if let Some(reveal) = state_touch.reveal_login_cb.borrow().as_ref() {
                    reveal();
                }
                if !matches!(event, Event::Retry(_)) {
                    trigger_shake(&row);
                }
            }));
        }

        let attempt_unlock = Rc::new(move || {
            if state_unlock.verifying.get() || state_unlock.unlocked.get() {
                return;
            }
            if !state_unlock.mode.is_greeter() {
                let rem = intrusion::remaining_cooldown_secs(
                    &state_unlock.intrusion.borrow(),
                    intrusion::now_unix_secs(),
                );
                if rem > 0 {
                    start_cooldown_countdown();
                    trigger_shake(&input_row_clone);
                    return;
                }
            }
            let target_username = if let Some(ref g) = state_unlock.greeter {
                if g.manual_user_mode.get() {
                    let typed = manual_user_entry_attempt.text().trim().to_string();
                    if typed.is_empty() {
                        manual_user_err_flag.set(true);
                        err_lbl_clone.set_text(t("session_lock.greeter_empty_username"));
                        err_lbl_clone.set_visible(true);
                        if let Some(bg) = manual_user_shell_attempt.child() {
                            bg.queue_draw();
                        }
                        trigger_shake(&manual_user_shell_attempt);
                        manual_user_entry_attempt.grab_focus();
                        return;
                    }
                    manual_user_err_flag.set(false);
                    typed
                } else {
                    state_unlock
                        .selected_greeter_user()
                        .map(|u| u.username.clone())
                        .unwrap_or_else(|| auth_user.clone())
                }
            } else {
                auth_user.clone()
            };

            let password = pwd_clone.text().to_string();
            if password.is_empty() && target_username != accounts::GUEST {
                err_flag_clone.set(true);
                err_lbl_clone.set_text(t("session_lock.empty_password"));
                err_lbl_clone.set_visible(true);
                if let Some(bg) = entry_shell_clone.child() {
                    bg.queue_draw();
                }
                trigger_shake(&input_row_clone);
                pwd_clone.grab_focus();
                return;
            }

            state_unlock.verifying.set(true);
            pwd_clone.set_sensitive(false);
            btn_clone.set_sensitive(false);
            spin_clone.set_spinning(true);
            btn_clone.set_child(Some(&spin_clone));
            err_lbl_clone.set_visible(false);
            err_flag_clone.set(false);
            if let Some(bg) = entry_shell_clone.child() {
                bg.queue_draw();
            }

            let user = target_username;
            let app_res = app_unlock.clone();
            let state_res = state_unlock.clone();
            let win_res = win_attempt.clone();
            let ui_res = ui_attempt.clone();
            let pwd_res = pwd_clone.clone();
            let btn_res = btn_clone.clone();
            let arrow_res = arrow_clone.clone();
            let spin_res = spin_clone.clone();
            let err_lbl_res = err_lbl_clone.clone();
            let hint_lbl_res = hint_lbl_clone.clone();
            let hint_text_res = configured_hint.clone();
            let err_flag_res = err_flag_clone.clone();
            let shell_res = entry_shell_clone.clone();
            let row_res = input_row_clone.clone();
            let banner_res = update_intrusion_banner.clone();
            let cooldown_res = start_cooldown_countdown.clone();
            let open_res = open_session.clone();

            if let AppMode::Greeter { demo } = state_unlock.mode {
                let selected_session = state_unlock.selected_greeter_session().cloned();
                glib::MainContext::default().spawn_local(async move {
                    let user_for_state = user.clone();
                    let session_id_for_state =
                        selected_session.as_ref().map(|s| s.id.clone());
                    let outcome = gio::spawn_blocking(move || {
                        let mut password = password;
                        let res = if demo {
                            std::thread::sleep(Duration::from_millis(320));
                            if password == "wrong" {
                                greeter::GreeterAuthOutcome::AuthFailed(
                                    t("session_lock.incorrect_password").to_string(),
                                )
                            } else {
                                greeter::GreeterAuthOutcome::SessionStarted
                            }
                        } else if let Some(sock) = greeter::greetd_socket_path() {
                            let session = selected_session.unwrap_or(users::WaylandSessionEntry {
                                id: "malus".to_string(),
                                name: "Malus DE".to_string(),
                                exec_cmd: vec![users::malus_session_command()],
                                desktop_names: Some("Malus;GNOME;".to_string()),
                            });
                            let env = users::build_session_env(&session);
                            // Sin esto, con `pam_fprintd` la contraseña espera a que caduque la huella.
                            let _held = malus_de_biometrics::uses_reader("greetd").then(malus_de_biometrics::hold).flatten();
                            greeter::authenticate_and_start_session(
                                &sock,
                                &user,
                                &password,
                                &session.exec_cmd,
                                &env,
                            )
                        } else {
                            greeter::GreeterAuthOutcome::TransportError(
                                t("session_lock.greeter_connecting_error").to_string(),
                            )
                        };
                        malus_de_common::pam_auth::zeroize_string(&mut password);
                        res
                    })
                    .await;

                    state_res.verifying.set(false);
                    spin_res.set_spinning(false);
                    btn_res.set_child(Some(&arrow_res));

                    match outcome {
                        Ok(greeter::GreeterAuthOutcome::SessionStarted) => {
                            info!(
                                "Inicio de sesión greeter completado para '{}'; cerrando greeter...",
                                user_for_state
                            );
                            if !demo {
                                users::save_greeter_last_state(&users::GreeterLastState {
                                    last_user: Some(user_for_state),
                                    last_session_id: session_id_for_state,
                                });
                            }
                            animate_unlock_and_quit(&app_res, &state_res, &win_res, &ui_res);
                        }
                        Ok(greeter::GreeterAuthOutcome::AuthFailed(_)) => {
                            err_flag_res.set(true);
                            err_lbl_res.set_text(t("session_lock.incorrect_password"));
                            err_lbl_res.set_visible(true);
                            let hint = accounts::PasswordHint::load(&user_for_state);
                            if let Some(hint) = hint.as_ref().and_then(accounts::PasswordHint::visible) {
                                hint_lbl_res.set_text(&tf("session_lock.password_hint", &[("hint", hint)]));
                                hint_lbl_res.set_visible(true);
                            }
                            pwd_res.set_text("");
                            pwd_res.set_sensitive(true);
                            btn_res.set_sensitive(true);
                            if let Some(bg) = shell_res.child() {
                                bg.queue_draw();
                            }
                            trigger_shake(&row_res);
                            pwd_res.grab_focus();
                        }
                        Ok(greeter::GreeterAuthOutcome::TransportError(err)) => {
                            error!("Error de comunicación con greetd: {}", err);
                            err_flag_res.set(true);
                            err_lbl_res.set_text(&err);
                            err_lbl_res.set_visible(true);
                            pwd_res.set_text("");
                            pwd_res.set_sensitive(true);
                            btn_res.set_sensitive(true);
                            if let Some(bg) = shell_res.child() {
                                bg.queue_draw();
                            }
                            trigger_shake(&row_res);
                            pwd_res.grab_focus();
                        }
                        Err(join_err) => {
                            error!("Fallo en tarea greeter: {:?}", join_err);
                            pwd_res.set_sensitive(true);
                            btn_res.set_sensitive(true);
                            pwd_res.grab_focus();
                        }
                    }
                });
                return;
            }

            glib::MainContext::default().spawn_local(async move {
                let auth_result = gio::spawn_blocking(move || {
                    let mut password = password;
                    let res = malus_de_biometrics::verify_password(&user, &password);
                    malus_de_common::pam_auth::zeroize_string(&mut password);
                    res
                })
                .await;

                state_res.verifying.set(false);
                spin_res.set_spinning(false);
                btn_res.set_child(Some(&arrow_res));

                match auth_result {
                    Ok(Ok(true)) => open_res(),
                    Ok(Ok(false)) => {
                        let local_ts = glib::DateTime::now_local()
                            .ok()
                            .and_then(|dt| dt.format("%H:%M:%S").ok())
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        let wait = {
                            let mut intr = state_res.intrusion.borrow_mut();
                            intrusion::record_failed_attempt_at(
                                &intrusion::intrusion_state_path(),
                                &mut intr,
                                intrusion::now_unix_secs(),
                                &local_ts,
                            )
                        };
                        banner_res();
                        err_flag_res.set(true);
                        pwd_res.set_text("");
                        if let Some(ref hint) = hint_text_res {
                            hint_lbl_res.set_text(&tf(
                                "session_lock.password_hint",
                                &[("hint", hint)],
                            ));
                            hint_lbl_res.set_visible(true);
                        }
                        if wait > 0 {
                            cooldown_res();
                        } else {
                            err_lbl_res.set_text(t("session_lock.incorrect_password"));
                            err_lbl_res.set_visible(true);
                            pwd_res.set_sensitive(true);
                            btn_res.set_sensitive(true);
                            if let Some(bg) = shell_res.child() {
                                bg.queue_draw();
                            }
                            pwd_res.grab_focus();
                        }
                        trigger_shake(&row_res);
                    }
                    Ok(Err(err)) => {
                        error!("Error interno de PAM al verificar contraseña: {}", err);
                        err_flag_res.set(true);
                        err_lbl_res.set_text(t("session_lock.pam_auth_error"));
                        err_lbl_res.set_visible(true);
                        pwd_res.set_text("");
                        pwd_res.set_sensitive(true);
                        btn_res.set_sensitive(true);
                        if let Some(bg) = shell_res.child() {
                            bg.queue_draw();
                        }
                        trigger_shake(&row_res);
                        pwd_res.grab_focus();
                    }
                    Err(join_err) => {
                        error!("Fallo en tarea de autenticación PAM: {:?}", join_err);
                        pwd_res.set_sensitive(true);
                        btn_res.set_sensitive(true);
                        pwd_res.grab_focus();
                    }
                }
            });
        });

        let u_btn = attempt_unlock.clone();
        unlock_btn.connect_clicked(move |_| {
            u_btn();
        });

        let u_entry = attempt_unlock;
        password_entry.connect_activate(move |_| {
            u_entry();
        });

        root_overlay.add_overlay(&ui_scale_box);

        // Barra superior minimalista en modo greeter (esquina superior derecha: teclado + selector de sesión si hay >= 2)
        if is_greeter {
            let top_bar = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::End)
                .valign(Align::Start)
                .spacing(8)
                .css_classes(["greeter-top-bar"])
                .build();

            if state.mode.is_demo() {
                top_bar.append(
                    &Label::builder()
                        .label(t("session_lock.greeter_demo_badge"))
                        .css_classes(["greeter-demo-badge"])
                        .valign(Align::Center)
                        .build(),
                );
            }

            // Fuente de entrada: un clic pasa a la siguiente
            let kb_cfg = InputConfig::load();
            let kb_btn = Button::builder()
                .label(&format!("⌨ {}", kb_cfg.layout_short_badge()))
                .css_classes(["greeter-top-pill"])
                .has_frame(false)
                .tooltip_text(t("session_lock.greeter_keyboard_tooltip"))
                .valign(Align::Center)
                .build();
            let kb_click = kb_btn.clone();
            kb_btn.connect_clicked(move |_| {
                let mut cfg = InputConfig::load();
                let Some(next) = keyboard_prefs().neighbour_source(&cfg, true) else {
                    return;
                };
                cfg.keyboard_layout = next.layout.clone();
                cfg.keyboard_variant = next.variant.clone();
                let _ = cfg.save();
                let _ = malus_de_common::ipc::IpcClient::send_command(
                    malus_de_common::ipc::IpcMessage::SetKeyboardLayout {
                        layout: next.layout,
                        variant: next.variant,
                    },
                );
                kb_click.set_label(&format!("⌨ {}", cfg.layout_short_badge()));
            });
            top_bar.append(&kb_btn);

            top_bar.append(&aids_menu(state));

            // Selector discreto de entorno Wayland (solo visible cuando hay 2+ sesiones instaladas)
            if let Some(ref g) = state.greeter {
                if g.sessions.len() >= 2 {
                    let current_name = state
                        .selected_greeter_session()
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| "Malus DE".to_string());
                    let session_menu_btn = MenuButton::builder()
                        .label(&current_name)
                        .css_classes(["greeter-top-pill"])
                        .has_frame(false)
                        .tooltip_text(t("session_lock.greeter_session_tooltip"))
                        .valign(Align::Center)
                        .build();

                    let pop_box = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(3)
                        .build();
                    let popover = Popover::builder()
                        .has_arrow(false)
                        .autohide(true)
                        .css_classes(["greeter-popover"])
                        .child(&pop_box)
                        .build();

                    let item_buttons: Rc<RefCell<Vec<Button>>> = Rc::new(RefCell::new(Vec::new()));
                    let sel_idx = g.selected_session_idx.get();
                    for (idx, sess) in g.sessions.iter().enumerate() {
                        let item_btn = Button::builder()
                            .label(&sess.name)
                            .has_frame(false)
                            .css_classes(if idx == sel_idx {
                                ["greeter-popover-item", "greeter-popover-item-active"].as_slice()
                            } else {
                                ["greeter-popover-item"].as_slice()
                            })
                            .build();
                        pop_box.append(&item_btn);
                        item_buttons.borrow_mut().push(item_btn);
                    }

                    let items_snapshot = item_buttons.borrow().clone();
                    for (idx, btn) in items_snapshot.into_iter().enumerate() {
                        let st_s = state.clone();
                        let menu_btn_c = session_menu_btn.clone();
                        let pop_c = popover.clone();
                        let all_btns = item_buttons.clone();
                        let sess_name = g.sessions[idx].name.clone();
                        btn.connect_clicked(move |_| {
                            if let Some(ref gr) = st_s.greeter {
                                gr.selected_session_idx.set(idx);
                            }
                            menu_btn_c.set_label(&sess_name);
                            for (i, b) in all_btns.borrow().iter().enumerate() {
                                if i == idx {
                                    b.add_css_class("greeter-popover-item-active");
                                } else {
                                    b.remove_css_class("greeter-popover-item-active");
                                }
                            }
                            pop_c.popdown();
                        });
                    }

                    session_menu_btn.set_popover(Some(&popover));
                    top_bar.append(&session_menu_btn);
                }
            }

            root_overlay.add_overlay(&top_bar);
        }

        let focus_initial: gtk4::Widget =
            if asks_name { manual_username_entry.upcast() } else { password_entry.clone().upcast() };
        *state.primary_entry.borrow_mut() = Some(password_entry);
        window.set_child(Some(&root_overlay));
        window.present();
        animate_lock_enter(&window, &root_overlay, Some(&ui_scale_box));
        if state.revealed.get() {
            glib::idle_add_local_once(move || {
                focus_initial.grab_focus();
            });
        }
        state.backdrop_overlays.borrow_mut().push(root_overlay);
    } else {
        // Monitores secundarios: solo wallpaper activo; al tocar cualquier parte despierta el login en el principal
        let sec_click = GestureClick::new();
        sec_click.set_button(0);
        let state_sec = state.clone();
        sec_click.connect_pressed(move |_, _, _, _| {
            if let Some(cb) = state_sec.reveal_login_cb.borrow().as_ref() {
                cb();
            }
        });
        window.add_controller(sec_click);
        window.set_child(Some(&root_overlay));
        window.present();
        animate_lock_enter(&window, &root_overlay, None);
        state.backdrop_overlays.borrow_mut().push(root_overlay);
    }

    state.windows.borrow_mut().push(window);
}

/// El menú de accesibilidad de la ventana de inicio de sesión. Lo que se cambia vale hasta que alguien entra.
fn aids_menu(state: &Rc<LockSessionState>) -> MenuButton {
    let list = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).build();
    for aid in Aid::ALL.into_iter().filter(|aid| aids::Aids::available(*aid)) {
        let check = Image::builder().icon_name("object-select-symbolic").pixel_size(13).build();
        check.set_opacity(f64::from(u8::from(state.aids.has(aid))));
        let row = GtkBox::builder().spacing(8).build();
        row.append(&check);
        row.append(&Label::new(Some(t(aid.title_key()))));
        let item = Button::builder().child(&row).has_frame(false).css_classes(["greeter-popover-item"]).build();
        let state = state.clone();
        item.connect_clicked(move |_| {
            let on = state.aids.flip(aid);
            check.set_opacity(f64::from(u8::from(on)));
        });
        list.append(&item);
    }
    let popover = Popover::builder().has_arrow(false).css_classes(["greeter-popover"]).child(&list).build();
    MenuButton::builder()
        .icon_name("preferences-desktop-accessibility-symbolic")
        .css_classes(["greeter-top-pill"])
        .has_frame(false)
        .tooltip_text(t("aids.menu"))
        .valign(Align::Center)
        .popover(&popover)
        .build()
}

fn format_localized_lock_date(weekday: i32, day: i32, month: i32) -> String {
    let weekday_key = match weekday {
        1 => "session_lock.weekday_mon",
        2 => "session_lock.weekday_tue",
        3 => "session_lock.weekday_wed",
        4 => "session_lock.weekday_thu",
        5 => "session_lock.weekday_fri",
        6 => "session_lock.weekday_sat",
        _ => "session_lock.weekday_sun",
    };
    let month_key = match month {
        1 => "session_lock.month_jan",
        2 => "session_lock.month_feb",
        3 => "session_lock.month_mar",
        4 => "session_lock.month_apr",
        5 => "session_lock.month_may",
        6 => "session_lock.month_jun",
        7 => "session_lock.month_jul",
        8 => "session_lock.month_aug",
        9 => "session_lock.month_sep",
        10 => "session_lock.month_oct",
        11 => "session_lock.month_nov",
        _ => "session_lock.month_dec",
    };
    let day_str = day.to_string();
    tf(
        "session_lock.date_format",
        &[
            ("weekday", t(weekday_key)),
            ("day", &day_str),
            ("month", t(month_key)),
        ],
    )
}

fn update_lock_time(clock: &Label, date: &Label) {
    if let Ok(now) = glib::DateTime::now_local() {
        if let Ok(c) = now.format("%H:%M") {
            clock.set_text(&c);
        }
        let d = format_localized_lock_date(now.day_of_week(), now.day_of_month(), now.month());
        date.set_text(&d);
    }
}

#[cfg(test)]
mod lockscreen_tests {
    use super::{
        AVATAR_END_SIZE, AVATAR_START_SIZE, CONTROL_HEIGHT, LOCK_CSS, MAX_CONTROL_HEIGHT,
        SQUIRCLE_EXPONENT,
    };

    #[test]
    fn sequoia_spring_has_gentle_overshoot_and_settles_at_one() {
        assert_eq!(super::sequoia_spring(0.0), 0.0);
        assert_eq!(super::sequoia_spring(1.0), 1.0);
        let peak = (1..100)
            .map(|i| super::sequoia_spring(i as f64 / 100.0))
            .fold(0.0_f64, f64::max);
        assert!(peak > 1.0 && peak < 1.15);
    }

    #[test]
    fn input_and_button_height_do_not_exceed_37px() {
        assert!(CONTROL_HEIGHT <= MAX_CONTROL_HEIGHT);
        assert_eq!(MAX_CONTROL_HEIGHT, 37);
        assert!(AVATAR_END_SIZE > AVATAR_START_SIZE);
        assert!((SQUIRCLE_EXPONENT - 4.2).abs() < 1e-6);
        assert!(LOCK_CSS.contains("max-height: 37px;"));
    }

    #[test]
    fn parses_lock_greeter_and_demo_cli_modes() {
        assert_eq!(super::parse_app_mode_from_args([""; 0]), super::AppMode::Lock);
        assert_eq!(
            super::parse_app_mode_from_args(["--greeter"]),
            super::AppMode::Greeter { demo: false }
        );
        assert_eq!(
            super::parse_app_mode_from_args(["--greeter", "--demo"]),
            super::AppMode::Greeter { demo: true }
        );
    }
}

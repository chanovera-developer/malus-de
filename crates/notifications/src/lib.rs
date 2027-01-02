mod center;
mod delivery;
mod desktop;
mod focus;
mod gallery;
mod gist;
mod habits;
mod history;
mod lock;
mod stage;
mod shelf_widget;
mod widget_editor;
mod widget_menu;
mod widget_store;

use anyhow::Result;
use glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DrawingArea,
    EventControllerMotion, GestureClick, Image, Label, Orientation, Overlay,
};
use center::{Center, CenterEvent};
use delivery::{Delivery, Screen};
use malus_de_common::config::{AppNotificationRule, NotificationsConfig};
use malus_de_widgets::paint::Action as WidgetAction;
use habits::Habits;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use history::{
    extract_hint_image, format_current_hhmm, grouped, parse_notification_actions, resolve_expire_timeout_ms,
    should_hide_preview, thread_of, NotificationAction, NotificationGroup, NotificationHistory, NotificationImage,
    NotificationRecord, INLINE_REPLY_ACTION,
};
use libadwaita as adw;
use malus_de_common::focus::FocusConfig;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{
    connect_ipc_socket, send_ipc_message, GlassMaterial, GlassRegion, IpcMessage, NotificationBannerGlass,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tracing::info;
use zbus::zvariant::Value;

static NOTIFICATION_COUNTER: AtomicU32 = AtomicU32::new(1);

// 8 px de margen superior/izquierdo reservados para el botón circular ✕ que sobresale de la esquina.
// El radio (44 px) y exponente squircle (4.2) coinciden exactamente con `NOTIFICATION_CORNER_RADIUS` / `NOTIFICATION_CORNER_EXPONENT` del compositor.
const CLOSE_OVERHANG_PX: i32 = 8;
/// De los botones de una burbuja a sus bordes y al divisor.
const ACTIONS_INSET: i32 = 12;
/// Del texto al divisor.
const ACTIONS_GAP: i32 = 8;
const CARD_SQUIRCLE_RADIUS: f64 = 44.0;

const BANNER_TOP_BASE: i32 = 34;
const BANNER_RIGHT_MARGIN: i32 = 14;
const BANNER_STACK_GAP: i32 = 10;
const BANNER_DEFAULT_WIDTH: i32 = 380;
const BANNER_DEFAULT_HEIGHT: i32 = 96;
const BANNER_TITLE_MAX_LINES: i32 = 2;
const BANNER_BODY_MAX_LINES: i32 = 3;
const CENTER_BODY_MAX_LINES: i32 = 4;
const NOTIF_TITLE_MAX_CHARS: usize = 120;
const NOTIF_BODY_MAX_CHARS: usize = 260;
const BANNER_OFFSCREEN_START_RIGHT: f64 = -410.0;
const ANIM_SPEED_SLIDE_IN: f64 = 15.0;
const ANIM_SPEED_SLIDE_OUT: f64 = 16.0;
const ANIM_SPEED_REFLOW: f64 = 14.0;
const ANIM_EPSILON_PX: f64 = 0.65;
// Coincide con `BLACK_HOLE_DURATION` (680 ms) del compositor para que los globos inferiores
// esperen a que termine el efecto Agujero Negro antes de deslizarse hacia arriba.
const BLACK_HOLE_SLOT_HOLD_MS: u64 = 660;
/// Lo que tarda el relleno recuperado en llegar a la pantalla (unos fotogramas).
const SOLID_REPAINT: Duration = Duration::from_millis(60);
/// Opacidad de ese relleno: el tono medio del cristal.
const SOLID_FILL: f64 = 0.80;

struct BannerEntry {
    id: u32,
    group_key: String,
    grouped_ids: Vec<u32>,
    window: Option<ApplicationWindow>,
    bg: Option<DrawingArea>,
    /// Pinta su relleno aunque el cristal lo ponga el compositor (ver [`close_into_black_hole`]).
    solid: Rc<Cell<bool>>,
    held_card_height: i32,
    current_top: f64,
    target_top: f64,
    last_applied_top: i32,
    current_right: f64,
    target_right: f64,
    last_applied_right: i32,
    closing_slide_out: bool,
    slot_hold_until: Option<Instant>,
}

thread_local! {
    static NOTIF_HOLD_GUARD: RefCell<Option<gio::ApplicationHoldGuard>> =
        const { RefCell::new(None) };
    static NOTIF_THEME_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static NOTIF_GLASS_MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> =
        const { RefCell::new(None) };
    static NOTIF_DARK_ACTIVE: Cell<bool> = const { Cell::new(false) };
    /// Último cristal de los globos que recibió el compositor.
    static BANNER_GLASS_SENT: RefCell<Vec<NotificationBannerGlass>> = const { RefCell::new(Vec::new()) };
    /// El compositor recibe los avisos: sin él, el globo se quedaría sin fondo.
    static BANNER_GLASS_REACHABLE: Cell<bool> = const { Cell::new(true) };
    static SCREEN: Cell<Screen> = const { Cell::new(Screen { locked: false, off: false, shared: false }) };
    /// Desde cuándo no hay nadie delante (segundos Unix): lo que llega desde entonces está en la pantalla bloqueada.
    static AWAY_SINCE: Cell<Option<i64>> = const { Cell::new(None) };
    /// Lo que se enseña en la pantalla bloqueada.
    static ON_LOCK_SCREEN: lock::Shown = lock::Shown::default();
    /// El aviso que se tocó con la sesión bloqueada: se abre al desbloquear.
    static OPEN_LATER: Cell<Option<u32>> = const { Cell::new(None) };
    static ACTIVE_BANNERS: RefCell<Vec<BannerEntry>> = const { RefCell::new(Vec::new()) };
    static NOTIFICATION_HISTORY: RefCell<NotificationHistory> =
        RefCell::new(NotificationHistory::default());
    /// La app con la ventana activa, para el widget de Tiempo en pantalla.
    static ACTIVE_APP: RefCell<Option<String>> = const { RefCell::new(None) };
    static RUNNING_APPS_CACHE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DBUS_SIGNAL_TX: RefCell<Option<async_channel::Sender<DbusSignalCmd>>> =
        const { RefCell::new(None) };
    static ANIM_RUNNING: Cell<bool> = const { Cell::new(false) };
    static ANIM_LAST_TICK: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[derive(Debug, Clone)]
enum DbusSignalCmd {
    ActionInvoked { id: u32, action_key: String },
    NotificationClosed { id: u32, reason: u32 },
    /// Respuesta rápida (extensión `inline-reply` de KDE).
    Replied { id: u32, text: String },
    /// Las apps pueden querer saber si hay un enfoque.
    FocusChanged,
    /// Ha cambiado lo que se enseña en la pantalla bloqueada.
    LockScreenChanged,
}

fn build_notification_theme_css(dark: bool) -> String {
    if dark {
        r#"
.notif-title {
    color: rgba(255, 255, 255, 0.95);
}
.notif-body,
.notif-meta-time {
    color: rgba(235, 238, 246, 0.86);
}
.notif-app-icon,
button.notif-close-btn,
button.notif-close-btn image {
    color: rgba(255, 255, 255, 0.95);
}
button.notif-close-btn {
    background-color: rgba(52, 54, 64, 0.92);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.36);
}
button.notif-close-btn:hover {
    background-color: rgba(72, 75, 88, 0.96);
}
button.notif-close-btn:active {
    background-color: rgba(40, 42, 50, 0.96);
}
button.notif-action-btn {
    color: rgba(255, 255, 255, 0.95);
    background-color: rgba(255, 255, 255, 0.14);
}
button.notif-action-btn:hover {
    background-color: rgba(255, 255, 255, 0.20);
}
button.notif-action-btn:active {
    background-color: rgba(255, 255, 255, 0.26);
}
button.notif-stack-pill {
    background-color: rgba(255, 255, 255, 0.14);
    color: rgba(255, 255, 255, 0.95);
}
button.notif-stack-pill:hover {
    background-color: rgba(255, 255, 255, 0.22);
}
.notif-actions-sep {
    background-color: rgba(255, 255, 255, 0.14);
}
"#
        .to_string()
    } else {
        r#"
.notif-title {
    color: rgba(14, 16, 22, 0.94);
}
.notif-body,
.notif-meta-time {
    color: rgba(18, 20, 26, 0.86);
}
.notif-app-icon,
button.notif-close-btn,
button.notif-close-btn image {
    color: rgba(14, 16, 22, 0.94);
}
button.notif-close-btn {
    background-color: rgba(236, 240, 248, 0.94);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.16);
}
button.notif-close-btn:hover {
    background-color: rgba(248, 250, 255, 0.98);
}
button.notif-close-btn:active {
    background-color: rgba(218, 224, 236, 0.96);
}
button.notif-action-btn {
    color: rgba(14, 16, 22, 0.92);
    background-color: rgba(0, 0, 0, 0.15);
}
button.notif-action-btn:hover {
    background-color: rgba(0, 0, 0, 0.20);
}
button.notif-action-btn:active {
    background-color: rgba(0, 0, 0, 0.26);
}
button.notif-stack-pill {
    background-color: rgba(14, 18, 28, 0.08);
    color: rgba(14, 16, 22, 0.92);
}
button.notif-stack-pill:hover {
    background-color: rgba(14, 18, 28, 0.14);
}
.notif-actions-sep {
    background-color: rgba(14, 16, 22, 0.12);
}
"#
        .to_string()
    }
}

fn apply_notification_theme_now(dark_override: Option<bool>) {
    let dark = dark_override.unwrap_or_else(malus_de_common::config::is_dark_mode_active);
    NOTIF_DARK_ACTIVE.with(|c| c.set(dark));

    let css = build_notification_theme_css(dark);
    NOTIF_THEME_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
    redraw_banners();
    if let Some(center) = notification_center() {
        center.set_dark(dark);
    }
    gallery::sync_theme(dark);
    desktop::redraw();
    malus_de_widgets::draw::forget_icons();
    malus_de_widgets::view::redraw_all();
}

fn redraw_banners() {
    ACTIVE_BANNERS.with(|cell| {
        for bg in cell.borrow().iter().filter_map(|entry| entry.bg.as_ref()) {
            bg.queue_draw();
        }
    });
}

/// El relleno, el filo y la sombra de los globos los dibuja el compositor.
fn compositor_draws_banners() -> bool {
    center::compositor_glass()
        && BANNER_GLASS_REACHABLE.get()
        && !malus_de_common::config::load_reduce_transparency()
}

/// Tarjetas de un globo cuya ventana mide `w` × `h`, con `behind` tarjetas apiladas detrás: de la de
/// más atrás a la de delante, como rectángulo y radio.
fn banner_cards(w: i32, h: i32, behind: usize) -> Vec<([i32; 4], f64)> {
    let behind = behind.min(2) as i32;
    let cw = w - CLOSE_OVERHANG_PX;
    let ch = h - CLOSE_OVERHANG_PX - behind * 5;
    if cw <= 4 || ch <= 4 {
        return Vec::new();
    }
    (0..=behind)
        .rev()
        .filter(|depth| *depth == 0 || cw > depth * 16 + 16)
        .map(|depth| {
            let rect = [CLOSE_OVERHANG_PX + depth * 8, CLOSE_OVERHANG_PX + depth * 5, cw - depth * 16, ch];
            let radius = if depth == 0 { CARD_SQUIRCLE_RADIUS } else { (CARD_SQUIRCLE_RADIUS - depth as f64 * 4.0).max(20.0) };
            (rect, radius)
        })
        .collect()
}

/// Anuncia al compositor el cristal de los globos a la vista, si ha cambiado.
fn sync_banner_glass() {
    let draws = compositor_draws_banners();
    let banners: Option<Vec<NotificationBannerGlass>> = ACTIVE_BANNERS.with(|cell| {
        let list = cell.try_borrow().ok()?;
        let glass = list.iter().filter(|_| draws).filter_map(|entry| {
            let (win, bg) = (entry.window.as_ref()?, entry.bg.as_ref()?);
            let surface = malus_de_ui::bubble::wayland_surface_id(win)?;
            let fade = (1.0 - win.opacity()) as f32;
            let regions: Vec<GlassRegion> = banner_cards(bg.width(), bg.height(), entry.grouped_ids.len().saturating_sub(1))
                .into_iter()
                .map(|([x, y, width, height], radius)| GlassRegion {
                    x,
                    y,
                    width,
                    height,
                    radius: radius as f32,
                    fade,
                    material: GlassMaterial::Card,
                    ..Default::default()
                })
                .collect();
            (!regions.is_empty()).then_some(NotificationBannerGlass { surface, regions })
        });
        Some(glass.collect())
    });
    let Some(banners) = banners else { return };
    if BANNER_GLASS_SENT.with(|sent| *sent.borrow() == banners) {
        return;
    }
    let msg = IpcMessage::SetNotificationBannerGlass { banners: banners.clone() };
    if send_ipc_message(&msg).is_ok() {
        BANNER_GLASS_SENT.set(banners);
    } else if BANNER_GLASS_REACHABLE.replace(false) {
        BANNER_GLASS_SENT.take();
        // Puede llamarse mientras se dibuja uno de ellos.
        glib::idle_add_local_once(redraw_banners);
    }
}

/// Normaliza saltos de línea vacíos y acota el texto de una notificación en líneas y caracteres
/// para evitar globos o tarjetas desproporcionadamente altos cuando una app envía bloques largos.
fn compact_notification_text(raw: &str, max_lines: usize, max_chars: usize) -> String {
    let mut kept_lines: Vec<&str> = Vec::new();
    let mut truncated = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if kept_lines.len() >= max_lines.max(1) {
            truncated = true;
            break;
        }
        kept_lines.push(trimmed);
    }

    let mut out = kept_lines.join("\n");
    if max_chars > 0 && out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect();
        truncated = true;
    }

    if truncated {
        let trimmed_end = out.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | '…'));
        let mut with_ellipsis = trimmed_end.to_string();
        if !with_ellipsis.is_empty() {
            with_ellipsis.push('…');
        }
        out = with_ellipsis;
    }

    out
}

fn step_damped(current: f64, target: f64, dt_secs: f64, speed: f64) -> f64 {
    let diff = target - current;
    if diff.abs() <= ANIM_EPSILON_PX {
        return target;
    }
    let alpha = 1.0 - (-dt_secs.clamp(0.001, 0.05) * speed).exp();
    let next = current + diff * alpha;
    if (target - next).abs() <= ANIM_EPSILON_PX {
        target
    } else {
        next
    }
}

fn entry_card_height(entry: &BannerEntry) -> i32 {
    if let Some(ref win) = entry.window {
        let h = win.height();
        if h > CLOSE_OVERHANG_PX + 20 {
            return (h - CLOSE_OVERHANG_PX).max(60);
        }
    }
    entry
        .held_card_height
        .max((BANNER_DEFAULT_HEIGHT - CLOSE_OVERHANG_PX).max(60))
}

fn recompute_banner_targets_locked(list: &mut [BannerEntry]) {
    let mut y = BANNER_TOP_BASE;
    for entry in list.iter_mut() {
        let card_h = entry_card_height(entry);
        entry.held_card_height = card_h;
        if entry.window.is_some() && !entry.closing_slide_out {
            entry.target_top = y as f64;
        }
        y += card_h + BANNER_STACK_GAP;
    }
}

fn recompute_banner_targets() {
    ACTIVE_BANNERS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|entry| {
            entry.slot_hold_until.is_some()
                || entry
                    .window
                    .as_ref()
                    .is_some_and(|w| w.is_visible() || !entry.closing_slide_out)
        });
        recompute_banner_targets_locked(&mut list);
    });
    ensure_animation_loop();
}

fn ensure_animation_loop() {
    let already = ANIM_RUNNING.with(|c| {
        if c.get() {
            true
        } else {
            c.set(true);
            false
        }
    });
    if already {
        return;
    }
    ANIM_LAST_TICK.with(|t| t.set(Some(Instant::now())));

    glib::timeout_add_local(Duration::from_millis(16), || {
        let now = Instant::now();
        let dt = ANIM_LAST_TICK.with(|t| {
            let prev = t.get().unwrap_or(now);
            t.set(Some(now));
            now.saturating_duration_since(prev)
                .as_secs_f64()
                .clamp(0.004, 0.05)
        });

        let mut to_close: Vec<ApplicationWindow> = Vec::new();
        let mut any_animating = false;

        ACTIVE_BANNERS.with(|cell| {
            let mut list = cell.borrow_mut();

            let before_len = list.len();
            list.retain(|entry| {
                if let Some(until) = entry.slot_hold_until {
                    now < until
                } else {
                    true
                }
            });
            if list.len() != before_len {
                any_animating = !list.is_empty();
            }

            recompute_banner_targets_locked(&mut list);

            let supported = gtk4_layer_shell::is_supported();
            let mut finished_ids: Vec<u32> = Vec::new();

            for entry in list.iter_mut() {
                if entry.slot_hold_until.is_some() {
                    any_animating = true;
                    continue;
                }
                let Some(ref win) = entry.window else {
                    continue;
                };

                let speed_x = if entry.closing_slide_out {
                    ANIM_SPEED_SLIDE_OUT
                } else {
                    ANIM_SPEED_SLIDE_IN
                };
                entry.current_right =
                    step_damped(entry.current_right, entry.target_right, dt, speed_x);
                entry.current_top =
                    step_damped(entry.current_top, entry.target_top, dt, ANIM_SPEED_REFLOW);

                let desired_right = entry.current_right.round() as i32;
                let desired_top = entry.current_top.round() as i32;

                if supported {
                    if desired_right != entry.last_applied_right {
                        win.set_margin(Edge::Right, desired_right);
                        entry.last_applied_right = desired_right;
                    }
                    if desired_top != entry.last_applied_top {
                        win.set_margin(Edge::Top, desired_top);
                        entry.last_applied_top = desired_top;
                    }
                }

                let offscreen_x = if entry.closing_slide_out {
                    entry.target_right
                } else {
                    BANNER_OFFSCREEN_START_RIGHT
                };
                let span = (BANNER_RIGHT_MARGIN as f64 - offscreen_x).max(1.0);
                let progress = ((entry.current_right - offscreen_x) / span).clamp(0.0, 1.0);
                win.set_opacity(progress.powf(0.55));

                let settled_x = (entry.current_right - entry.target_right).abs() <= ANIM_EPSILON_PX;
                let settled_y = (entry.current_top - entry.target_top).abs() <= ANIM_EPSILON_PX;

                if entry.closing_slide_out && settled_x {
                    finished_ids.push(entry.id);
                    to_close.push(win.clone());
                } else if !settled_x || !settled_y {
                    any_animating = true;
                }
            }

            if !finished_ids.is_empty() {
                list.retain(|entry| !finished_ids.contains(&entry.id));
                recompute_banner_targets_locked(&mut list);
                if !list.is_empty() {
                    any_animating = true;
                }
            }
        });

        for win in to_close {
            win.close();
        }
        sync_banner_glass();

        if any_animating {
            ControlFlow::Continue
        } else {
            ANIM_RUNNING.with(|c| c.set(false));
            ANIM_LAST_TICK.with(|t| t.set(None));
            ControlFlow::Break
        }
    });
}

fn begin_slide_out_close(id: u32) {
    let triggered = ACTIVE_BANNERS.with(|cell| {
        let mut list = cell.borrow_mut();
        let mut found = false;
        for entry in list.iter_mut() {
            if (entry.id == id || entry.grouped_ids.contains(&id))
                && !entry.closing_slide_out
                && entry.window.is_some()
            {
                let w = entry
                    .window
                    .as_ref()
                    .map(|win| win.width().max(BANNER_DEFAULT_WIDTH))
                    .unwrap_or(BANNER_DEFAULT_WIDTH);
                entry.closing_slide_out = true;
                entry.target_right = -(w + 48) as f64;
                found = true;
                break;
            }
        }
        found
    });
    if triggered {
        ensure_animation_loop();
    }
}

fn close_banner_immediately(id: u32, hold_slot_for_black_hole: bool) {
    let target = ACTIVE_BANNERS.with(|cell| {
        let mut list = cell.borrow_mut();
        if let Some(pos) = list
            .iter()
            .position(|entry| entry.id == id || entry.grouped_ids.contains(&id))
        {
            if hold_slot_for_black_hole {
                let card_h = entry_card_height(&list[pos]);
                list[pos].held_card_height = card_h;
                list[pos].bg = None;
                list[pos].closing_slide_out = true;
                list[pos].slot_hold_until =
                    Some(Instant::now() + Duration::from_millis(BLACK_HOLE_SLOT_HOLD_MS));
                list[pos].window.take()
            } else {
                let removed = list.remove(pos);
                recompute_banner_targets_locked(&mut list);
                removed.window
            }
        } else {
            None
        }
    });
    if let Some(win) = target {
        win.close();
        ensure_animation_loop();
    }
}

/// Cierra el globo con el efecto Agujero Negro. El compositor deforma lo último que pintó el globo, y
/// el cristal no es suyo: antes recupera su relleno, para que no se vaya solo el texto.
fn close_into_black_hole(id: u32) {
    let repainting = compositor_draws_banners()
        && ACTIVE_BANNERS.with(|cell| {
            let list = cell.borrow();
            let entry = list.iter().find(|e| e.id == id && e.window.is_some());
            entry.and_then(|e| Some((e, e.bg.as_ref()?))).is_some_and(|(e, bg)| {
                e.solid.set(true);
                bg.queue_draw();
                true
            })
        });
    if repainting {
        glib::timeout_add_local_once(SOLID_REPAINT, move || close_banner_immediately(id, true));
    } else {
        close_banner_immediately(id, true);
    }
}

fn close_banners_for_group(group_key: &str) {
    let windows: Vec<ApplicationWindow> = ACTIVE_BANNERS.with(|cell| {
        let mut list = cell.borrow_mut();
        let mut closed = Vec::new();
        list.retain_mut(|entry| {
            if entry.group_key == group_key {
                if let Some(w) = entry.window.take() {
                    closed.push(w);
                }
                false
            } else {
                true
            }
        });
        recompute_banner_targets_locked(&mut list);
        closed
    });
    for win in windows {
        win.close();
    }
    ensure_animation_loop();
}

pub struct NotificationServer {
    sender: async_channel::Sender<NotificationEvent>,
    gate: focus::Gate,
}

#[derive(Debug, Clone)]
pub enum NotificationEvent {
    Arrived {
        msg: NotificationMsg,
        record: NotificationRecord,
    },
    Close(u32),
    ThemeChanged(bool),
    RunningAppsChanged(Vec<String>),
    ActiveApp(Option<String>),
    EditWidgets,
    /// Lo mismo, desde el escritorio.
    EditDesktopWidgets,
    /// Han cambiado los ajustes de Escritorio y Dock.
    DesktopConfigChanged,
    /// Se ha abierto una ventana con «Editar widgets» a la vista.
    EndWidgetEditing,
    ToggleCenter,
    HideCenter,
    SessionLockChanged(bool),
    /// No hay nadie delante de las pantallas, o ha vuelto.
    DisplaysOff(bool),
    /// Se graba o se comparte la pantalla.
    ScreenShared(bool),
    /// Se ha tocado un aviso en la pantalla bloqueada.
    FromLock(lock::Request),
    LanguageChanged,
    /// Si el compositor dibuja el cristal de las tarjetas.
    CompositorGlass(bool),
}

#[derive(Debug, Clone)]
pub struct NotificationMsg {
    pub id: u32,
    pub group_key: String,
    pub desktop_entry: String,
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub sound: bool,
    pub has_default_action: bool,
    pub actions: Vec<NotificationAction>,
    pub image: Option<NotificationImage>,
    pub expire_timeout: i32,
    /// La app no quiere que quede en la lista.
    pub transient: bool,
    pub urgent: bool,
}

fn has_default_notification_action(actions: &[String]) -> bool {
    actions
        .chunks(2)
        .any(|pair| pair.first().is_some_and(|key| key == "default"))
}

fn normalize_app_token(raw: &str) -> String {
    raw.trim()
        .strip_prefix("application://")
        .unwrap_or(raw.trim())
        .trim_end_matches(".desktop")
        .trim()
        .to_ascii_lowercase()
}

fn resolve_target_running_app(
    running_apps: &[String],
    desktop_entry: &str,
    app_name: &str,
    app_icon: &str,
) -> Option<String> {
    let raw_candidates = [desktop_entry, app_name, app_icon];
    let mut normalized_candidates: Vec<String> = Vec::new();
    let mut push_unique = |val: String| {
        if val.len() >= 2 && !normalized_candidates.iter().any(|c| c == &val) {
            normalized_candidates.push(val);
        }
    };

    for raw in raw_candidates {
        let norm = normalize_app_token(raw);
        if norm.is_empty() || norm.starts_with('/') {
            continue;
        }
        push_unique(norm.clone());
        if let Some(last_dot) = norm.rsplit('.').next() {
            if last_dot.len() >= 3 && last_dot != "desktop" {
                push_unique(last_dot.to_string());
            }
        }
        let dashed = norm.replace(' ', "-");
        if dashed != norm {
            push_unique(dashed);
        }
    }

    for cand in &normalized_candidates {
        if let Some(found) = running_apps
            .iter()
            .find(|r| normalize_app_token(r) == *cand)
        {
            return Some(found.clone());
        }
    }

    for cand in &normalized_candidates {
        if cand.len() < 3 {
            continue;
        }
        if let Some(found) = running_apps.iter().find(|r| {
            let r_norm = normalize_app_token(r);
            r_norm.len() >= 3 && (r_norm.contains(cand.as_str()) || cand.contains(r_norm.as_str()))
        }) {
            return Some(found.clone());
        }
    }

    None
}

fn launch_desktop_app_for_notification(desktop_entry: &str, app_name: &str, app_icon: &str) -> bool {
    let mut lookup_ids: Vec<String> = Vec::new();
    for raw in [desktop_entry, app_name, app_icon] {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('/') {
            continue;
        }
        let norm = normalize_app_token(trimmed);
        for cand in [
            format!("{trimmed}.desktop"),
            format!("{norm}.desktop"),
            trimmed.to_string(),
        ] {
            if !lookup_ids.contains(&cand) {
                lookup_ids.push(cand);
            }
        }
    }

    for cand in &lookup_ids {
        if let Some(info) = gio::DesktopAppInfo::new(cand) {
            if info.launch(&[], gio::AppLaunchContext::NONE).is_ok() {
                info!("🚀 Aplicación lanzada desde notificación: {}", info.name());
                return true;
            }
        }
    }

    let targets: Vec<String> = [desktop_entry, app_name, app_icon]
        .into_iter()
        .map(normalize_app_token)
        .filter(|s| s.len() >= 3 && !s.starts_with('/'))
        .collect();
    if targets.is_empty() {
        return false;
    }

    for app_info in gio::AppInfo::all() {
        let id_norm = app_info
            .id()
            .map(|id| normalize_app_token(&id))
            .unwrap_or_default();
        let name_norm = normalize_app_token(&app_info.name());
        let matches = targets.iter().any(|t| {
            id_norm == *t
                || name_norm == *t
                || (!id_norm.is_empty()
                    && (id_norm.contains(t.as_str()) || t.contains(id_norm.as_str())))
                || (!name_norm.is_empty() && name_norm == *t)
        });
        if matches && app_info.launch(&[], gio::AppLaunchContext::NONE).is_ok() {
            info!(
                "🚀 Aplicación lanzada desde notificación (AppInfo): {}",
                app_info.name()
            );
            return true;
        }
    }

    false
}

fn emit_dbus_signal(cmd: DbusSignalCmd) {
    DBUS_SIGNAL_TX.with(|cell| {
        if let Some(tx) = cell.borrow().as_ref() {
            let _ = tx.send_blocking(cmd);
        }
    });
}

fn emit_dbus_action(notif_id: u32, action_key: &str) {
    emit_dbus_signal(DbusSignalCmd::ActionInvoked {
        id: notif_id,
        action_key: action_key.to_string(),
    });
}

fn emit_dbus_closed(notif_id: u32, reason: u32) {
    emit_dbus_signal(DbusSignalCmd::NotificationClosed { id: notif_id, reason });
}

fn activate_notification_source_app(
    notif_id: u32,
    desktop_entry: &str,
    app_name: &str,
    app_icon: &str,
    has_default_action: bool,
) {
    if has_default_action {
        emit_dbus_action(notif_id, "default");
    }

    let running = RUNNING_APPS_CACHE.with(|cell| cell.borrow().clone());
    if let Some(running_id) =
        resolve_target_running_app(&running, desktop_entry, app_name, app_icon)
    {
        info!(
            "🔔 Clic en notificación [id={}]: activando app en ejecución '{}'",
            notif_id, running_id
        );
        let _ = send_ipc_message(&IpcMessage::ActivateApp { app_id: running_id });
        return;
    }

    let fallback_target = [desktop_entry, app_name, app_icon]
        .into_iter()
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.starts_with('/'));

    if running.is_empty() {
        if let Some(target) = fallback_target {
            info!(
                "🔔 Clic en notificación [id={}]: solicitando ActivateApp para '{}'",
                notif_id, target
            );
            let _ = send_ipc_message(&IpcMessage::ActivateApp {
                app_id: target.to_string(),
            });
            return;
        }
    }

    if !launch_desktop_app_for_notification(desktop_entry, app_name, app_icon) {
        if let Some(target) = fallback_target {
            let _ = send_ipc_message(&IpcMessage::ActivateApp {
                app_id: target.to_string(),
            });
        }
    }
}

fn extract_hint_str(hints: &HashMap<String, Value<'_>>, key: &str) -> Option<String> {
    hints
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn extract_hint_bool(hints: &HashMap<String, Value<'_>>, key: &str) -> bool {
    hints
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

/// Un aviso que se actualiza (p. ej. el progreso de una descarga) solo vuelve a sonar si la app
/// lo pide.
fn wants_sound(hints: &HashMap<String, Value<'_>>, is_update: bool) -> bool {
    let asks_for_sound = hints.contains_key("sound-name") || hints.contains_key("sound-file");
    !extract_hint_bool(hints, "suppress-sound") && (!is_update || asks_for_sound)
}

fn extract_hint_urgency(hints: &HashMap<String, Value<'_>>) -> u8 {
    hints
        .get("urgency")
        .and_then(|v| {
            u8::try_from(v)
                .ok()
                .or_else(|| u32::try_from(v).ok().map(|n| n.min(2) as u8))
                .or_else(|| i32::try_from(v).ok().map(|n| n.clamp(0, 2) as u8))
        })
        .unwrap_or(1)
}

fn should_skip_dock_push_badge(
    app_name: &str,
    desktop_entry: &str,
    category: Option<&str>,
    transient: bool,
) -> bool {
    if transient {
        return true;
    }
    let name_low = app_name.trim().to_ascii_lowercase();
    let entry_low = desktop_entry.trim().to_ascii_lowercase();
    if name_low == "malus de"
        || name_low == "malus-de"
        || entry_low == "malus-de-dock"
        || entry_low == "malus-de-top-bar"
        || entry_low == "malus-de-shell"
    {
        return true;
    }
    if let Some(cat) = category {
        let cat_low = cat.to_ascii_lowercase();
        if cat_low.starts_with("device")
            || cat_low.starts_with("x-malus-osd")
            || cat_low == "transfer.complete"
        {
            return true;
        }
    }
    false
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationServer {
    async fn notify(
        &mut self,
        #[zbus(signal_context)] ctxt: zbus::SignalContext<'_>,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, Value<'_>>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id > 0 {
            replaces_id
        } else {
            NOTIFICATION_COUNTER.fetch_add(1, Ordering::SeqCst)
        };

        let desktop_entry = extract_hint_str(&hints, "desktop-entry").unwrap_or_default();
        let category = extract_hint_str(&hints, "category");
        let transient = extract_hint_bool(&hints, "transient");
        let urgency = extract_hint_urgency(&hints);
        let has_default_action = has_default_notification_action(&actions);
        let parsed_actions = parse_notification_actions(&actions);
        let image = extract_hint_image(&hints);

        let rule_key = NotificationsConfig::rule_name(&app_name, &desktop_entry);
        let rule = NotificationsConfig::load().rule_for_sender(&rule_key, &app_name);
        let urgency = if rule.urgent { urgency } else { urgency.min(1) };

        // No registrar `summary` ni `body` en INFO para evitar filtrar códigos 2FA o mensajes
        // privados a `session.log` e informes de fallo (ADR 0024, B8).
        info!(
            "Notificación recibida [id={}] de '{}' (desktop_entry='{}', urgency={:?})",
            id, app_name, desktop_entry, urgency
        );

        if !rule.enabled {
            info!(
                "Notificación silenciada por preferencia de usuario para '{}'",
                rule_key
            );
            return id;
        }

        let notice = malus_de_common::focus::Incoming {
            app_name: &app_name,
            desktop_entry: &desktop_entry,
            category: category.as_deref(),
            urgency,
            summary: &summary,
            body: &body,
            repeated_call: false,
        };
        let is_message = notice.is_message();
        let held = self.gate.is_held().await;
        let (focus_silence_banner, focus_silence_badge) = self.gate.silences(notice, held);

        if rule.badge_icon
            && !focus_silence_badge
            && !should_skip_dock_push_badge(
                &app_name,
                &desktop_entry,
                category.as_deref(),
                transient,
            )
        {
            let is_replacement = replaces_id > 0;
            let _ = ctxt
                .connection()
                .emit_signal(
                    None::<&str>,
                    "/org/freedesktop/Notifications",
                    "dev.malus.Notifications",
                    "AppNotificationReceived",
                    &(
                        desktop_entry.as_str(),
                        app_name.as_str(),
                        app_icon.as_str(),
                        is_replacement,
                        urgency,
                    ),
                )
                .await;
        }

        // Muchas apps dicen su lanzador y no su icono.
        let app_icon = if app_icon.trim().is_empty() {
            let launcher = malus_de_common::usage::sender(&desktop_entry, &app_name);
            launcher.map_or(app_icon, |app| app.icon)
        } else {
            app_icon
        };
        let mut record = NotificationRecord {
            id,
            group_key: String::new(),
            thread: thread_of(&summary, &body, is_message),
            desktop_entry: desktop_entry.clone(),
            app_name: app_name.clone(),
            app_icon: app_icon.clone(),
            summary: summary.clone(),
            body: body.clone(),
            actions: parsed_actions.clone(),
            has_default_action,
            image: image.clone(),
            received_at: glib::DateTime::now_utc().map_or(0, |d| d.to_unix()),
            reply_placeholder: extract_hint_str(&hints, "x-kde-reply-placeholder-text"),
            silenced_by_focus: focus_silence_banner,
            urgency,
            asks_to_keep: false,
            rule_name: rule_key,
            is_message,
            on_lock_screen: false,
            gist: None,
        };
        record.group_key = record.group_for(rule.grouping);
        if focus_silence_banner {
            info!("El enfoque activo calla el aviso de '{}': solo está en la lista", record.rule_name());
        }

        let msg = NotificationMsg {
            id,
            group_key: record.group_key.clone(),
            desktop_entry,
            app_name,
            app_icon,
            summary,
            body,
            sound: wants_sound(&hints, replaces_id > 0),
            has_default_action,
            actions: parsed_actions,
            image,
            expire_timeout,
            transient,
            urgent: urgency >= 2,
        };
        let _ = self.sender.send(NotificationEvent::Arrived { msg, record }).await;

        id
    }

    async fn close_notification(&mut self, id: u32) {
        info!("Cierre de notificación solicitado para id={}", id);
        let _ = self.sender.send(NotificationEvent::Close(id)).await;
    }

    async fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "actions", "icon-static", "persistence", "sound", "inhibitions", INLINE_REPLY_ACTION]
    }

    /// Una app pide que no se moleste mientras hace algo, como presentar (extensión de KDE).
    async fn inhibit(
        &mut self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_context)] ctxt: zbus::SignalContext<'_>,
        desktop_entry: String,
        reason: String,
        _hints: HashMap<String, Value<'_>>,
    ) -> u32 {
        info!("'{desktop_entry}' pide que no se moleste: {reason}");
        let id = self.gate.hold(header.sender().map(|s| s.to_string()).unwrap_or_default(), Some(ctxt.connection()));
        let _ = self.inhibited_changed(&ctxt).await;
        id
    }

    #[zbus(name = "UnInhibit")]
    async fn un_inhibit(
        &mut self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_context)] ctxt: zbus::SignalContext<'_>,
        id: u32,
    ) {
        self.gate.release(id, header.sender().map_or("", |s| s.as_str()));
        let _ = self.inhibited_changed(&ctxt).await;
    }

    /// Si hay un enfoque que se pueda contar, o una app ha pedido silencio.
    #[zbus(property)]
    async fn inhibited(&self) -> bool {
        self.gate.is_held().await || malus_de_common::focus::FocusConfig::load().shared_mode_now().is_some()
    }

    async fn get_server_information(
        &self,
    ) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Malus Notification Daemon", "Malus DE", "0.1.0", "1.2")
    }
}

/// Adjunta el demonio D-Bus `org.freedesktop.Notifications`, los avisos flotantes y el
/// Centro de Notificaciones a la instancia compartida de `malus-de-shell`.
pub fn attach(app: &Application) {
    info!("Iniciando módulo Notifications dentro de Malus DE Shell...");

    let (sender, receiver) = async_channel::unbounded::<NotificationEvent>();
    let (dbus_sig_tx, dbus_sig_rx) = async_channel::unbounded::<DbusSignalCmd>();
    DBUS_SIGNAL_TX.with(|cell| {
        *cell.borrow_mut() = Some(dbus_sig_tx);
    });

    // Servidor D-Bus en hilo de fondo
    let s_clone = sender.clone();
    let lock_screen = lock::LockScreen { shown: ON_LOCK_SCREEN.with(Clone::clone), ask: sender.clone() };
    std::thread::spawn(move || {
        let rt = zbus::block_on(async {
            let gate = focus::Gate::default();
            let people = focus::People(gate.recent.clone());
            let connection = malus_de_common::dbus::session().await?;
            let server = connection.object_server();
            server
                .at(
                    "/org/freedesktop/Notifications",
                    NotificationServer { sender: s_clone, gate },
                )
                .await?;
            server.at("/org/freedesktop/Notifications", people).await?;
            server.at("/org/freedesktop/Notifications", lock_screen).await?;

            connection
                .request_name_with_flags(
                    "org.freedesktop.Notifications",
                    zbus::fdo::RequestNameFlags::ReplaceExisting
                        | zbus::fdo::RequestNameFlags::AllowReplacement,
                )
                .await?;

            info!("Servicio D-Bus org.freedesktop.Notifications registrado con éxito.");
            while let Ok(cmd) = dbus_sig_rx.recv().await {
                match cmd {
                    DbusSignalCmd::ActionInvoked { id, action_key } => {
                        let _ = connection
                            .emit_signal(
                                None::<&str>,
                                "/org/freedesktop/Notifications",
                                "org.freedesktop.Notifications",
                                "ActionInvoked",
                                &(id, action_key.as_str()),
                            )
                            .await;
                    }
                    DbusSignalCmd::NotificationClosed { id, reason } => {
                        let _ = connection
                            .emit_signal(
                                None::<&str>,
                                "/org/freedesktop/Notifications",
                                "org.freedesktop.Notifications",
                                "NotificationClosed",
                                &(id, reason),
                            )
                            .await;
                    }
                    DbusSignalCmd::Replied { id, text } => {
                        let _ = connection
                            .emit_signal(
                                None::<&str>,
                                "/org/freedesktop/Notifications",
                                "org.freedesktop.Notifications",
                                "NotificationReplied",
                                &(id, text.as_str()),
                            )
                            .await;
                    }
                    DbusSignalCmd::LockScreenChanged => {
                        let ctxt = zbus::SignalContext::new(&connection, "/org/freedesktop/Notifications")?;
                        let _ = lock::LockScreen::changed(&ctxt).await;
                    }
                    DbusSignalCmd::FocusChanged => {
                        let path = "/org/freedesktop/Notifications";
                        if let Ok(server) = connection.object_server().interface::<_, NotificationServer>(path).await {
                            let _ = server.get().await.inhibited_changed(server.signal_context()).await;
                        }
                    }
                }
            }
            Ok::<(), zbus::Error>(())
        });
        if let Err(e) = rt {
            tracing::warn!("Aviso al enlazar D-Bus Notifications: {:?}", e);
        }
    });


    // Escuchar eventos IPC del compositor (tema, opacidad, apps abiertas, bloqueo y Centro de Notificaciones)
    let ipc_tx = sender.clone();
    std::thread::spawn(move || loop {
        if let Ok(stream) = connect_ipc_socket() {
            let reader = BufReader::new(stream);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(msg) = serde_json::from_str::<IpcMessage>(&line) {
                    match msg {
                        IpcMessage::ThemeChanged { is_dark, .. } => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::ThemeChanged(is_dark));
                        }
                        IpcMessage::LiquidGlassOpacityChanged { .. }
                        | IpcMessage::ReloadNotificationsConfig => {
                            let is_dark = malus_de_common::config::is_dark_mode_active();
                            let _ = ipc_tx.send_blocking(NotificationEvent::ThemeChanged(is_dark));
                        }
                        IpcMessage::RunningAppsChanged { running_apps } => {
                            let _ = ipc_tx
                                .send_blocking(NotificationEvent::RunningAppsChanged(running_apps));
                        }
                        IpcMessage::ToggleNotificationCenter => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::ToggleCenter);
                        }
                        IpcMessage::ActiveAppChanged { app_id, .. } => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::ActiveApp(app_id));
                        }
                        IpcMessage::EditWidgets => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::EditWidgets);
                        }
                        IpcMessage::EditDesktopWidgets => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::EditDesktopWidgets);
                        }
                        IpcMessage::ReloadDesktopDockConfig => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::DesktopConfigChanged);
                        }
                        IpcMessage::EndControlCenterEditing => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::EndWidgetEditing);
                        }
                        IpcMessage::HideNotificationCenter => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::HideCenter);
                        }
                        IpcMessage::BackdropLuminance { vibrant_text, .. } => {
                            let _ = ipc_tx
                                .send_blocking(NotificationEvent::CompositorGlass(vibrant_text));
                        }
                        IpcMessage::SessionLockChanged { locked } => {
                            let _ =
                                ipc_tx.send_blocking(NotificationEvent::SessionLockChanged(locked));
                        }
                        IpcMessage::DisplaysOffChanged { off } => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::DisplaysOff(off));
                        }
                        IpcMessage::ScreenSharedChanged { shared } => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::ScreenShared(shared));
                        }
                        IpcMessage::LanguageChanged { .. } => {
                            malus_de_common::i18n::reload_from_disk();
                            let _ = ipc_tx.send_blocking(NotificationEvent::LanguageChanged);
                        }
                        _ => {}
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });

    let provider = CssProvider::new();
    provider.load_from_string(include_str!("styles/banner.css"));
    let theme_provider = CssProvider::new();
    if let Some(display) = gtk4::gdk::Display::default() {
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
            &theme_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
    }
    NOTIF_THEME_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(theme_provider);
    });
    apply_notification_theme_now(None);

    adw::StyleManager::default().connect_dark_notify(|mgr| {
        apply_notification_theme_now(Some(mgr.is_dark()));
    });

    let cfg_file =
        gtk4::gio::File::for_path(malus_de_common::config::appearance_settings_path());
    if let Ok(monitor) = cfg_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        monitor.connect_changed(|_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_notification_theme_now(None);
        });
        NOTIF_GLASS_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(monitor);
        });
    }

    desktop::attach(app);

    let app_handle = app.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(ev) = receiver.recv().await {
            match ev {
                NotificationEvent::Arrived { msg, record } => arrived(&app_handle, msg, record),
                NotificationEvent::Close(id) => {
                    NOTIFICATION_HISTORY.with(|cell| {
                        cell.borrow_mut().remove(id);
                    });
                    begin_slide_out_close(id);
                    refresh_notification_center_if_open(&app_handle);
                    refresh_lock_screen();
                }
                NotificationEvent::ThemeChanged(is_dark) => {
                    malus_de_common::config::invalidate_appearance_settings_cache();
                    apply_notification_theme_now(Some(is_dark));
                }
                NotificationEvent::RunningAppsChanged(running_apps) => {
                    RUNNING_APPS_CACHE.with(|cell| {
                        *cell.borrow_mut() = running_apps;
                    });
                }
                NotificationEvent::ActiveApp(app_id) => {
                    desktop::set_busy(app_id.is_some());
                    ACTIVE_APP.with(|cell| *cell.borrow_mut() = app_id);
                }
                NotificationEvent::EditWidgets => {
                    show_notification_center(&app_handle);
                    edit_widgets(&app_handle);
                }
                NotificationEvent::EditDesktopWidgets => edit_desktop_widgets(),
                NotificationEvent::DesktopConfigChanged => desktop::reload_look(),
                NotificationEvent::EndWidgetEditing => end_widget_editing(),
                NotificationEvent::ToggleCenter => {
                    toggle_notification_center(&app_handle, None);
                }
                NotificationEvent::HideCenter => {
                    hide_notification_center();
                }
                NotificationEvent::CompositorGlass(ready) => {
                    if center::set_compositor_glass(ready) {
                        if let Some(center) = notification_center() {
                            center.redraw();
                        }
                        desktop::redraw();
                        redraw_banners();
                    }
                }
                NotificationEvent::SessionLockChanged(locked) => {
                    malus_de_widgets::view::set_locked(locked);
                    screen_changed(|screen| screen.locked = locked);
                    if locked {
                        OPEN_LATER.set(None);
                        hide_notification_center_immediately();
                    } else if let Some(id) = OPEN_LATER.take() {
                        handle_center_event(&app_handle, CenterEvent::Activate(id));
                    }
                }
                NotificationEvent::DisplaysOff(off) => screen_changed(|screen| screen.off = off),
                NotificationEvent::ScreenShared(shared) => screen_changed(|screen| screen.shared = shared),
                NotificationEvent::FromLock(lock::Request::Open(id)) => {
                    if SCREEN.get().locked {
                        OPEN_LATER.set(Some(id));
                    }
                }
                NotificationEvent::FromLock(lock::Request::Dismiss(id)) => {
                    dismiss_from_lock(id);
                    refresh_lock_screen();
                }
                NotificationEvent::LanguageChanged => {
                    malus_de_common::i18n::reload_from_disk();
                    gallery::forget();
                    malus_de_widgets::view::redraw_all();
                    let mut visible_windows: Vec<(ApplicationWindow, f64)> = Vec::new();
                    if let Some(center) = notification_center() {
                        if center.window.is_visible() && center.window.opacity() > 0.05 {
                            visible_windows.push((center.window.clone(), center.window.opacity()));
                        }
                    }
                    ACTIVE_BANNERS.with(|cell| {
                        for banner in cell.borrow().iter() {
                            if let Some(ref win) = banner.window {
                                if win.is_visible() && win.opacity() > 0.05 {
                                    visible_windows.push((win.clone(), win.opacity()));
                                }
                            }
                        }
                    });
                    if !visible_windows.is_empty() {
                        let started = Instant::now();
                        let duration_ms = 165.0_f64;
                        glib::timeout_add_local(Duration::from_millis(16), move || {
                            let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms)
                                .clamp(0.0, 1.0);
                            let eased = t * t * t;
                            for (win, start_op) in &visible_windows {
                                win.set_opacity((*start_op * (1.0 - eased)).clamp(0.0, 1.0));
                                win.queue_draw();
                            }
                            sync_banner_glass();
                            if t >= 1.0 {
                                return glib::ControlFlow::Break;
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                }
            }
        }
    });
}

fn resolve_notification_icon(app_icon: &str, app_name: &str, pixel_size: i32) -> Image {
    let icon_from_path = |path: std::path::PathBuf| -> Image {
        let file = gio::File::for_path(path);
        let gicon = gio::FileIcon::new(&file);
        Image::from_gicon(&gicon)
    };
    let img = if !app_icon.is_empty() {
        if let Some(path) = malus_de_common::apps::resolve_icon_file_path(app_icon) {
            icon_from_path(path)
        } else {
            Image::from_icon_name(app_icon)
        }
    } else if !app_name.is_empty() {
        let lower = app_name.trim().to_ascii_lowercase();
        if let Some(path) = malus_de_common::apps::resolve_icon_file_path(&lower) {
            icon_from_path(path)
        } else {
            Image::from_icon_name("preferences-system-notifications-symbolic")
        }
    } else {
        Image::from_icon_name("preferences-system-notifications-symbolic")
    };
    img.set_pixel_size(pixel_size);
    img.set_size_request(pixel_size, pixel_size);
    img.set_halign(Align::Center);
    img.set_valign(Align::Center);
    img.add_css_class("notif-app-icon");
    img
}

fn is_trusted_system_icon_path(path: &Path) -> bool {
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    real.starts_with("/usr/share/icons")
        || real.starts_with("/usr/share/pixmaps")
        || real.starts_with("/usr/local/share/icons")
        || real.starts_with("/usr/local/share/pixmaps")
}

fn load_notification_image_pixbuf(image: &NotificationImage) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    match image {
        NotificationImage::Path(path) => {
            if !path.is_file() {
                return None;
            }
            if is_trusted_system_icon_path(path) {
                return gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 96, 96, true).ok();
            }
            // Cualquier ruta proporcionada por un emisor D-Bus se decodifica solo como raster
            // acotado (máx. 16 MiB y dimensiones acotadas, sin SVG/librsvg; ADR 0024, M8).
            malus_de_ui::image_decode::decode_untrusted_image_file(
                path,
                96,
                16 * 1024 * 1024,
                malus_de_ui::image_decode::ThumbnailFit::FitInside,
            )
            .map(|(pb, _, _)| pb)
        }
        NotificationImage::RawRgba {
            width,
            height,
            rowstride,
            has_alpha,
            data,
        } => {
            let bytes = glib::Bytes::from(data);
            Some(gtk4::gdk_pixbuf::Pixbuf::from_bytes(
                &bytes,
                gtk4::gdk_pixbuf::Colorspace::Rgb,
                *has_alpha,
                8,
                *width,
                *height,
                *rowstride,
            ))
        }
    }
}

fn build_thumbnail_widget(image: &NotificationImage) -> Option<DrawingArea> {
    let pixbuf = load_notification_image_pixbuf(image)?;
    let pw = pixbuf.width() as f64;
    let ph = pixbuf.height() as f64;
    if pw <= 0.0 || ph <= 0.0 {
        return None;
    }

    let area = DrawingArea::builder()
        .content_width(44)
        .content_height(44)
        .halign(Align::End)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .build();
    area.set_size_request(44, 44);
    area.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        if wf <= 1.0 || hf <= 1.0 {
            return;
        }
        let scale = (wf / pw).max(hf / ph);
        let draw_w = pw * scale;
        let draw_h = ph * scale;
        let ox = (wf - draw_w) * 0.5;
        let oy = (hf - draw_h) * 0.5;

        malus_de_ui::shape::squircle(cr, 0.0, 0.0, wf, hf, 10.0);
        cr.clip();
        cr.translate(ox, oy);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(&pixbuf, 0.0, 0.0);
        let _ = cr.paint();
    });
    Some(area)
}

/// Icono izquierdo de una tarjeta del Centro de Notificaciones, su tamaño y lo que sobresale: si la
/// notificación trae una imagen, un avatar circular de 34 px con el distintivo de la app en la
/// esquina; si no, el icono de la app. Los iconos se piden algo mayores que en macOS (32 y 17) porque
/// los del tema llevan margen transparente alrededor.
fn build_center_icon(
    image: Option<&NotificationImage>,
    app_icon: &str,
    app_name: &str,
) -> (gtk4::Widget, f64, f64) {
    const AVATAR: i32 = 34;
    const BADGE: i32 = 19;
    const ICON: i32 = 36;
    const BADGE_OUT: f64 = 6.0;
    let pixbuf = image
        .and_then(load_notification_image_pixbuf)
        .filter(|p| p.width() > 0 && p.height() > 0);
    let Some(pixbuf) = pixbuf else {
        return (resolve_notification_icon(app_icon, app_name, ICON).upcast(), ICON as f64, 0.0);
    };
    let (pw, ph) = (pixbuf.width() as f64, pixbuf.height() as f64);
    let avatar = DrawingArea::builder()
        .content_width(AVATAR)
        .content_height(AVATAR)
        .halign(Align::Start)
        .valign(Align::Start)
        .build();
    avatar.set_draw_func(move |_, cr, w, h| {
        let side = w.min(h) as f64;
        let scale = (side / pw).max(side / ph);
        cr.arc(side * 0.5, side * 0.5, side * 0.5, 0.0, std::f64::consts::TAU);
        cr.clip();
        cr.translate((side - pw * scale) * 0.5, (side - ph * scale) * 0.5);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(&pixbuf, 0.0, 0.0);
        let _ = cr.paint();
    });
    let badge = resolve_notification_icon(app_icon, app_name, BADGE);
    badge.set_halign(Align::End);
    badge.set_valign(Align::End);
    let wrap = Overlay::new();
    wrap.set_child(Some(&avatar));
    wrap.add_overlay(&badge);
    (wrap.upcast(), AVATAR as f64, BADGE_OUT)
}

/// Dibuja el reflejo de cristal curvo difuminado de 4 capas (3 emplumadas + 1 línea exterior
/// fina) recortado a la silueta squircle de la tarjeta, idéntico al Dock y al Centro de Control.
///
/// Se dibuja dentro de la superficie de la notificación (no en el compositor) para que siga
/// exactamente la geometría de la tarjeta: al apilar notificaciones, el globo se acorta para
/// dejar ver las tarjetas traseras y el brillo debe encogerse con él, sin asomarse fuera.
#[allow(clippy::too_many_arguments)]
fn draw_card_glass_rim(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    is_dark: bool,
) {
    if w <= 4.0 || h <= 4.0 {
        return;
    }

    let effective_r = radius.min(w * 0.5).min(h * 0.5);
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let curve_span = (effective_r * 0.92).max(16.0).min(h * 0.44);
    let top_stop = (curve_span / h).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    malus_de_ui::shape::squircle(cr, x, y, w, h, effective_r);
    let _ = cr.clip();

    // Capas emplumadas difuminadas + filo exterior (idéntico al Dock y Centro de Control)
    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark {
            (0.14, 0.08)
        } else {
            (0.22, 0.14)
        }
    } else if is_dark {
        (0.15, 0.11)
    } else {
        (0.20, 0.16)
    };

    let feather_layers: &[(f64, f64, f64)] = if !reduce_transparency {
        &[(1.10, 2.2, 0.24), (0.55, 0.85, 0.72)]
    } else {
        &[
            (1.80, 5.2, 0.22),
            (1.20, 3.0, 0.34),
            (0.75, 1.3, 0.52),
            (0.55, 0.9, 0.78),
        ]
    };

    for &(inset, line_width, mult) in feather_layers {
        let iw = w - inset * 2.0;
        let ih = h - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        malus_de_ui::shape::squircle(cr, x + inset, y + inset, iw, ih, (effective_r - inset).max(1.0));
        let grad = gtk4::cairo::LinearGradient::new(x, y, x, y + h);
        let tp = (top_peak * mult).min(1.0);
        let bp = (bot_peak * mult).min(1.0);
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop * 0.39, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(top_stop * 0.78, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.28, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(bot_stop + (1.0 - bot_stop) * 0.65, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);

        cr.set_line_width(line_width);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }

    let _ = cr.restore();
}

/// Fondo del globo. En la sesión de Malus el cristal lo pone el compositor (ver
/// [`sync_banner_glass`]) y aquí solo se tiñe el pie; si no, se pinta entero.
///
/// Dibuja en Cairo el fondo squircle (`n = 4.2`, `r = 38`) y, cuando `stacked_count > 1`,
/// añade tarjetas translúcidas apiladas detrás al estilo de las pilas de macOS.
fn build_squircle_bg(
    stacked_count: usize,
    has_actions: bool,
    footer_height: Rc<Cell<f64>>,
    solid: Rc<Cell<bool>>,
) -> DrawingArea {
    let bg = DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .build();

    let extra_layers = stacked_count.saturating_sub(1).min(2);
    bg.set_draw_func(move |_, cr, w, h| {
        let wf = w as f64;
        let hf = h as f64;
        let cx = CLOSE_OVERHANG_PX as f64;
        let cy = CLOSE_OVERHANG_PX as f64;
        let cw = wf - CLOSE_OVERHANG_PX as f64;
        let stack_pad = (extra_layers as f64) * 5.0;
        let ch = hf - CLOSE_OVERHANG_PX as f64 - stack_pad;
        if cw <= 4.0 || ch <= 4.0 {
            return;
        }

        let dark = NOTIF_DARK_ACTIVE.with(|c| c.get());
        let reduce_transparency = malus_de_common::config::load_reduce_transparency();
        // Antes del primer fotograma de cada tamaño: el cristal cambia a la vez que el contenido.
        sync_banner_glass();
        let glass = compositor_draws_banners();
        let bg_a = if reduce_transparency {
            0.96
        } else if glass {
            if solid.get() { SOLID_FILL } else { 0.0 }
        } else {
            malus_de_common::config::NOTIFICATIONS_BACKGROUND_OPACITY
        };

        // Tarjetas apiladas detrás (de más profunda a más cercana)
        if bg_a > 0.001 {
            let cards = banner_cards(w, h, extra_layers);
            let behind = cards.len().saturating_sub(1);
            for (i, (rect, radius)) in cards.into_iter().take(behind).enumerate() {
                let [x, y, w, h] = rect.map(f64::from);
                malus_de_ui::shape::squircle(cr, x, y, w, h, radius);
                let factor = if behind - i == 2 { 0.42 } else { 0.64 };
                let a = (bg_a * factor).clamp(0.0, 0.72);
                if dark {
                    cr.set_source_rgba(30.0 / 255.0, 32.0 / 255.0, 40.0 / 255.0, a);
                } else {
                    cr.set_source_rgba(232.0 / 255.0, 236.0 / 255.0, 244.0 / 255.0, a);
                }
                let _ = cr.fill();
            }

            malus_de_ui::shape::squircle(cr, cx, cy, cw, ch, CARD_SQUIRCLE_RADIUS);
            if dark {
                cr.set_source_rgba(34.0 / 255.0, 36.0 / 255.0, 44.0 / 255.0, bg_a);
            } else {
                cr.set_source_rgba(244.0 / 255.0, 247.0 / 255.0, 252.0 / 255.0, bg_a);
            }
            let _ = cr.fill();
        }

        // Tinte del pie de acciones: la referencia oscurece ligeramente la zona bajo el divisor.
        if has_actions {
            let fh = footer_height.get().clamp(0.0, ch);
            if fh > 1.0 {
                let _ = cr.save();
                malus_de_ui::shape::squircle(cr, cx, cy, cw, ch, CARD_SQUIRCLE_RADIUS);
                let _ = cr.clip();
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.05);
                } else {
                    cr.set_source_rgba(0.04, 0.05, 0.08, 0.045);
                }
                cr.rectangle(cx, cy + ch - fh, cw, fh);
                let _ = cr.fill();
                let _ = cr.restore();
            }
        }

        // Reflejo de cristal alineado a la silueta real de la tarjeta (incluye el alto reducido
        // cuando hay notificaciones apiladas).
        if !glass || solid.get() {
            draw_card_glass_rim(
                cr,
                cx,
                cy,
                cw,
                ch,
                CARD_SQUIRCLE_RADIUS,
                dark,
            );
        }
    });

    bg
}

/// Llega un aviso: se apunta y sale donde toque.
fn arrived(app: &Application, mut msg: NotificationMsg, mut record: NotificationRecord) {
    let cfg = NotificationsConfig::load();
    let rule = cfg.rule_for_sender(record.rule_name(), &record.app_name);
    let screen = SCREEN.get();
    let place = Delivery::decide(&cfg, &rule, screen, record.silenced_by_focus);
    if place.wake {
        let _ = send_ipc_message(&IpcMessage::WakeDisplays);
    }
    if place.sound && msg.sound && !malus_de_common::alert_sound::play_for_notification() {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.beep();
        }
    }
    let seen = place.banner || (place.lock_screen && (screen.locked || screen.off));
    if msg.transient && !seen {
        return;
    }
    record.on_lock_screen = place.lock_screen;
    msg.group_key = presented(&record, &cfg, &rule, false).group_key;
    note_arrival(&record);
    NOTIFICATION_HISTORY.with(|cell| cell.borrow_mut().push(record));
    if place.banner {
        display_banner(app, msg, &cfg, &rule);
    }
    refresh_notification_center_if_open(app);
    refresh_lock_screen();
}

fn screen_changed(change: impl FnOnce(&mut Screen)) {
    let mut screen = SCREEN.get();
    change(&mut screen);
    SCREEN.set(screen);
    let away = screen.locked || screen.off;
    AWAY_SINCE.set(away.then(|| AWAY_SINCE.get().unwrap_or_else(unix_now)));
    refresh_lock_screen();
}

/// Lo que se enseña de `rec` con lo elegido en Ajustes, y en el grupo que le toca.
fn presented(rec: &NotificationRecord, cfg: &NotificationsConfig, rule: &AppNotificationRule, locked: bool) -> NotificationRecord {
    let mut rec = rec.clone();
    rec.group_key = rec.group_for(rule.grouping);
    if should_hide_preview(cfg.preview_for(rule), locked) {
        // Sin decir de quién es, separar las conversaciones solo repite la app.
        rec.thread = None;
        rec.group_key = rec.group_for(rule.grouping);
        rec.hide_content();
    } else if cfg.summarize && rule.summarize {
        rec.gist = gist::of(&[&rec]);
    }
    rec
}

/// El resumen de un grupo recogido, si toca hacerlo.
fn group_gist(items: &[NotificationRecord], cfg: &NotificationsConfig, locked: bool) -> Option<gist::Gist> {
    let front = items.first().filter(|_| cfg.summarize && items.len() > 1)?;
    let rule = cfg.rule_for_sender(front.rule_name(), &front.app_name);
    if !rule.summarize || should_hide_preview(cfg.preview_for(&rule), locked) {
        return None;
    }
    gist::of(&items.iter().collect::<Vec<_>>())
}

/// El icono de la app para la pantalla bloqueada: el de su lanzador o uno del sistema. Una imagen que mande la app
/// no se abre allí.
fn lock_icon(rec: &NotificationRecord) -> String {
    let launcher = malus_de_common::usage::sender(&rec.desktop_entry, &rec.app_name);
    if let Some(app) = launcher {
        return app.icon;
    }
    let sent = rec.app_icon.trim();
    let trusted = !sent.contains('/') || is_trusted_system_icon_path(Path::new(sent.trim_start_matches("file://")));
    if trusted { sent.to_string() } else { String::new() }
}

/// Pone al día lo que se ve en la pantalla bloqueada.
fn refresh_lock_screen() {
    let since = AWAY_SINCE.get().filter(|_| SCREEN.get().locked);
    let list = since.map(|since| {
        let cfg = NotificationsConfig::load();
        let records: Vec<NotificationRecord> = NOTIFICATION_HISTORY.with_borrow(|h| {
            let waiting = h.records().iter().filter(|r| r.on_lock_screen && r.received_at >= since);
            waiting.map(|r| presented(r, &cfg, &cfg.rule_for_sender(r.rule_name(), &r.app_name), true)).collect()
        });
        grouped(records).iter().filter_map(|group| {
            let front = group.items.first()?;
            let gist = group_gist(&group.items, &cfg, true).or_else(|| front.gist.clone());
            let (title, text) = match gist {
                Some(gist) => (gist.title, gist.text),
                None => (front.summary.clone(), history::split_subtitle(&front.body).1),
            };
            Some(lock::Notice {
                id: front.id,
                icon: lock_icon(front),
                title: if title.trim().is_empty() { front.shown_name().to_string() } else { title },
                text: compact_notification_text(&text, 2, 160),
                more: group.items.len() as u32 - 1,
            })
        }).collect::<Vec<_>>()
    });
    let list = list.unwrap_or_default();
    let changed = ON_LOCK_SCREEN.with(|shown| {
        shown.lock().is_ok_and(|mut shown| {
            let changed = *shown != list;
            *shown = list;
            changed
        })
    });
    if changed {
        emit_dbus_signal(DbusSignalCmd::LockScreenChanged);
    }
}

/// Aparta un aviso desde la pantalla bloqueada, con los de su grupo que se ven detrás de él.
fn dismiss_from_lock(id: u32) {
    let Some(since) = AWAY_SINCE.get().filter(|_| SCREEN.get().locked) else { return };
    let cfg = NotificationsConfig::load();
    let group = |r: &NotificationRecord| presented(r, &cfg, &cfg.rule_for_sender(r.rule_name(), &r.app_name), true).group_key;
    let ids: Vec<u32> = NOTIFICATION_HISTORY.with_borrow(|h| {
        let Some(front) = h.get(id).map(group) else { return Vec::new() };
        h.records().iter().filter(|r| r.on_lock_screen && r.received_at >= since && group(r) == front).map(|r| r.id).collect()
    });
    for id in ids {
        NOTIFICATION_HISTORY.with_borrow_mut(|h| h.remove(id));
        emit_dbus_closed(id, 2);
    }
}

fn display_banner(app: &Application, mut msg: NotificationMsg, cfg: &NotificationsConfig, app_rule: &AppNotificationRule) {
    // Con el Centro de Notificaciones abierto, la notificación aparece directamente en su lista. El
    // Centro de Control se cierra para que el banner entrante no se solape encima.
    if is_notification_center_open() {
        return;
    }
    let _ = send_ipc_message(&IpcMessage::HideControlCenter);

    BANNER_GLASS_REACHABLE.set(true);
    apply_notification_theme_now(None);

    let hide_preview = should_hide_preview(cfg.preview_for(app_rule), SCREEN.get().locked);
    if hide_preview {
        // El título de un mensaje es quien lo manda.
        msg.summary.clear();
    }

    // Agrupar si ya existe un banner activo visible de la misma aplicación
    let mut grouped_ids: Vec<u32> = Vec::new();
    let existing_group_win: Option<(ApplicationWindow, f64)> = ACTIVE_BANNERS.with(|cell| {
        let mut list = cell.borrow_mut();
        if let Some(pos) = list.iter().position(|e| {
            !e.closing_slide_out && e.window.is_some() && e.group_key == msg.group_key
        }) {
            let old = list.remove(pos);
            grouped_ids = old.grouped_ids;
            recompute_banner_targets_locked(&mut list);
            old.window.map(|w| (w, old.current_top))
        } else {
            None
        }
    });
    if let Some((old_win, _)) = existing_group_win.as_ref() {
        old_win.close();
    }
    if !grouped_ids.contains(&msg.id) {
        grouped_ids.push(msg.id);
    }
    let stacked_count = grouped_ids.len();
    if !hide_preview {
        let gist = NOTIFICATION_HISTORY.with_borrow(|h| {
            let mut items: Vec<_> = grouped_ids.iter().rev().filter_map(|id| h.get(*id).cloned()).collect();
            items.dedup_by_key(|r| r.id);
            match items.as_slice() {
                [one] if cfg.summarize && app_rule.summarize => gist::of(&[one]),
                many => group_gist(many, cfg, false),
            }
        });
        if let Some(gist) = gist {
            (msg.summary, msg.body) = (gist.title, gist.text);
        }
    }

    close_banner_immediately(msg.id, false);

    let top_y = if let Some((_, prev_top)) = existing_group_win {
        prev_top.round() as i32
    } else {
        ACTIVE_BANNERS.with(|cell| {
            let list = cell.borrow();
            let mut y = BANNER_TOP_BASE;
            for entry in list.iter() {
                let card_h = entry_card_height(entry);
                y += card_h + BANNER_STACK_GAP;
            }
            y
        })
    };

    let initial_right = if existing_group_win.is_some() {
        BANNER_RIGHT_MARGIN
    } else {
        BANNER_OFFSCREEN_START_RIGHT.round() as i32
    };

    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("notifications.banner_window_title"))
        .css_classes(["malus-notification-window"])
        .resizable(false)
        .build();

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-notifications");
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_margin(Edge::Top, top_y);
        window.set_margin(Edge::Right, initial_right);
    } else {
        window.set_decorated(false);
    }

    let stack_bottom_pad = (stacked_count.saturating_sub(1).min(2) as i32) * 5;
    let has_action_footer = !hide_preview && !msg.actions.is_empty();
    // Alto real del pie de acciones, medido tras el allocate; lo usa el fondo dibujado en Cairo
    // para teñir la zona inferior igual que la referencia.
    let footer_height: Rc<Cell<f64>> = Rc::new(Cell::new(0.0));
    let banner = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["notification-banner"])
        .spacing(0)
        .margin_start(CLOSE_OVERHANG_PX)
        .margin_top(CLOSE_OVERHANG_PX)
        .margin_bottom(stack_bottom_pad)
        .build();

    let main_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_top(14)
        .margin_start(16)
        .margin_end(18)
        .margin_bottom(if has_action_footer { 0 } else { 14 })
        .build();

    // Icono grande alineado con la primera línea del texto, como en la referencia.
    let app_icon = resolve_notification_icon(&msg.app_icon, &msg.app_name, 34);
    app_icon.set_valign(Align::Start);
    app_icon.set_margin_top(2);
    main_row.append(&app_icon);

    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .valign(Align::Start)
        .hexpand(true)
        .build();

    let title_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();
    let title_text = if !msg.summary.trim().is_empty() {
        msg.summary.as_str()
    } else if !msg.app_name.trim().is_empty() {
        msg.app_name.as_str()
    } else {
        t("notifications.default_title")
    };
    let title_compact = compact_notification_text(
        title_text,
        BANNER_TITLE_MAX_LINES as usize,
        NOTIF_TITLE_MAX_CHARS,
    );
    let title = Label::builder()
        .label(&title_compact)
        .css_classes(["notif-title"])
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(BANNER_TITLE_MAX_LINES)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(30)
        .build();
    title_row.append(&title);

    if stacked_count > 1 {
        let extra = (stacked_count - 1).to_string();
        let stack_btn = Button::builder()
            .label(&tf("notifications.stack_more", &[("count", &extra)]))
            .css_classes(["notif-stack-pill"])
            .has_frame(false)
            .valign(Align::Start)
            .tooltip_text(t("notifications.stack_expand_tooltip"))
            .build();
        let app_c = app.clone();
        let gk_c = msg.group_key.clone();
        stack_btn.connect_clicked(move |_| {
            close_banners_for_group(&gk_c);
            toggle_notification_center(&app_c, Some(gk_c.clone()));
        });
        title_row.append(&stack_btn);
    }

    // Hora de llegada a la derecha del título, como en la referencia.
    let time_lbl = Label::builder()
        .label(format_current_hhmm())
        .css_classes(["notif-meta-time"])
        .valign(Align::Start)
        .build();
    title_row.append(&time_lbl);

    text_col.append(&title_row);

    if hide_preview {
        let body = Label::builder()
            .label(t("notifications.hidden_preview_body"))
            .css_classes(["notif-body"])
            .xalign(0.0)
            .build();
        text_col.append(&body);
    } else if !msg.body.trim().is_empty() {
        let body_compact = compact_notification_text(
            &msg.body,
            BANNER_BODY_MAX_LINES as usize,
            NOTIF_BODY_MAX_CHARS,
        );
        let body = Label::builder()
            .label(&body_compact)
            .css_classes(["notif-body"])
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(BANNER_BODY_MAX_LINES)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .xalign(0.0)
            .max_width_chars(34)
            .build();
        text_col.append(&body);
    } else if !msg.app_name.trim().is_empty() && msg.app_name.trim() != title_text.trim() {
        let body = Label::builder()
            .label(&msg.app_name)
            .css_classes(["notif-body"])
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(34)
            .xalign(0.0)
            .build();
        text_col.append(&body);
    }

    main_row.append(&text_col);

    if !hide_preview {
        if let Some(ref image) = msg.image {
            if let Some(thumb) = build_thumbnail_widget(image) {
                main_row.append(&thumb);
            }
        }
    }

    banner.append(&main_row);

    let notif_id = msg.id;
    let solid = Rc::new(Cell::new(false));
    let bg = build_squircle_bg(stacked_count, has_action_footer, footer_height.clone(), solid.clone());

    // Botones de acción interactivos (org.freedesktop.Notifications `actions`)
    if has_action_footer {
        let footer = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .build();

        // Línea divisoria a sangre que separa el cuerpo de las acciones, como en la referencia.
        let actions_sep = GtkBox::builder()
            .css_classes(["notif-actions-sep"])
            .height_request(1)
            .hexpand(true)
            .margin_top(ACTIONS_GAP)
            .build();
        footer.append(&actions_sep);

        // Como en la lista: cápsulas de dos en dos, a la misma distancia de los tres bordes.
        let rows = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .margin_start(ACTIONS_INSET)
            .margin_end(ACTIONS_INSET)
            .margin_top(ACTIONS_INSET)
            .margin_bottom(ACTIONS_INSET)
            .build();
        for (i, action) in msg.actions.iter().enumerate() {
            // Un texto largo se corta; no ensancha la burbuja.
            let label = Label::builder().label(&action.label).ellipsize(gtk4::pango::EllipsizeMode::End).max_width_chars(1).build();
            let btn = Button::builder().child(&label).css_classes(["notif-action-btn"]).has_frame(false).hexpand(true).build();
            let action_key = action.key.clone();
            let app_c = app.clone();
            btn.connect_clicked(move |_| {
                if action_key == INLINE_REPLY_ACTION {
                    // El campo de respuesta está en la lista.
                    begin_slide_out_close(notif_id);
                    show_notification_center(&app_c).open_reply(notif_id);
                    return;
                }
                note_opened(notif_id);
                emit_dbus_action(notif_id, &action_key);
                emit_dbus_closed(notif_id, 2);
                NOTIFICATION_HISTORY.with(|cell| {
                    cell.borrow_mut().remove(notif_id);
                });
                begin_slide_out_close(notif_id);
                refresh_notification_center_if_open(&app_c);
            });
            let row = match rows.last_child().and_downcast::<GtkBox>() {
                Some(row) if i % 2 == 1 => row,
                _ => {
                    let row = GtkBox::builder().spacing(8).homogeneous(true).build();
                    rows.append(&row);
                    row
                }
            };
            row.append(&btn);
        }
        footer.append(&rows);
        banner.append(&footer);

        let fh_c = footer_height.clone();
        let bg_c = bg.clone();
        let footer_c = footer.clone();
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            // Se tiñe del divisor al borde, sin el margen que lleva encima.
            let h = f64::from(footer_c.height() - ACTIONS_GAP).max(0.0);
            if h > 0.0 {
                fh_c.set(h);
                bg_c.queue_draw();
            }
        });
    }

    // Botón circular ✕ flotando sobre la esquina superior izquierda del squircle (solo visible en hover)
    let close_icon = Image::builder()
        .icon_name("window-close-symbolic")
        .pixel_size(11)
        .build();
    let close_btn = Button::builder()
        .child(&close_icon)
        .css_classes(["notif-close-btn"])
        .has_frame(false)
        .halign(Align::Start)
        .valign(Align::Start)
        .can_target(false)
        .tooltip_text(if stacked_count > 1 {
            t("notifications.close_stack_tooltip")
        } else {
            t("notifications.close_tooltip")
        })
        .build();

    let overlay = Overlay::new();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&banner);
    overlay.set_measure_overlay(&banner, true);
    overlay.add_overlay(&close_btn);

    let is_hovered = Rc::new(Cell::new(false));
    let motion = EventControllerMotion::new();
    {
        let btn_c = close_btn.clone();
        let hov_c = is_hovered.clone();
        motion.connect_enter(move |_, _, _| {
            hov_c.set(true);
            btn_c.add_css_class("visible");
            btn_c.set_can_target(true);
        });
    }
    {
        let btn_c = close_btn.clone();
        let hov_c = is_hovered.clone();
        motion.connect_leave(move |_| {
            hov_c.set(false);
            btn_c.remove_css_class("visible");
            btn_c.set_can_target(false);
        });
    }
    overlay.add_controller(motion);

    let has_target_app = !msg.desktop_entry.trim().is_empty()
        || !msg.app_name.trim().is_empty()
        || !msg.app_icon.trim().is_empty();
    if has_target_app {
        main_row.set_cursor_from_name(Some("pointer"));
        let click_gesture = GestureClick::new();
        click_gesture.set_button(1);
        let click_desktop = msg.desktop_entry.clone();
        let click_app_name = msg.app_name.clone();
        let click_app_icon = msg.app_icon.clone();
        let click_has_default = msg.has_default_action;
        let app_c = app.clone();
        click_gesture.connect_released(move |_, _, _, _| {
            note_opened(notif_id);
            activate_notification_source_app(
                notif_id,
                &click_desktop,
                &click_app_name,
                &click_app_icon,
                click_has_default,
            );
            emit_dbus_closed(notif_id, 2);
            NOTIFICATION_HISTORY.with(|cell| {
                cell.borrow_mut().remove(notif_id);
            });
            begin_slide_out_close(notif_id);
            refresh_notification_center_if_open(&app_c);
        });
        main_row.add_controller(click_gesture);
    }

    {
        let ids_to_close = grouped_ids.clone();
        close_btn.connect_clicked(move |_| {
            for cid in &ids_to_close {
                emit_dbus_closed(*cid, 2);
            }
            if malus_de_common::config::DesktopDockConfig::load().black_hole_close_effect {
                close_into_black_hole(notif_id);
            } else {
                begin_slide_out_close(notif_id);
            }
        });
    }
    window.connect_close_request(move |_| {
        ACTIVE_BANNERS.with(|cell| {
            let mut list = cell.borrow_mut();
            list.retain(|entry| entry.id != notif_id || entry.slot_hold_until.is_some());
            recompute_banner_targets_locked(&mut list);
        });
        glib::idle_add_local_once(ensure_animation_loop);
        glib::Propagation::Proceed
    });

    window.set_child(Some(&overlay));
    ACTIVE_BANNERS.with(|cell| {
        cell.borrow_mut().push(BannerEntry {
            id: notif_id,
            group_key: msg.group_key.clone(),
            grouped_ids,
            window: Some(window.clone()),
            bg: Some(bg),
            solid,
            held_card_height: (BANNER_DEFAULT_HEIGHT - CLOSE_OVERHANG_PX).max(60),
            current_top: top_y as f64,
            target_top: top_y as f64,
            last_applied_top: top_y,
            current_right: initial_right as f64,
            target_right: BANNER_RIGHT_MARGIN as f64,
            last_applied_right: initial_right,
            closing_slide_out: false,
            slot_hold_until: None,
        });
    });
    window.present();
    ensure_animation_loop();
    glib::timeout_add_local_once(Duration::from_millis(32), recompute_banner_targets);

    if let Some(timeout_ms) = resolve_expire_timeout_ms(msg.expire_timeout, app_rule.style, msg.urgent) {
        let win_auto = window.clone();
        let hov_auto = is_hovered.clone();
        glib::timeout_add_local(Duration::from_millis(timeout_ms), move || {
            if !win_auto.is_visible() {
                return ControlFlow::Break;
            }
            if hov_auto.get() {
                return ControlFlow::Continue;
            }
            begin_slide_out_close(notif_id);
            ControlFlow::Break
        });
    }
}

thread_local! {
    static NOTIFICATION_CENTER: RefCell<Option<Rc<Center>>> = const { RefCell::new(None) };
}

fn notification_center() -> Option<Rc<Center>> {
    NOTIFICATION_CENTER.with(|cell| cell.borrow().clone())
}

fn is_notification_center_open() -> bool {
    notification_center().is_some_and(|c| c.is_open())
}

fn sync_center_top_margin(window: &ApplicationWindow) {
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    // Igual que el Centro de Control (`sync_cc_top_margin`): el compositor ya posiciona
    // las superficies debajo de la zona exclusiva de la Top Bar en los modos 0 y 3;
    // sólo sumamos `TOP_BAR_HEIGHT` en auto-ocultación (modos 1 y 2).
    let auto_hide = malus_de_common::config::MenuBarConfig::load().auto_hide_mode;
    let bar_offset = if matches!(auto_hide, 1 | 2) {
        malus_de_common::config::TOP_BAR_HEIGHT
    } else {
        0
    };
    window.set_margin(Edge::Top, bar_offset);
}

fn ensure_notification_center(app: &Application) -> Rc<Center> {
    if let Some(center) = notification_center() {
        return center;
    }
    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("notifications.center_window_title"))
        .css_classes(["malus-notification-center-window"])
        // Con `resizable(false)` GTK no la estira entre los anclajes: la deja en 200 px de alto.
        .resizable(true)
        .default_width(center::VIEW_WIDTH)
        .build();
    if gtk4_layer_shell::is_supported() {
        // Ocupa todo el lado derecho y no se mueve: la entrada se anima dentro.
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-notification-center");
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        for edge in [Edge::Top, Edge::Right, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
    } else {
        window.set_decorated(false);
        window.set_default_size(center::VIEW_WIDTH, 820);
    }
    window.connect_close_request(|_| {
        hide_notification_center();
        glib::Propagation::Stop
    });

    let app_c = app.clone();
    let center = Center::new(&window, move |event| handle_center_event(&app_c, event));
    center.set_dark(NOTIF_DARK_ACTIVE.with(|c| c.get()));
    NOTIFICATION_CENTER.with(|cell| *cell.borrow_mut() = Some(center.clone()));
    center
}

fn handle_center_event(app: &Application, event: CenterEvent) {
    let forget = |id: u32| {
        NOTIFICATION_HISTORY.with(|h| {
            h.borrow_mut().remove(id);
        });
        close_banner_immediately(id, false);
    };
    match event {
        CenterEvent::Activate(id) => {
            note_opened(id);
            let rec = NOTIFICATION_HISTORY.with(|h| h.borrow().get(id).cloned());
            if let Some(rec) = rec {
                activate_notification_source_app(
                    id,
                    &rec.desktop_entry,
                    &rec.app_name,
                    &rec.app_icon,
                    rec.has_default_action,
                );
            }
            forget(id);
            hide_notification_center();
        }
        CenterEvent::Action { id, key } => {
            note_opened(id);
            emit_dbus_action(id, &key);
            emit_dbus_closed(id, 2);
            forget(id);
        }
        // La notificación se queda: es la app quien la cierra si quiere al recibir la respuesta.
        CenterEvent::Reply { id, text } => {
            note_opened(id);
            emit_dbus_signal(DbusSignalCmd::Replied { id, text });
        }
        CenterEvent::KeepApp { id, quietly } => {
            let rec = NOTIFICATION_HISTORY.with(|h| h.borrow().get(id).cloned());
            if let Some(rec) = rec {
                Habits::update(|h| h.keep(rec.rule_name()));
                if quietly {
                    change_app_rule(&rec, |rule| {
                        rule.desktop = false;
                        rule.sound = false;
                    });
                }
            }
        }
        CenterEvent::Dismiss(ids) => ids.into_iter().for_each(forget),
        CenterEvent::ClearAll => NOTIFICATION_HISTORY.with(|h| h.borrow_mut().clear()),
        CenterEvent::Unfolded => {}
        CenterEvent::EditWidgets => return edit_widgets(app),
        CenterEvent::EditDone => return end_widget_editing(),
        CenterEvent::Widget(action) => return run_widget_action(action),
        CenterEvent::NotificationSettings => open_settings_panel("notifications"),
        CenterEvent::FocusOff => turn_focus_off(),
        CenterEvent::MuteApp(id) => {
            let rec = NOTIFICATION_HISTORY.with(|h| h.borrow().get(id).cloned());
            if let Some(rec) = rec {
                Habits::update(|h| h.forget(rec.rule_name()));
                change_app_rule(&rec, |rule| rule.enabled = false);
                let ids = NOTIFICATION_HISTORY.with(|h| h.borrow_mut().remove_app(rec.rule_name()));
                ids.into_iter().for_each(|id| close_banner_immediately(id, false));
            }
        }
    }
    refresh_notification_center_if_open(app);
}

fn edit_widgets(app: &Application) {
    if let Some(center) = notification_center() {
        center.set_editing(true);
        desktop::set_editing(true);
        gallery::show(app, &center, end_widget_editing);
    }
}

/// «Editar widgets» desde el escritorio: un clic en la galería lo pone en él.
fn edit_desktop_widgets() {
    let Some(app) = gio::Application::default().and_downcast::<Application>() else { return };
    gallery::set_to_desktop(true);
    show_notification_center(&app);
    edit_widgets(&app);
}

fn end_widget_editing() {
    if let Some(center) = notification_center() {
        center.set_editing(false);
    }
    desktop::set_editing(false);
    gallery::hide();
    gallery::set_to_desktop(false);
}

/// Lo que abre un clic en un widget.
fn run_widget_action(action: WidgetAction) {
    match action {
        WidgetAction::Settings(panel) => return open_settings_panel(panel),
        WidgetAction::Open(path) => {
            let uri = gio::File::for_path(&path).uri();
            if let Err(err) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
                tracing::warn!("No se pudo abrir lo que pide el widget: {err}");
            }
        }
        WidgetAction::Note(id) => {
            let mut cmd = std::process::Command::new("malus-de-notes");
            if let Some(id) = id {
                cmd.arg("--open").arg(id);
            }
            malus_de_common::config::apply_isolated_environment(&mut cmd);
            if let Err(err) = cmd.spawn() {
                tracing::warn!("No se pudo abrir Notas: {err}");
            }
        }
        WidgetAction::Launch { icon, command } => open_app(&icon, &command),
        WidgetAction::App(ids) => {
            let Some(app) = ids.iter().find_map(|id| malus_de_common::apps::application_for_window(id)) else { return };
            open_app(ids[0], &app.exec);
        }
        WidgetAction::Shelf { .. } => {
            // El estante sale en la misma pantalla: que el centro no lo tape.
            let _ = send_ipc_message(&IpcMessage::ToggleShelf);
        }
        // Las resuelve el propio widget.
        WidgetAction::Media { .. } | WidgetAction::NextTip | WidgetAction::ChooseCity => return,
    }
    hide_notification_center();
}

/// Trae al frente la app si ya está abierta; si no, la abre.
fn open_app(id: &str, command: &str) {
    let running = RUNNING_APPS_CACHE.with(|cell| cell.borrow().clone());
    if let Some(app_id) = resolve_target_running_app(&running, id, "", "").filter(|_| !id.is_empty()) {
        let _ = send_ipc_message(&IpcMessage::ActivateApp { app_id });
    } else if let Err(err) = malus_de_common::apps::spawn_desktop_command(command, None) {
        tracing::warn!("No se pudo abrir la app del widget: {err}");
    }
}

fn open_settings_panel(panel: &str) {
    let mut cmd = std::process::Command::new("malus-de-settings");
    cmd.arg("--panel").arg(panel);
    malus_de_common::config::apply_isolated_environment(&mut cmd);
    if let Err(e) = cmd.spawn() {
        tracing::warn!("No se pudo abrir Ajustes: {e}");
    }
    hide_notification_center();
}

/// Cambia la regla de la app de `rec`, la misma que se ve en Ajustes.
fn change_app_rule(
    rec: &NotificationRecord,
    change: impl FnOnce(&mut AppNotificationRule),
) {
    let name = rec.rule_name();
    let mut cfg = NotificationsConfig::load();
    let mut rule = cfg.rule_for_sender(name, &rec.app_name);
    change(&mut rule);
    cfg.set_rule_for_app(name, rule);
    match cfg.save() {
        Ok(()) => {
            let _ = send_ipc_message(&IpcMessage::ReloadNotificationsConfig);
        }
        Err(e) => tracing::warn!("No se pudo guardar la regla de notificaciones: {e}"),
    }
}

fn turn_focus_off() {
    if let Err(err) = FocusConfig::turn(None, None) {
        tracing::warn!("No se pudo apagar el enfoque: {err}");
    }
}

/// Ha cambiado el enfoque: lo sabe la lista y se les dice a las apps.
pub fn focus_changed() {
    if let Some(center) = notification_center() {
        sync_notification_center(&center);
    }
    DBUS_SIGNAL_TX.with_borrow(|tx| {
        if let Some(tx) = tx {
            let _ = tx.try_send(DbusSignalCmd::FocusChanged);
        }
    });
}

fn unix_now() -> i64 {
    glib::DateTime::now_utc().map_or(0, |d| d.to_unix())
}

/// Cuenta un aviso nuevo de su app. Los que la app actualiza en su sitio no cuentan otra vez.
fn note_arrival(rec: &NotificationRecord) {
    if NOTIFICATION_HISTORY.with(|h| h.borrow().get(rec.id).is_none()) {
        Habits::update(|h| h.arrived(rec.rule_name(), rec.received_at));
        let name = rec.rule_name().to_string();
        gio::spawn_blocking(move || malus_de_common::usage::count_notification(&name));
    }
}

/// Se abrió, se contestó o se usó un botón de `id`: esos avisos interesan.
fn note_opened(id: u32) {
    let rec = NOTIFICATION_HISTORY.with(|h| h.borrow().get(id).cloned());
    if let Some(rec) = rec {
        Habits::update(|h| h.opened(rec.rule_name()));
    }
}

/// Pregunta «¿Seguir recibiendo…?» en el aviso más reciente de una app ignorada; solo una a la vez.
fn mark_question(groups: &mut [NotificationGroup], cfg: &NotificationsConfig) {
    let habits = Habits::load();
    let now = unix_now();
    let asks = |rec: &NotificationRecord| {
        rec.can_ask_to_keep()
            && habits.should_ask(rec.rule_name(), now)
            && cfg.rule_for_sender(rec.rule_name(), &rec.app_name).desktop
    };
    if let Some(rec) = groups.iter_mut().filter_map(|g| g.items.first_mut()).find(|r| asks(r)) {
        rec.asks_to_keep = true;
    }
}

/// Lleva el historial y el Enfoque activo a la lista.
fn sync_notification_center(center: &Rc<Center>) {
    let cfg = NotificationsConfig::load();
    let records: Vec<NotificationRecord> = NOTIFICATION_HISTORY.with_borrow(|h| {
        h.records()
            .iter()
            .map(|r| (r, cfg.rule_for_sender(r.rule_name(), &r.app_name)))
            .filter(|(_, rule)| rule.center)
            .map(|(r, rule)| presented(r, &cfg, &rule, false))
            .collect()
    });
    let mut groups = grouped(records);
    for group in &mut groups {
        if center.is_expanded(&group.group_key) {
            // Desplegado se lee todo tal cual.
            group.items.iter_mut().for_each(|r| r.gist = None);
        } else if let Some(gist) = group_gist(&group.items, &cfg, false) {
            group.items[0].gist = Some(gist);
        }
    }
    mark_question(&mut groups, &cfg);
    let focus = FocusConfig::load()
        .active_mode_now()
        .map(|mode| tf("notifications.focus_active", &[("name", mode.display_name())]));
    center.sync(&groups, focus);
}

fn hide_notification_center() {
    if let Some(center) = notification_center() {
        center.hide();
    }
}

fn hide_notification_center_immediately() {
    if let Some(center) = notification_center() {
        center.hide_now();
    }
}

fn show_notification_center(app: &Application) -> Rc<Center> {
    let center = ensure_notification_center(app);
    apply_notification_theme_now(None);
    if !center.is_open() {
        // Los globos que quedan están también en la lista.
        let banners: Vec<u32> = ACTIVE_BANNERS.with_borrow(|list| list.iter().map(|b| b.id).collect());
        banners.into_iter().for_each(begin_slide_out_close);
        sync_center_top_margin(&center.window);
        sync_notification_center(&center);
        center.show();
    }
    center
}

fn toggle_notification_center(app: &Application, expand_group: Option<String>) {
    match expand_group {
        Some(group) => show_notification_center(app).expand_group(&group),
        None if is_notification_center_open() => hide_notification_center(),
        None => {
            show_notification_center(app);
        }
    }
}

fn refresh_notification_center_if_open(_app: &Application) {
    if let Some(center) = notification_center().filter(|c| c.is_open()) {
        sync_notification_center(&center);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_and_muted_notifications_make_no_sound() {
        let hints = |pairs: &[(&str, Value<'static>)]| -> HashMap<String, Value<'static>> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.try_clone().unwrap())).collect()
        };
        let named = ("sound-name", Value::from("message-new-instant"));
        assert!(wants_sound(&hints(&[]), false));
        assert!(!wants_sound(&hints(&[]), true));
        assert!(wants_sound(&hints(&[("suppress-sound", Value::from(false))]), false));
        assert!(wants_sound(&hints(&[(named.0, named.1.try_clone().unwrap())]), true));
        assert!(!wants_sound(&hints(&[named, ("suppress-sound", Value::from(true))]), false));
    }

    #[test]
    fn theme_css_adapts_for_light_and_dark_modes_without_white_border() {
        let light = build_notification_theme_css(false);
        assert!(light.contains("rgba(14, 16, 22, 0.94)"));
        assert!(!light.contains("border: 1px solid"));

        let dark = build_notification_theme_css(true);
        assert!(dark.contains("rgba(255, 255, 255, 0.95)"));
        assert!(!dark.contains("border: 1px solid"));
    }

    #[test]
    fn banner_cards_follow_the_painted_silhouette() {
        // 380 × 96 suelta: la tarjeta deja 8 px arriba y a la izquierda para la ✕.
        assert_eq!(banner_cards(380, 96, 0), [([8, 8, 372, 88], 44.0)]);
        // Apiladas: la de delante se acorta y las de detrás asoman 5 px cada una.
        assert_eq!(
            banner_cards(380, 106, 5),
            [([24, 18, 340, 88], 36.0), ([16, 13, 356, 88], 40.0), ([8, 8, 372, 88], 44.0)]
        );
        assert!(banner_cards(0, 0, 0).is_empty());
    }

    #[test]
    fn squircle_radius_and_damped_slide_animation_converge_smoothly() {
        assert!((CARD_SQUIRCLE_RADIUS - 44.0).abs() < f64::EPSILON);
        assert!((malus_de_ui::tokens::SQUIRCLE_EXPONENT - 4.2).abs() < f64::EPSILON);

        let mut x = BANNER_OFFSCREEN_START_RIGHT;
        let target = BANNER_RIGHT_MARGIN as f64;
        for _ in 0..45 {
            let next = step_damped(x, target, 0.016, ANIM_SPEED_SLIDE_IN);
            assert!(next >= x);
            assert!(next <= target);
            x = next;
        }
        assert!((x - target).abs() < 1e-6);

        let mut y = 240.0;
        let target_y = 34.0;
        for _ in 0..45 {
            let next = step_damped(y, target_y, 0.016, ANIM_SPEED_REFLOW);
            assert!(next <= y);
            assert!(next >= target_y);
            y = next;
        }
        assert!((y - target_y).abs() < 1e-6);
    }

    #[test]
    fn resolves_notification_click_target_and_default_action_cleanly() {
        assert!(has_default_notification_action(&[
            "default".to_string(),
            "Abrir".to_string(),
            "reply".to_string(),
            "Responder".to_string(),
        ]));
        assert!(!has_default_notification_action(&[
            "dismiss".to_string(),
            "Descartar".to_string(),
        ]));

        let running = vec![
            "org.mozilla.firefox".to_string(),
            "brave-origin".to_string(),
            "org.telegram.desktop".to_string(),
        ];
        assert_eq!(
            resolve_target_running_app(&running, "org.mozilla.firefox", "Firefox", "firefox")
                .as_deref(),
            Some("org.mozilla.firefox")
        );
        assert_eq!(
            resolve_target_running_app(&running, "", "Brave Origin", "brave-origin").as_deref(),
            Some("brave-origin")
        );
        assert_eq!(
            resolve_target_running_app(&running, "", "Telegram", "telegram").as_deref(),
            Some("org.telegram.desktop")
        );
        assert_eq!(
            resolve_target_running_app(&running, "", "App Inexistente", ""),
            None
        );

        assert!(should_skip_dock_push_badge("Malus DE", "", None, false));
        assert!(should_skip_dock_push_badge(
            "Firefox",
            "org.mozilla.firefox",
            Some("transfer.complete"),
            false
        ));
        assert!(!should_skip_dock_push_badge(
            "Firefox",
            "org.mozilla.firefox",
            None,
            false
        ));
    }

    #[test]
    fn compact_notification_text_caps_lines_blank_gaps_and_chars() {
        let raw = "\n\nLínea 1\n\n\nLínea 2\nLínea 3\nLínea 4\nLínea 5\n";
        assert_eq!(
            compact_notification_text(raw, 3, 200),
            "Línea 1\nLínea 2\nLínea 3…"
        );

        let long_single = "a".repeat(300);
        let capped = compact_notification_text(&long_single, 3, 20);
        assert_eq!(capped.chars().count(), 21);
        assert!(capped.ends_with('…'));

        assert_eq!(compact_notification_text("  Hola mundo  ", 3, 200), "Hola mundo");
    }
}

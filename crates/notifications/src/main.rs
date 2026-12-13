mod history;

use anyhow::Result;
use gio::prelude::ApplicationExtManual;
use glib::ControlFlow;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DrawingArea,
    EventControllerKey, EventControllerMotion, EventControllerScroll, EventControllerScrollFlags,
    GestureClick, Image, Label, Orientation, Overlay,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use history::{
    extract_hint_image, format_current_hhmm, notification_group_key, parse_notification_actions,
    resolve_expire_timeout_ms, should_hide_preview, NotificationAction, NotificationHistory,
    NotificationImage, NotificationRecord,
};
use libadwaita as adw;
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{ipc_socket_path, send_ipc_message, GlassRegion, IpcMessage};
use malus_de_common::logging::init_logging;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::f64::consts::FRAC_PI_2;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tracing::info;
use zbus::zvariant::Value;

static NOTIFICATION_COUNTER: AtomicU32 = AtomicU32::new(1);

// 8 px de margen superior/izquierdo reservados para el botón circular ✕ que sobresale de la esquina.
// El radio (44 px) y exponente squircle (4.2) coinciden exactamente con `NOTIFICATION_CORNER_RADIUS` / `NOTIFICATION_CORNER_EXPONENT` del compositor.
const CLOSE_OVERHANG_PX: i32 = 8;
const CARD_SQUIRCLE_RADIUS: f64 = 44.0;
const CENTER_CARD_SQUIRCLE_RADIUS: f64 = CARD_SQUIRCLE_RADIUS;
const CENTER_EDIT_BTN_SQUIRCLE_RADIUS: f64 = 16.0;
const CARD_SQUIRCLE_EXPONENT: f64 = 4.2;
const SQUIRCLE_EXPONENT: f64 = 4.2;

const BANNER_TOP_BASE: i32 = 34;
const BANNER_RIGHT_MARGIN: i32 = 14;
const BANNER_STACK_GAP: i32 = 10;
const BANNER_DEFAULT_WIDTH: i32 = 380;
const BANNER_DEFAULT_HEIGHT: i32 = 96;
const BANNER_TITLE_MAX_LINES: i32 = 2;
const BANNER_BODY_MAX_LINES: i32 = 3;
const CENTER_TITLE_MAX_LINES: i32 = 2;
const CENTER_BODY_MAX_LINES: i32 = 4;
const NOTIF_TITLE_MAX_CHARS: usize = 120;
const NOTIF_BODY_MAX_CHARS: usize = 260;
const BANNER_OFFSCREEN_START_RIGHT: f64 = -410.0;
const CENTER_TOP_MARGIN: i32 = 10;
const CENTER_RIGHT_MARGIN: i32 = 10;
const CENTER_OFFSCREEN_RIGHT: f64 = -400.0;
const ANIM_SPEED_SLIDE_IN: f64 = 15.0;
const ANIM_SPEED_SLIDE_OUT: f64 = 16.0;
const ANIM_SPEED_REFLOW: f64 = 14.0;
const CENTER_ANIM_SPEED_IN: f64 = 14.5;
const CENTER_ANIM_SPEED_OUT: f64 = 16.5;
const ANIM_EPSILON_PX: f64 = 0.65;
// Coincide con `BLACK_HOLE_DURATION` (680 ms) del compositor para que los globos inferiores
// esperen a que termine el efecto Agujero Negro antes de deslizarse hacia arriba.
const BLACK_HOLE_SLOT_HOLD_MS: u64 = 660;

struct BannerEntry {
    id: u32,
    group_key: String,
    grouped_ids: Vec<u32>,
    window: Option<ApplicationWindow>,
    bg: Option<DrawingArea>,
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

#[derive(Clone)]
struct CenterGlassEntry {
    widget: gtk4::Widget,
    radius: f32,
    is_capsule: bool,
    exponent: Option<f32>,
    inset_top_left_px: i32,
    bottom_trim_px: i32,
}

#[derive(Clone)]
struct CenterVisibleRow {
    revealer: gtk4::Revealer,
    content: gtk4::Widget,
    group_key: String,
    glass_widgets: Vec<gtk4::Widget>,
}

struct NotificationCenterRuntime {
    window: ApplicationWindow,
    list_box: GtkBox,
    focus_bar: GtkBox,
    focus_lbl: Label,
    edit_btn: Button,
    clear_btn: Button,
    glass_widgets: Vec<CenterGlassEntry>,
    visible_rows: Vec<CenterVisibleRow>,
    deleting_in_progress: bool,
    scroll_offset: usize,
    max_scroll_offset: usize,
    is_open: bool,
    current_right: f64,
    target_right: f64,
    last_applied_right: i32,
}

thread_local! {
    static NOTIF_HOLD_GUARD: RefCell<Option<gio::ApplicationHoldGuard>> =
        const { RefCell::new(None) };
    static NOTIF_THEME_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static NOTIF_GLASS_MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> =
        const { RefCell::new(None) };
    static NOTIF_DARK_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static NOTIF_OPACITY: Cell<f64> =
        const { Cell::new(malus_de_common::config::DEFAULT_NOTIFICATIONS_BACKGROUND_OPACITY as f64) };
    static NOTIF_REFRACTION_ENABLED: Cell<bool> = const { Cell::new(false) };
    static SESSION_LOCKED: Cell<bool> = const { Cell::new(false) };
    static ACTIVE_BANNERS: RefCell<Vec<BannerEntry>> = const { RefCell::new(Vec::new()) };
    static NOTIFICATION_HISTORY: RefCell<NotificationHistory> =
        RefCell::new(NotificationHistory::default());
    static EXPANDED_CENTER_GROUPS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static NOTIFICATION_CENTER: RefCell<Option<NotificationCenterRuntime>> =
        const { RefCell::new(None) };
    static CENTER_CARD_BGS: RefCell<Vec<glib::WeakRef<DrawingArea>>> =
        const { RefCell::new(Vec::new()) };
    static LAST_SENT_CENTER_GLASS: RefCell<Option<Vec<GlassRegion>>> =
        const { RefCell::new(None) };
    static RUNNING_APPS_CACHE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static DBUS_SIGNAL_TX: RefCell<Option<async_channel::Sender<DbusSignalCmd>>> =
        const { RefCell::new(None) };
    static ANIM_RUNNING: Cell<bool> = const { Cell::new(false) };
    static ANIM_LAST_TICK: Cell<Option<Instant>> = const { Cell::new(None) };
    static CENTER_ANIM_RUNNING: Cell<bool> = const { Cell::new(false) };
    static CENTER_ANIM_LAST_TICK: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[derive(Debug, Clone)]
enum DbusSignalCmd {
    ActionInvoked { id: u32, action_key: String },
    NotificationClosed { id: u32, reason: u32 },
}

fn squircle_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, radius: f64) {
    squircle_path_with_exponent(cr, x, y, w, h, radius, SQUIRCLE_EXPONENT);
}

fn squircle_path_with_exponent(
    cr: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    exponent: f64,
) {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.5 {
        cr.rectangle(x, y, w, h);
        return;
    }

    let steps = 18usize;
    let inv_n = 2.0 / exponent.max(1.0);
    let corners = [
        (x + w - r, y + r, 1.0, -1.0, false),
        (x + w - r, y + h - r, 1.0, 1.0, true),
        (x + r, y + h - r, -1.0, 1.0, false),
        (x + r, y + r, -1.0, -1.0, true),
    ];

    cr.new_sub_path();
    let mut first = true;
    for (cx, cy, sx, sy, reverse) in corners {
        for i in 0..=steps {
            let t = if reverse {
                1.0 - (i as f64 / steps as f64)
            } else {
                i as f64 / steps as f64
            };
            let theta = t * FRAC_PI_2;
            let px = cx + sx * r * theta.sin().powf(inv_n);
            let py = cy + sy * r * theta.cos().powf(inv_n);
            if first {
                cr.move_to(px, py);
                first = false;
            } else {
                cr.line_to(px, py);
            }
        }
    }
    cr.close_path();
}

fn build_notification_theme_css(dark: bool) -> String {
    if dark {
        r#"
.notif-title,
.notif-center-title {
    color: rgba(255, 255, 255, 0.95);
}
.notif-body,
.notif-meta-time,
.notif-center-focus-label {
    color: rgba(235, 238, 246, 0.86);
}
.notif-app-icon,
button.notif-close-btn,
button.notif-close-btn image,
button.notif-center-card-close,
button.notif-center-card-close image,
button.notif-center-item-close,
button.notif-center-item-close image {
    color: rgba(255, 255, 255, 0.95);
}
button.notif-close-btn,
button.notif-center-card-close {
    background-color: rgba(52, 54, 64, 0.92);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.36);
}
button.notif-close-btn:hover,
button.notif-center-card-close:hover {
    background-color: rgba(72, 75, 88, 0.96);
}
button.notif-close-btn:active,
button.notif-center-card-close:active {
    background-color: rgba(40, 42, 50, 0.96);
}
button.notif-action-btn,
button.notif-stack-pill {
    background-color: rgba(255, 255, 255, 0.14);
    color: rgba(255, 255, 255, 0.95);
}
button.notif-action-btn:hover,
button.notif-stack-pill:hover {
    background-color: rgba(255, 255, 255, 0.22);
}
button.notif-center-footer-btn {
    background-color: rgba(48, 52, 64, 0.48);
    color: rgba(255, 255, 255, 0.94);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.22), inset 0 1px 0 rgba(255, 255, 255, 0.28);
}
button.notif-center-footer-btn:hover {
    background-color: rgba(66, 72, 86, 0.62);
}
button.notif-center-footer-btn:active {
    background-color: rgba(38, 42, 52, 0.66);
}
button.notif-center-edit-squircle,
button.notif-center-edit-squircle:hover,
button.notif-center-edit-squircle:active {
    background-color: transparent;
    box-shadow: none;
}
.notif-center-focus-bar {
    background-color: rgba(114, 108, 245, 0.28);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.16);
}
.notif-actions-sep {
    background-color: rgba(255, 255, 255, 0.14);
}
.notif-center-silenced-badge {
    background-color: rgba(136, 128, 255, 0.28);
    color: rgba(236, 236, 255, 0.95);
}
button.notif-center-item-close {
    background-color: rgba(255, 255, 255, 0.16);
}
button.notif-center-item-close:hover {
    background-color: rgba(255, 255, 255, 0.28);
}
"#
        .to_string()
    } else {
        r#"
.notif-title,
.notif-center-title {
    color: rgba(14, 16, 22, 0.94);
}
.notif-body,
.notif-meta-time,
.notif-center-focus-label {
    color: rgba(18, 20, 26, 0.86);
}
.notif-app-icon,
button.notif-close-btn,
button.notif-close-btn image,
button.notif-center-card-close,
button.notif-center-card-close image,
button.notif-center-item-close,
button.notif-center-item-close image {
    color: rgba(14, 16, 22, 0.94);
}
button.notif-close-btn,
button.notif-center-card-close {
    background-color: rgba(236, 240, 248, 0.94);
    box-shadow: 0 2px 6px rgba(0, 0, 0, 0.16);
}
button.notif-close-btn:hover,
button.notif-center-card-close:hover {
    background-color: rgba(248, 250, 255, 0.98);
}
button.notif-close-btn:active,
button.notif-center-card-close:active {
    background-color: rgba(218, 224, 236, 0.96);
}
button.notif-action-btn,
button.notif-stack-pill {
    background-color: rgba(14, 18, 28, 0.08);
    color: rgba(14, 16, 22, 0.92);
}
button.notif-action-btn:hover,
button.notif-stack-pill:hover {
    background-color: rgba(14, 18, 28, 0.14);
}
button.notif-center-footer-btn {
    background-color: rgba(238, 244, 252, 0.48);
    color: rgba(22, 28, 38, 0.88);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.46), inset 0 1px 0 rgba(255, 255, 255, 0.62);
}
button.notif-center-footer-btn:hover {
    background-color: rgba(246, 250, 255, 0.66);
}
button.notif-center-footer-btn:active {
    background-color: rgba(222, 230, 242, 0.64);
}
button.notif-center-edit-squircle,
button.notif-center-edit-squircle:hover,
button.notif-center-edit-squircle:active {
    background-color: transparent;
    box-shadow: none;
}
.notif-center-focus-bar {
    background-color: rgba(238, 242, 252, 0.56);
    box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.42);
}
.notif-actions-sep {
    background-color: rgba(14, 16, 22, 0.12);
}
.notif-center-silenced-badge {
    background-color: rgba(88, 86, 214, 0.16);
    color: rgba(54, 52, 163, 0.96);
}
button.notif-center-item-close {
    background-color: rgba(255, 255, 255, 0.24);
}
button.notif-center-item-close:hover {
    background-color: rgba(255, 255, 255, 0.40);
}
"#
        .to_string()
    }
}

fn apply_notification_theme_now(dark_override: Option<bool>) {
    let dark = dark_override.unwrap_or_else(malus_de_common::config::is_dark_mode_active);
    let notif_cfg = malus_de_common::config::NotificationsConfig::load();
    let opacity = notif_cfg.clamped_background_opacity() as f64;
    let refraction_enabled = notif_cfg.effective_refraction_enabled();
    NOTIF_DARK_ACTIVE.with(|c| c.set(dark));
    NOTIF_OPACITY.with(|c| c.set(opacity));
    NOTIF_REFRACTION_ENABLED.with(|c| c.set(refraction_enabled));

    let css = build_notification_theme_css(dark);
    NOTIF_THEME_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
    ACTIVE_BANNERS.with(|cell| {
        for entry in cell.borrow().iter() {
            if let Some(ref bg) = entry.bg {
                bg.queue_draw();
            }
        }
    });
    CENTER_CARD_BGS.with(|cell| {
        cell.borrow_mut().retain(|weak| {
            if let Some(bg) = weak.upgrade() {
                bg.queue_draw();
                true
            } else {
                false
            }
        });
    });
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
}

#[derive(Debug, Clone)]
pub enum NotificationEvent {
    Show {
        msg: NotificationMsg,
        record: NotificationRecord,
    },
    RecordOnly(NotificationRecord),
    Close(u32),
    ThemeChanged(bool),
    RunningAppsChanged(Vec<String>),
    ToggleCenter,
    HideCenter,
    SessionLockChanged(bool),
    LanguageChanged,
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

fn emit_dbus_action(notif_id: u32, action_key: &str) {
    DBUS_SIGNAL_TX.with(|cell| {
        if let Some(tx) = cell.borrow().as_ref() {
            let _ = tx.send_blocking(DbusSignalCmd::ActionInvoked {
                id: notif_id,
                action_key: action_key.to_string(),
            });
        }
    });
}

fn emit_dbus_closed(notif_id: u32, reason: u32) {
    DBUS_SIGNAL_TX.with(|cell| {
        if let Some(tx) = cell.borrow().as_ref() {
            let _ = tx.send_blocking(DbusSignalCmd::NotificationClosed {
                id: notif_id,
                reason,
            });
        }
    });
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
        let group_key = notification_group_key(&desktop_entry, &app_name, &app_icon);

        let notif_cfg = malus_de_common::config::NotificationsConfig::load();
        let rule_key = if !app_name.trim().is_empty() {
            app_name.as_str()
        } else {
            desktop_entry.as_str()
        };
        let rule = notif_cfg.rule_for_app(rule_key);

        info!(
            "Notificación recibida [id={}] de '{}' (desktop_entry='{}'): '{}' - '{}'",
            id, app_name, desktop_entry, summary, body
        );

        if !rule.enabled {
            info!(
                "Notificación silenciada por preferencia de usuario para '{}'",
                rule_key
            );
            return id;
        }

        let focus_cfg = malus_de_common::config::FocusConfig::load();
        let (focus_silence_banner, focus_silence_badge) =
            focus_cfg.should_silence_notification(rule_key, &desktop_entry, urgency);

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

        let record = NotificationRecord {
            id,
            group_key: group_key.clone(),
            desktop_entry: desktop_entry.clone(),
            app_name: app_name.clone(),
            app_icon: app_icon.clone(),
            summary: summary.clone(),
            body: body.clone(),
            actions: parsed_actions.clone(),
            has_default_action,
            image: image.clone(),
            timestamp_label: format_current_hhmm(),
            silenced_by_focus: focus_silence_banner,
            urgency,
        };

        if focus_silence_banner {
            info!(
                "Notificación silenciada por modo de Enfoque activo para '{}' (archivada en Centro de Notificaciones)",
                rule_key
            );
            if !transient {
                let _ = self.sender.send(NotificationEvent::RecordOnly(record)).await;
            }
            return id;
        }

        if rule.style != malus_de_common::config::NotificationAlertStyle::None {
            let msg = NotificationMsg {
                id,
                group_key,
                desktop_entry,
                app_name,
                app_icon,
                summary,
                body,
                sound: rule.sound
                    && (hints.contains_key("sound-name") || !hints.contains_key("suppress-sound")),
                has_default_action,
                actions: parsed_actions,
                image,
                expire_timeout,
            };

            let _ = self
                .sender
                .send(NotificationEvent::Show { msg, record })
                .await;
        } else if !transient {
            let _ = self.sender.send(NotificationEvent::RecordOnly(record)).await;
        }

        id
    }

    async fn close_notification(&mut self, id: u32) {
        info!("Cierre de notificación solicitado para id={}", id);
        let _ = self.sender.send(NotificationEvent::Close(id)).await;
    }

    async fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["body", "actions", "icon-static", "persistence", "sound"]
    }

    async fn get_server_information(
        &self,
    ) -> (&'static str, &'static str, &'static str, &'static str) {
        ("Malus Notification Daemon", "Malus DE", "0.1.0", "1.2")
    }
}

fn main() -> Result<()> {
    init_logging("malus_de_notifications");
    let _ = malus_de_common::i18n::init();
    let _ = malus_de_common::config::setup_isolated_session_environment();
    info!("Iniciando Malus DE Notification Daemon (D-Bus / GTK4 Layer Shell)...");

    malus_de_common::wayland::wait_for_wayland(10);

    if let Err(err) = adw::init() {
        tracing::warn!("Aviso al inicializar libadwaita: {:?}", err);
    }

    let (sender, receiver) = async_channel::unbounded::<NotificationEvent>();
    let (dbus_sig_tx, dbus_sig_rx) = async_channel::unbounded::<DbusSignalCmd>();
    DBUS_SIGNAL_TX.with(|cell| {
        *cell.borrow_mut() = Some(dbus_sig_tx);
    });

    // Servidor D-Bus en hilo de fondo
    let s_clone = sender.clone();
    std::thread::spawn(move || {
        let rt = zbus::block_on(async {
            let connection = zbus::connection::Builder::session()?
                .serve_at(
                    "/org/freedesktop/Notifications",
                    NotificationServer { sender: s_clone },
                )?
                .build()
                .await?;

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
        if let Ok(stream) = UnixStream::connect(ipc_socket_path()) {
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
                        IpcMessage::HideNotificationCenter => {
                            let _ = ipc_tx.send_blocking(NotificationEvent::HideCenter);
                        }
                        IpcMessage::SessionLockChanged { locked } => {
                            let _ =
                                ipc_tx.send_blocking(NotificationEvent::SessionLockChanged(locked));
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

    let app = Application::builder()
        .application_id("org.malus.de.Notifications")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_startup(|app| {
        NOTIF_HOLD_GUARD.with(|cell| {
            *cell.borrow_mut() = Some(app.hold());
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
    });

    app.connect_activate(|_| {});

    let app_handle = app.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok(ev) = receiver.recv().await {
            match ev {
                NotificationEvent::Show { msg, record } => {
                    NOTIFICATION_HISTORY.with(|cell| cell.borrow_mut().push(record));
                    display_banner(&app_handle, msg);
                    refresh_notification_center_if_open(&app_handle);
                }
                NotificationEvent::RecordOnly(record) => {
                    NOTIFICATION_HISTORY.with(|cell| cell.borrow_mut().push(record));
                    refresh_notification_center_if_open(&app_handle);
                }
                NotificationEvent::Close(id) => {
                    NOTIFICATION_HISTORY.with(|cell| {
                        cell.borrow_mut().remove(id);
                    });
                    begin_slide_out_close(id);
                    refresh_notification_center_if_open(&app_handle);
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
                NotificationEvent::ToggleCenter => {
                    toggle_notification_center(&app_handle, None);
                }
                NotificationEvent::HideCenter => {
                    hide_notification_center();
                }
                NotificationEvent::SessionLockChanged(locked) => {
                    SESSION_LOCKED.with(|c| c.set(locked));
                    if locked {
                        hide_notification_center_immediately();
                    }
                }
                NotificationEvent::LanguageChanged => {
                    malus_de_common::i18n::reload_from_disk();
                    let mut visible_windows: Vec<(ApplicationWindow, f64)> = Vec::new();
                    NOTIFICATION_CENTER.with(|cell| {
                        if let Some(ref rt) = *cell.borrow() {
                            if rt.window.is_visible() && rt.window.opacity() > 0.05 {
                                visible_windows.push((rt.window.clone(), rt.window.opacity()));
                            }
                        }
                    });
                    ACTIVE_BANNERS.with(|cell| {
                        for banner in cell.borrow().iter() {
                            if let Some(ref win) = banner.window {
                                if win.is_visible() && win.opacity() > 0.05 {
                                    visible_windows.push((win.clone(), win.opacity()));
                                }
                            }
                        }
                    });
                    if visible_windows.is_empty() {
                        glib::idle_add_local_once(|| {
                            malus_de_common::i18n::exec_restart_self();
                        });
                    } else {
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
                            if t >= 1.0 {
                                malus_de_common::i18n::exec_restart_self();
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                }
            }
        }
    });

    app.run_with_args(&["malus-de-notifications"]);
    Ok(())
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

fn load_notification_image_pixbuf(image: &NotificationImage) -> Option<gtk4::gdk_pixbuf::Pixbuf> {
    match image {
        NotificationImage::Path(path) => {
            if !path.is_file() {
                return None;
            }
            gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 96, 96, true).ok()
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

        squircle_path(cr, 0.0, 0.0, wf, hf, 10.0);
        cr.clip();
        cr.translate(ox, oy);
        cr.scale(scale, scale);
        cr.set_source_pixbuf(&pixbuf, 0.0, 0.0);
        let _ = cr.paint();
    });
    Some(area)
}

/// Construye el icono izquierdo de una tarjeta del Centro de Notificaciones al estilo macOS Tahoe:
/// si la notificación trae avatar/imagen, dibuja un avatar circular de 38 px con el distintivo
/// pequeño de la app en la esquina inferior derecha; en caso contrario usa el icono de la app.
fn build_center_avatar_widget(
    image: Option<&NotificationImage>,
    app_icon: &str,
    app_name: &str,
) -> gtk4::Widget {
    if let Some(pixbuf) = image.and_then(load_notification_image_pixbuf) {
        let pw = pixbuf.width() as f64;
        let ph = pixbuf.height() as f64;
        if pw > 0.0 && ph > 0.0 {
            let avatar = DrawingArea::builder()
                .content_width(38)
                .content_height(38)
                .halign(Align::Start)
                .valign(Align::Center)
                .build();
            avatar.set_size_request(38, 38);
            avatar.set_draw_func(move |_, cr, w, h| {
                let wf = w as f64;
                let hf = h as f64;
                if wf <= 1.0 || hf <= 1.0 {
                    return;
                }
                let r = wf.min(hf) * 0.5;
                let scale = (wf / pw).max(hf / ph);
                let draw_w = pw * scale;
                let draw_h = ph * scale;
                let ox = (wf - draw_w) * 0.5;
                let oy = (hf - draw_h) * 0.5;

                cr.arc(wf * 0.5, hf * 0.5, r, 0.0, std::f64::consts::TAU);
                cr.clip();
                cr.translate(ox, oy);
                cr.scale(scale, scale);
                cr.set_source_pixbuf(&pixbuf, 0.0, 0.0);
                let _ = cr.paint();
            });

            let badge_box = GtkBox::builder()
                .css_classes(["notif-center-avatar-badge"])
                .halign(Align::End)
                .valign(Align::End)
                .build();
            let badge_ico = resolve_notification_icon(app_icon, app_name, 15);
            badge_ico.remove_css_class("notif-app-icon");
            badge_box.append(&badge_ico);

            let wrap = Overlay::builder()
                .css_classes(["notif-center-avatar-wrap"])
                .halign(Align::Start)
                .valign(Align::Center)
                .build();
            wrap.set_size_request(42, 40);
            wrap.set_child(Some(&avatar));
            wrap.add_overlay(&badge_box);
            return wrap.upcast();
        }
    }

    let icon = resolve_notification_icon(app_icon, app_name, 38);
    icon.set_valign(Align::Center);
    icon.upcast()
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
    exponent: f64,
    is_dark: bool,
    refraction_enabled: bool,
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
    squircle_path_with_exponent(cr, x, y, w, h, effective_r, exponent);
    let _ = cr.clip();

    // 1. Velo interior sutil en los bordes superior e inferior (omitido en modo refracción Liquid Glass)
    if !reduce_transparency && !refraction_enabled {
        let sheen = gtk4::cairo::LinearGradient::new(x, y, x, y + h);
        let (ts, bs) = if is_dark { (0.055, 0.03) } else { (0.12, 0.06) };
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(x, y, w, h);
        let _ = cr.fill();
    }

    // 2. Capas emplumadas difuminadas + filo exterior (idéntico al Dock y Centro de Control)
    let (top_peak, bot_peak) = if reduce_transparency {
        if is_dark {
            (0.14, 0.08)
        } else {
            (0.22, 0.14)
        }
    } else if refraction_enabled {
        if is_dark {
            (0.15, 0.11)
        } else {
            (0.20, 0.16)
        }
    } else if is_dark {
        (0.24, 0.15)
    } else {
        (0.34, 0.22)
    };

    let feather_layers: &[(f64, f64, f64)] = if refraction_enabled && !reduce_transparency {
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
        squircle_path_with_exponent(
            cr,
            x + inset,
            y + inset,
            iw,
            ih,
            (effective_r - inset).max(1.0),
            exponent,
        );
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

/// Dibuja en Cairo el fondo squircle (`n = 4.2`, `r = 38`) y, cuando `stacked_count > 1`,
/// añade tarjetas translúcidas apiladas detrás al estilo de las pilas de macOS.
fn build_squircle_bg(
    stacked_count: usize,
    has_actions: bool,
    footer_height: Rc<Cell<f64>>,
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
        let bg_a = if reduce_transparency {
            0.96
        } else {
            NOTIF_OPACITY.with(|c| c.get()).clamp(0.0, 0.95)
        };
        let refraction_enabled = NOTIF_REFRACTION_ENABLED.with(|c| c.get());

        // Tarjetas apiladas detrás (de más profunda a más cercana)
        if bg_a > 0.001 {
            for depth in (1..=extra_layers).rev() {
                let inset_x = depth as f64 * 8.0;
                let offset_y = depth as f64 * 5.0;
                if cw > inset_x * 2.0 + 16.0 {
                    squircle_path_with_exponent(
                        cr,
                        cx + inset_x,
                        cy + offset_y,
                        cw - inset_x * 2.0,
                        ch,
                        (CARD_SQUIRCLE_RADIUS - depth as f64 * 4.0).max(20.0),
                        CARD_SQUIRCLE_EXPONENT,
                    );
                    let factor = if depth == 2 { 0.42 } else { 0.64 };
                    let a = (bg_a * factor).clamp(0.0, 0.72);
                    if dark {
                        cr.set_source_rgba(30.0 / 255.0, 32.0 / 255.0, 40.0 / 255.0, a);
                    } else {
                        cr.set_source_rgba(232.0 / 255.0, 236.0 / 255.0, 244.0 / 255.0, a);
                    }
                    let _ = cr.fill();
                }
            }

            squircle_path_with_exponent(
                cr,
                cx,
                cy,
                cw,
                ch,
                CARD_SQUIRCLE_RADIUS,
                CARD_SQUIRCLE_EXPONENT,
            );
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
                squircle_path_with_exponent(
                    cr,
                    cx,
                    cy,
                    cw,
                    ch,
                    CARD_SQUIRCLE_RADIUS,
                    CARD_SQUIRCLE_EXPONENT,
                );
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
        draw_card_glass_rim(
            cr,
            cx,
            cy,
            cw,
            ch,
            CARD_SQUIRCLE_RADIUS,
            CARD_SQUIRCLE_EXPONENT,
            dark,
            refraction_enabled,
        );
    });

    bg
}

/// Fondo de cristal Liquid Glass de una tarjeta individual del Centro de Notificaciones
/// (sin contenedor sólido detrás de la lista; admite hojas apiladas debajo cuando hay grupo o
/// más notificaciones ocultas al hacer scroll).
fn build_center_card_bg(extra_layers: usize) -> DrawingArea {
    let bg = DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .build();

    let extra_layers = extra_layers.min(2);
    bg.set_draw_func(move |_, cr, w, h| {
        let cx = CLOSE_OVERHANG_PX as f64;
        let cy = CLOSE_OVERHANG_PX as f64;
        let wf = (w as f64) - cx;
        let stack_pad = (extra_layers as f64) * 6.0;
        let hf = (h as f64) - cy - stack_pad;
        if wf <= 4.0 || hf <= 4.0 {
            return;
        }
        let dark = NOTIF_DARK_ACTIVE.with(|c| c.get());
        let reduce_transparency = malus_de_common::config::load_reduce_transparency();
        let bg_a = if reduce_transparency {
            0.96
        } else {
            NOTIF_OPACITY.with(|c| c.get()).clamp(0.0, 0.95)
        };
        let refraction_enabled = NOTIF_REFRACTION_ENABLED.with(|c| c.get());

        for depth in (1..=extra_layers).rev() {
            let inset_x = depth as f64 * 8.0;
            let offset_y = depth as f64 * 6.0;
            if wf > inset_x * 2.0 + 16.0 {
                let sheet_r = (CENTER_CARD_SQUIRCLE_RADIUS - depth as f64 * 3.0).max(16.0);
                let factor = if depth == 2 { 0.46 } else { 0.68 };
                let a = (bg_a.max(0.24) * factor).clamp(0.12, 0.72);
                squircle_path_with_exponent(
                    cr,
                    cx + inset_x,
                    cy + offset_y,
                    wf - inset_x * 2.0,
                    hf,
                    sheet_r,
                    CARD_SQUIRCLE_EXPONENT,
                );
                if dark {
                    cr.set_source_rgba(34.0 / 255.0, 38.0 / 255.0, 48.0 / 255.0, a);
                } else {
                    cr.set_source_rgba(232.0 / 255.0, 240.0 / 255.0, 250.0 / 255.0, a);
                }
                let _ = cr.fill();

                // Borde inferior sutil para distinguir cada hoja apilada incluso en modo transparente
                squircle_path_with_exponent(
                    cr,
                    cx + inset_x + 0.5,
                    cy + offset_y + 0.5,
                    (wf - inset_x * 2.0 - 1.0).max(2.0),
                    (hf - 1.0).max(2.0),
                    (sheet_r - 0.5).max(1.0),
                    CARD_SQUIRCLE_EXPONENT,
                );
                cr.set_line_width(0.8);
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.14 * factor);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.32 * factor);
                }
                let _ = cr.stroke();
            }
        }

        if bg_a > 0.001 {
            squircle_path_with_exponent(
                cr,
                cx,
                cy,
                wf,
                hf,
                CENTER_CARD_SQUIRCLE_RADIUS,
                CARD_SQUIRCLE_EXPONENT,
            );
            if dark {
                cr.set_source_rgba(36.0 / 255.0, 40.0 / 255.0, 50.0 / 255.0, bg_a);
            } else {
                cr.set_source_rgba(242.0 / 255.0, 247.0 / 255.0, 255.0 / 255.0, bg_a);
            }
            let _ = cr.fill();
        }

        draw_card_glass_rim(
            cr,
            cx,
            cy,
            wf,
            hf,
            CENTER_CARD_SQUIRCLE_RADIUS,
            CARD_SQUIRCLE_EXPONENT,
            dark,
            refraction_enabled,
        );
    });

    bg
}

/// Envuelve el contenido de una tarjeta del centro en un `Overlay` con fondo de cristal propio
/// (reservando `CLOSE_OVERHANG_PX` arriba y a la izquierda igual que los banners flotantes)
/// y devuelve `(overlay, bg, bottom_stack_trim_px)` para registrar su región exacta de cristal GPU.
fn wrap_center_card(
    content: &GtkBox,
    stacked_count: usize,
    extra_bottom_stack: usize,
) -> (Overlay, DrawingArea, i32) {
    let extra_layers = stacked_count
        .saturating_sub(1)
        .max(extra_bottom_stack)
        .min(2);
    let bottom_trim_px = (extra_layers as i32) * 6;
    content.set_margin_start(CLOSE_OVERHANG_PX);
    content.set_margin_top(CLOSE_OVERHANG_PX);
    if bottom_trim_px > 0 {
        content.set_margin_bottom(bottom_trim_px);
    }
    let bg = build_center_card_bg(extra_layers);
    CENTER_CARD_BGS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        list.push(bg.downgrade());
    });
    let overlay = Overlay::builder()
        .css_classes(["notif-center-card-slot"])
        .hexpand(true)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(content);
    overlay.set_measure_overlay(content, true);
    (overlay, bg, bottom_trim_px)
}

/// Dibuja un botón flotante del Centro de Notificaciones con geometría squircle (`n = 4.2`, idéntica a «Editar controles»)
/// en Cairo, borde especular continuo y reacción de hover, alineado al blur/refracción GPU del compositor.
fn wrap_center_squircle_button(btn: &Button, radius: f64) -> Overlay {
    let hovered = Rc::new(Cell::new(false));
    let bg = DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .build();

    {
        let hov = hovered.clone();
        bg.set_draw_func(move |_, cr, w, h| {
            let wf = w as f64;
            let hf = h as f64;
            if wf <= 4.0 || hf <= 4.0 {
                return;
            }
            let dark = NOTIF_DARK_ACTIVE.with(|c| c.get());
            let reduce_transparency = malus_de_common::config::load_reduce_transparency();
            let base_a = if reduce_transparency {
                0.92
            } else {
                NOTIF_OPACITY.with(|c| c.get()).clamp(0.0, 0.95)
            };
            let refraction_enabled = NOTIF_REFRACTION_ENABLED.with(|c| c.get());
            let is_hov = hov.get();
            let eff_r = radius.min(wf * 0.5).min(hf * 0.5);
            let fill_a = if is_hov {
                (base_a + 0.10).min(0.96)
            } else {
                base_a
            };

            if fill_a > 0.001 {
                squircle_path_with_exponent(cr, 0.0, 0.0, wf, hf, eff_r, SQUIRCLE_EXPONENT);
                if dark {
                    cr.set_source_rgba(48.0 / 255.0, 52.0 / 255.0, 64.0 / 255.0, fill_a);
                } else {
                    cr.set_source_rgba(238.0 / 255.0, 244.0 / 255.0, 252.0 / 255.0, fill_a);
                }
                let _ = cr.fill();
            }

            // Reflejo de cristal líquido squircle (n = 4.2), idéntico a «Editar controles» del Centro de Control
            draw_card_glass_rim(
                cr,
                0.0,
                0.0,
                wf,
                hf,
                eff_r,
                SQUIRCLE_EXPONENT,
                dark,
                refraction_enabled,
            );
        });
    }

    CENTER_CARD_BGS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        list.push(bg.downgrade());
    });

    let motion = EventControllerMotion::new();
    {
        let hov = hovered.clone();
        let bg_c = bg.clone();
        motion.connect_enter(move |_, _, _| {
            hov.set(true);
            bg_c.queue_draw();
        });
    }
    {
        let hov = hovered.clone();
        let bg_c = bg.clone();
        motion.connect_leave(move |_| {
            hov.set(false);
            bg_c.queue_draw();
        });
    }
    btn.add_controller(motion);

    let overlay = Overlay::builder().build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(btn);
    overlay.set_measure_overlay(btn, true);
    overlay
}

fn display_banner(app: &Application, msg: NotificationMsg) {
    let notif_cfg = malus_de_common::config::NotificationsConfig::load();
    let app_rule = notif_cfg.rule_for_app(&msg.app_name);
    if !app_rule.enabled {
        info!(
            "Notificación suprimida por preferencias del usuario para '{}'",
            msg.app_name
        );
        return;
    }

    if msg.sound && app_rule.sound {
        if let Some(display) = gtk4::gdk::Display::default() {
            display.beep();
        } else {
            tracing::warn!(
                "No se pudo emitir el sonido de notificación: no hay pantalla GTK disponible"
            );
        }
    }

    if app_rule.style == malus_de_common::config::NotificationAlertStyle::None {
        return;
    }

    // Si el Centro de Notificaciones o el Centro de Control están abiertos, cerrarlos primero
    // para que el banner entrante nunca se solape encima de los paneles.
    if is_notification_center_open() {
        hide_notification_center_immediately();
    }
    let _ = send_ipc_message(&IpcMessage::HideControlCenter);

    apply_notification_theme_now(None);

    let preview_mode = notif_cfg.effective_preview_mode(&msg.app_name);
    let hide_preview = should_hide_preview(preview_mode, SESSION_LOCKED.get());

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
    let bg = build_squircle_bg(stacked_count, has_action_footer, footer_height.clone());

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
            .margin_top(8)
            .build();
        footer.append(&actions_sep);

        let actions_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .css_classes(["notif-actions-row"])
            .homogeneous(true)
            .margin_start(16)
            .margin_end(18)
            .margin_bottom(10)
            .build();
        for action in &msg.actions {
            let btn = Button::builder()
                .label(&action.label)
                .css_classes(["notif-action-btn"])
                .has_frame(false)
                .hexpand(true)
                .valign(Align::Center)
                .build();
            let action_key = action.key.clone();
            let app_c = app.clone();
            btn.connect_clicked(move |_| {
                emit_dbus_action(notif_id, &action_key);
                emit_dbus_closed(notif_id, 2);
                NOTIFICATION_HISTORY.with(|cell| {
                    cell.borrow_mut().remove(notif_id);
                });
                begin_slide_out_close(notif_id);
                refresh_notification_center_if_open(&app_c);
            });
            actions_row.append(&btn);
        }
        footer.append(&actions_row);
        banner.append(&footer);

        let fh_c = footer_height.clone();
        let bg_c = bg.clone();
        let footer_c = footer.clone();
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            // El divisor tiene 12 px de margen superior; teñimos solo desde el divisor al borde.
            let h = (footer_c.height() as f64 - 12.0).max(0.0);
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
                close_banner_immediately(notif_id, true);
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

    if let Some(timeout_ms) = resolve_expire_timeout_ms(msg.expire_timeout, app_rule.style) {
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

#[allow(clippy::too_many_arguments)]
fn clip_center_glass_region_in_rect(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    clip_x0: i32,
    clip_y0: i32,
    clip_x1: i32,
    clip_y1: i32,
    radius: f32,
    is_capsule: bool,
    exponent: Option<f32>,
) -> Option<GlassRegion> {
    if clip_x1 - clip_x0 < 8 || clip_y1 - clip_y0 < 8 || w < 4.0 || h < 4.0 {
        return None;
    }
    let x0 = x.round() as i32;
    let y0 = y.round() as i32;
    let x1 = (x + w).round() as i32;
    let y1 = (y + h).round() as i32;
    let cx0 = x0.clamp(clip_x0, clip_x1);
    let cy0 = y0.clamp(clip_y0, clip_y1);
    let cx1 = x1.clamp(clip_x0, clip_x1);
    let cy1 = y1.clamp(clip_y0, clip_y1);
    let rw = cx1 - cx0;
    let rh = cy1 - cy0;
    if rw < 6 || rh < 6 {
        return None;
    }
    Some(GlassRegion {
        x: cx0,
        y: cy0,
        width: rw,
        height: rh,
        radius,
        is_capsule,
        exponent,
    })
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn clip_center_glass_region(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    win_w: i32,
    win_h: i32,
    radius: f32,
    is_capsule: bool,
    exponent: Option<f32>,
) -> Option<GlassRegion> {
    clip_center_glass_region_in_rect(x, y, w, h, 0, 0, win_w, win_h, radius, is_capsule, exponent)
}

fn glass_regions_equal(a: &[GlassRegion], b: &[GlassRegion]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(lhs, rhs)| {
            lhs.x == rhs.x
                && lhs.y == rhs.y
                && lhs.width == rhs.width
                && lhs.height == rhs.height
                && (lhs.radius - rhs.radius).abs() < 0.25
                && lhs.is_capsule == rhs.is_capsule
                && match (lhs.exponent, rhs.exponent) {
                    (Some(le), Some(re)) => (le - re).abs() < 0.05,
                    (None, None) => true,
                    _ => false,
                }
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CenterVisibleSlice {
    start_idx: usize,
    end_idx: usize,
    max_start: usize,
    hidden_above: usize,
    hidden_below: usize,
}

const CENTER_STACK_PEEK_RESERVE_PX: i32 = 14;

/// Calcula la ventana de tarjetas **completas** del Centro de Notificaciones que caben dentro de
/// `available_height` sin cortar ninguna tarjeta por la mitad, reservando espacio para las hojas
/// apiladas cuando quedan tarjetas por debajo.
fn compute_center_visible_slice(
    item_heights: &[i32],
    gap: i32,
    available_height: i32,
    requested_offset: usize,
) -> CenterVisibleSlice {
    let n = item_heights.len();
    if n == 0 {
        return CenterVisibleSlice {
            start_idx: 0,
            end_idx: 0,
            max_start: 0,
            hidden_above: 0,
            hidden_below: 0,
        };
    }

    let avail = available_height.max(80);
    let total_all: i32 =
        item_heights.iter().copied().sum::<i32>() + gap * (n.saturating_sub(1) as i32);
    if total_all <= avail {
        return CenterVisibleSlice {
            start_idx: 0,
            end_idx: n,
            max_start: 0,
            hidden_above: 0,
            hidden_below: 0,
        };
    }

    // Calcular `max_start` desde el final para que al hacer scroll hasta abajo se aproveche toda la altura
    let mut tail_h = 0i32;
    let mut max_start = n - 1;
    for i in (0..n).rev() {
        let extra = if i == n - 1 {
            item_heights[i]
        } else {
            item_heights[i] + gap
        };
        if i == n - 1 || tail_h + extra <= avail {
            tail_h += extra;
            max_start = i;
        } else {
            break;
        }
    }

    let start = requested_offset.min(max_start);
    let mut used = 0i32;
    let mut end = start;
    for (offset, &h) in item_heights[start..].iter().enumerate() {
        let idx = start + offset;
        let has_more_after = idx + 1 < n;
        let peek_reserve = if has_more_after {
            CENTER_STACK_PEEK_RESERVE_PX
        } else {
            0
        };
        let next_used = if offset == 0 { h } else { used + gap + h };
        if offset == 0 || next_used + peek_reserve <= avail {
            used = next_used;
            end = idx + 1;
        } else {
            break;
        }
    }

    CenterVisibleSlice {
        start_idx: start,
        end_idx: end,
        max_start,
        hidden_above: start,
        hidden_below: n.saturating_sub(end),
    }
}

/// Altura vertical útil disponible en el monitor actual para las tarjetas del Centro de Notificaciones
/// (descontando barra superior, Dock inferior si está visible, pie «Editar widgets» y barra de Enfoque).
fn compute_center_available_list_height(window: &ApplicationWindow, focus_bar_visible: bool) -> i32 {
    let mon_h = gtk4::gdk::Display::default()
        .and_then(|display| {
            window
                .surface()
                .and_then(|surf| display.monitor_at_surface(&surf))
                .or_else(|| {
                    display
                        .monitors()
                        .item(0)
                        .and_then(|obj| obj.downcast::<gdk::Monitor>().ok())
                })
                .map(|m| m.geometry().height())
        })
        .unwrap_or(900);

    let top_reserved = malus_de_common::config::TOP_BAR_HEIGHT + CENTER_TOP_MARGIN;
    let dock_cfg = malus_de_common::config::DockConfig::load_or_create_default();
    let bottom_reserved = if dock_cfg.position == malus_de_common::config::DockPosition::Bottom
        && !dock_cfg.auto_hide
    {
        (dock_cfg.icon_size as i32 + dock_cfg.floating_gap as i32 + 34).max(76)
    } else {
        24
    };
    let footer_reserved = 58;
    let focus_reserved = if focus_bar_visible { 48 } else { 0 };
    (mon_h - top_reserved - bottom_reserved - footer_reserved - focus_reserved).max(200)
}

fn is_notification_center_open() -> bool {
    NOTIFICATION_CENTER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|rt| rt.is_open && rt.window.is_visible())
    })
}

const CENTER_LIST_WIDTH: i32 = 356 + CLOSE_OVERHANG_PX;
const CENTER_WINDOW_WIDTH: i32 = 360 + CLOSE_OVERHANG_PX;
const CENTER_LIST_GAP: i32 = 2;

fn send_notification_center_glass_regions_now() {
    let regions: Vec<GlassRegion> = NOTIFICATION_CENTER.with(|cell| {
        let borrow = cell.borrow();
        let Some(ref rt) = *borrow else {
            return Vec::new();
        };
        if !rt.window.is_visible() || !rt.window.is_mapped() {
            return Vec::new();
        }
        let win_w = rt.window.width();
        let win_h = rt.window.height();
        if win_w < 16 || win_h < 16 {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in &rt.glass_widgets {
            if !entry.widget.is_visible() || !entry.widget.is_mapped() {
                continue;
            }
            if let Some(bounds) = entry.widget.compute_bounds(&rt.window) {
                let inset = entry.inset_top_left_px as f32;
                let effective_w = (bounds.width() - inset).max(0.0);
                let effective_h = (bounds.height() - inset - entry.bottom_trim_px as f32).max(0.0);
                if let Some(region) = clip_center_glass_region_in_rect(
                    bounds.x() + inset,
                    bounds.y() + inset,
                    effective_w,
                    effective_h,
                    0,
                    0,
                    win_w,
                    win_h,
                    entry.radius,
                    entry.is_capsule,
                    entry.exponent,
                ) {
                    out.push(region);
                }
            }
        }
        out
    });

    let unchanged = LAST_SENT_CENTER_GLASS.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|prev| glass_regions_equal(prev, &regions))
    });
    if unchanged {
        return;
    }
    LAST_SENT_CENTER_GLASS.with(|cell| {
        *cell.borrow_mut() = Some(regions.clone());
    });
    let _ = send_ipc_message(&IpcMessage::SetNotificationCenterGlassRegions { regions });
}

fn schedule_notification_center_glass_sync() {
    glib::idle_add_local_once(send_notification_center_glass_regions_now);
    let win_opt = NOTIFICATION_CENTER.with(|cell| cell.borrow().as_ref().map(|rt| rt.window.clone()));
    if let Some(win) = win_opt {
        let remaining_frames = Cell::new(3u8);
        win.add_tick_callback(move |_, _| {
            send_notification_center_glass_regions_now();
            let left = remaining_frames.get().saturating_sub(1);
            remaining_frames.set(left);
            if left == 0 {
                ControlFlow::Break
            } else {
                ControlFlow::Continue
            }
        });
    }
    for delay_ms in [60u64, 160] {
        glib::timeout_add_local_once(
            Duration::from_millis(delay_ms),
            send_notification_center_glass_regions_now,
        );
    }
}

fn clear_notification_center_glass_regions() {
    LAST_SENT_CENTER_GLASS.with(|cell| {
        *cell.borrow_mut() = Some(Vec::new());
    });
    let _ = send_ipc_message(&IpcMessage::SetNotificationCenterGlassRegions {
        regions: Vec::new(),
    });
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
    window.set_margin(Edge::Top, bar_offset + CENTER_TOP_MARGIN);
}

fn ensure_notification_center_window(app: &Application) {
    let already_exists = NOTIFICATION_CENTER.with(|cell| cell.borrow().is_some());
    if already_exists {
        return;
    }

    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("notifications.center_window_title"))
        .css_classes(["malus-notification-center-window"])
        .resizable(false)
        .default_width(CENTER_WINDOW_WIDTH)
        .build();

    if gtk4_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace("malus-notification-center");
        window.set_keyboard_mode(KeyboardMode::OnDemand);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        sync_center_top_margin(&window);
        window.set_margin(Edge::Right, CENTER_OFFSCREEN_RIGHT.round() as i32);
    } else {
        window.set_decorated(false);
    }

    let key_ctrl = EventControllerKey::new();
    {
        let app_c = app.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| match key {
            gdk::Key::Escape => {
                hide_notification_center();
                glib::Propagation::Stop
            }
            gdk::Key::Down | gdk::Key::Page_Down => {
                step_notification_center_scroll(&app_c, 1);
                glib::Propagation::Stop
            }
            gdk::Key::Up | gdk::Key::Page_Up => {
                step_notification_center_scroll(&app_c, -1);
                glib::Propagation::Stop
            }
            gdk::Key::Home => {
                set_notification_center_scroll(&app_c, 0);
                glib::Propagation::Stop
            }
            gdk::Key::End => {
                set_notification_center_scroll(&app_c, usize::MAX);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
    }
    window.add_controller(key_ctrl);

    window.connect_close_request(|_| {
        hide_notification_center();
        glib::Propagation::Stop
    });

    let shell = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["notif-center-shell"])
        .spacing(10)
        .build();

    // Barra de estado de Enfoque activo
    let focus_bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["notif-center-focus-bar"])
        .margin_start(CLOSE_OVERHANG_PX)
        .spacing(8)
        .visible(false)
        .build();
    let focus_ico = Image::builder()
        .icon_name("weather-clear-night-symbolic")
        .pixel_size(15)
        .build();
    let focus_lbl = Label::builder()
        .css_classes(["notif-center-focus-label"])
        .hexpand(true)
        .xalign(0.0)
        .build();
    let focus_off_btn = Button::builder()
        .label(t("notifications.focus_turn_off"))
        .css_classes(["notif-action-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .build();
    {
        let app_c = app.clone();
        focus_off_btn.connect_clicked(move |_| {
            let mut focus_cfg = malus_de_common::config::FocusConfig::load();
            focus_cfg.active_focus_id = None;
            let _ = focus_cfg.save();
            if let Some(source) = gio::SettingsSchemaSource::default() {
                if source
                    .lookup("org.gnome.desktop.notifications", true)
                    .is_some()
                {
                    let gs = gio::Settings::new("org.gnome.desktop.notifications");
                    let _ = gs.set_boolean("show-banners", true);
                }
            }
            rebuild_notification_center_contents(&app_c);
        });
    }
    focus_bar.append(&focus_ico);
    focus_bar.append(&focus_lbl);
    focus_bar.append(&focus_off_btn);
    shell.append(&focus_bar);

    let list_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(CENTER_LIST_GAP)
        .width_request(CENTER_LIST_WIDTH)
        .build();
    shell.append(&list_box);

    // Scroll por rueda o trackpad que avanza tarjeta por tarjeta apilando las restantes debajo
    let scroll_ctrl = EventControllerScroll::new(EventControllerScrollFlags::VERTICAL);
    {
        let app_c = app.clone();
        let accum = Rc::new(Cell::new(0.0_f64));
        let last_ts = Rc::new(Cell::new(Instant::now()));
        scroll_ctrl.connect_scroll(move |_, _dx, dy| {
            if dy.abs() < 1e-4 {
                return glib::Propagation::Proceed;
            }
            let now = Instant::now();
            if now.duration_since(last_ts.get()) > Duration::from_millis(220) {
                accum.set(0.0);
            }
            last_ts.set(now);
            let next_acc = accum.get() + dy;
            if next_acc >= 0.85 {
                let steps = (next_acc / 0.85).floor() as isize;
                accum.set(next_acc - steps as f64 * 0.85);
                step_notification_center_scroll(&app_c, steps.max(1));
                return glib::Propagation::Stop;
            } else if next_acc <= -0.85 {
                let steps = (-next_acc / 0.85).floor() as isize;
                accum.set(next_acc + steps as f64 * 0.85);
                step_notification_center_scroll(&app_c, -steps.max(1));
                return glib::Propagation::Stop;
            }
            accum.set(next_acc);
            glib::Propagation::Stop
        });
    }
    shell.add_controller(scroll_ctrl);

    // Pie flotante estilo macOS Tahoe: [Editar widgets]  [×] (borrar todo)
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .halign(Align::Center)
        .margin_start(CLOSE_OVERHANG_PX)
        .css_classes(["notif-center-footer"])
        .build();
    let edit_btn = Button::builder()
        .label(t("notifications.edit_widgets"))
        .css_classes(["notif-center-footer-btn", "notif-center-edit-squircle"])
        .has_frame(false)
        .focus_on_click(false)
        .build();
    {
        edit_btn.connect_clicked(move |_| {
            let mut cmd = std::process::Command::new("malus-de-settings");
            cmd.arg("--panel").arg("dock");
            malus_de_common::config::apply_isolated_environment(&mut cmd);
            let _ = cmd.spawn();
            hide_notification_center();
        });
    }
    let edit_btn_wrap = wrap_center_squircle_button(&edit_btn, CENTER_EDIT_BTN_SQUIRCLE_RADIUS);
    let clear_btn = Button::builder()
        .child(
            &Image::builder()
                .icon_name("window-close-symbolic")
                .pixel_size(12)
                .build(),
        )
        .tooltip_text(t("notifications.clear_all"))
        .css_classes(["notif-center-footer-btn", "notif-center-footer-close"])
        .has_frame(false)
        .build();
    {
        let app_c = app.clone();
        clear_btn.connect_clicked(move |_| {
            animate_clear_all_center_rows(&app_c);
        });
    }
    footer.append(&edit_btn_wrap);
    footer.append(&clear_btn);
    shell.append(&footer);

    window.set_child(Some(&shell));

    NOTIFICATION_CENTER.with(|cell| {
        *cell.borrow_mut() = Some(NotificationCenterRuntime {
            window,
            list_box,
            focus_bar,
            focus_lbl,
            edit_btn,
            clear_btn,
            glass_widgets: Vec::new(),
            visible_rows: Vec::new(),
            deleting_in_progress: false,
            scroll_offset: 0,
            max_scroll_offset: 0,
            is_open: false,
            current_right: CENTER_OFFSCREEN_RIGHT,
            target_right: CENTER_OFFSCREEN_RIGHT,
            last_applied_right: CENTER_OFFSCREEN_RIGHT.round() as i32,
        });
    });
}

fn step_notification_center_scroll(app: &Application, delta: isize) {
    let changed = NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return false;
        };
        if rt.max_scroll_offset == 0 {
            return false;
        }
        let next = if delta >= 0 {
            rt.scroll_offset
                .saturating_add(delta as usize)
                .min(rt.max_scroll_offset)
        } else {
            rt.scroll_offset.saturating_sub((-delta) as usize)
        };
        if next != rt.scroll_offset {
            rt.scroll_offset = next;
            true
        } else {
            false
        }
    });
    if changed {
        rebuild_notification_center_contents(app);
    }
}

fn set_notification_center_scroll(app: &Application, target: usize) {
    let changed = NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return false;
        };
        let next = target.min(rt.max_scroll_offset);
        if next != rt.scroll_offset {
            rt.scroll_offset = next;
            true
        } else {
            false
        }
    });
    if changed {
        rebuild_notification_center_contents(app);
    }
}

fn ensure_center_animation_loop() {
    let already = CENTER_ANIM_RUNNING.with(|c| {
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
    CENTER_ANIM_LAST_TICK.with(|t| t.set(Some(Instant::now())));

    glib::timeout_add_local(Duration::from_millis(16), || {
        let now = Instant::now();
        let dt = CENTER_ANIM_LAST_TICK.with(|t| {
            let prev = t.get().unwrap_or(now);
            t.set(Some(now));
            now.saturating_duration_since(prev)
                .as_secs_f64()
                .clamp(0.004, 0.05)
        });

        let supported = gtk4_layer_shell::is_supported();
        let mut keep_running = false;
        let mut hide_window: Option<ApplicationWindow> = None;
        let mut finished_opening = false;

        NOTIFICATION_CENTER.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let Some(ref mut rt) = *borrow else {
                return;
            };
            if !rt.window.is_visible() {
                return;
            }

            let speed = if rt.is_open {
                CENTER_ANIM_SPEED_IN
            } else {
                CENTER_ANIM_SPEED_OUT
            };
            rt.current_right = step_damped(rt.current_right, rt.target_right, dt, speed);
            let desired_right = rt.current_right.round() as i32;

            if supported && desired_right != rt.last_applied_right {
                rt.window.set_margin(Edge::Right, desired_right);
                rt.last_applied_right = desired_right;
            }

            let offscreen = if rt.is_open {
                CENTER_OFFSCREEN_RIGHT
            } else {
                rt.target_right
            };
            let span = (CENTER_RIGHT_MARGIN as f64 - offscreen).max(1.0);
            let progress = ((rt.current_right - offscreen) / span).clamp(0.0, 1.0);
            rt.window.set_opacity(progress.powf(0.6));

            let settled = (rt.current_right - rt.target_right).abs() <= ANIM_EPSILON_PX;
            if settled {
                if rt.is_open {
                    rt.window.set_opacity(1.0);
                    finished_opening = true;
                } else {
                    rt.window.set_opacity(0.0);
                    hide_window = Some(rt.window.clone());
                }
            } else {
                keep_running = true;
            }
        });

        if let Some(win) = hide_window {
            win.set_visible(false);
            clear_notification_center_glass_regions();
        } else if finished_opening {
            send_notification_center_glass_regions_now();
        }

        if keep_running {
            ControlFlow::Continue
        } else {
            CENTER_ANIM_RUNNING.with(|c| c.set(false));
            CENTER_ANIM_LAST_TICK.with(|t| t.set(None));
            ControlFlow::Break
        }
    });
}

fn show_notification_center_animated() {
    let supported = gtk4_layer_shell::is_supported();
    NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return;
        };
        sync_center_top_margin(&rt.window);
        let offscreen = -(rt.window.width().max(360) + 40) as f64;
        if !rt.window.is_visible() {
            rt.current_right = offscreen;
            rt.last_applied_right = offscreen.round() as i32;
            if supported {
                rt.window.set_margin(Edge::Right, rt.last_applied_right);
            }
            rt.window.set_opacity(0.0);
            rt.window.present();
        }
        rt.is_open = true;
        rt.target_right = CENTER_RIGHT_MARGIN as f64;
    });
    ensure_center_animation_loop();
    schedule_notification_center_glass_sync();
}

fn hide_notification_center() {
    let should_animate = NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return false;
        };
        if !rt.window.is_visible() {
            rt.is_open = false;
            rt.scroll_offset = 0;
            return false;
        }
        rt.is_open = false;
        rt.scroll_offset = 0;
        let offscreen = -(rt.window.width().max(360) + 44) as f64;
        rt.target_right = offscreen;
        true
    });
    if should_animate {
        ensure_center_animation_loop();
    } else {
        clear_notification_center_glass_regions();
    }
}

fn hide_notification_center_immediately() {
    let supported = gtk4_layer_shell::is_supported();
    NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        if let Some(ref mut rt) = *borrow {
            rt.is_open = false;
            rt.scroll_offset = 0;
            rt.current_right = CENTER_OFFSCREEN_RIGHT;
            rt.target_right = CENTER_OFFSCREEN_RIGHT;
            rt.last_applied_right = CENTER_OFFSCREEN_RIGHT.round() as i32;
            if supported {
                rt.window.set_margin(Edge::Right, rt.last_applied_right);
            }
            rt.window.set_opacity(0.0);
            rt.window.set_visible(false);
        }
    });
    clear_notification_center_glass_regions();
}

fn toggle_notification_center(app: &Application, expand_group: Option<String>) {
    ensure_notification_center_window(app);
    apply_notification_theme_now(None);

    if let Some(gk) = expand_group {
        EXPANDED_CENTER_GROUPS.with(|cell| {
            cell.borrow_mut().insert(gk);
        });
        rebuild_notification_center_contents(app);
        show_notification_center_animated();
        return;
    }

    let was_open = NOTIFICATION_CENTER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|rt| rt.is_open && rt.window.is_visible())
    });
    if was_open {
        hide_notification_center();
    } else {
        rebuild_notification_center_contents(app);
        show_notification_center_animated();
    }
}

fn refresh_notification_center_if_open(app: &Application) {
    let is_open = NOTIFICATION_CENTER.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|rt| rt.is_open && rt.window.is_visible())
    });
    if is_open {
        rebuild_notification_center_contents(app);
    }
}

/// Construye una tarjeta flotante Liquid Glass individual del Centro de Notificaciones al estilo
/// macOS Tahoe: avatar circular con insignia de app (o icono grande), título en negrita, cuerpo
/// limpio y botón circular `×` visible solo al pasar el cursor.
#[allow(clippy::too_many_arguments)]
fn build_center_notification_card(
    app: &Application,
    rec: &NotificationRecord,
    group_key: &str,
    fallback_app_icon: &str,
    stacked_count: usize,
    extra_bottom_stack: usize,
    dismiss_entire_group: bool,
) -> (Overlay, DrawingArea, i32) {
    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["notif-center-card-content"])
        .spacing(8)
        .build();

    let main_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .build();
    main_row.set_cursor_from_name(Some("pointer"));

    let effective_icon = if rec.app_icon.trim().is_empty() {
        fallback_app_icon
    } else {
        rec.app_icon.as_str()
    };
    let avatar_or_icon =
        build_center_avatar_widget(rec.image.as_ref(), effective_icon, &rec.app_name);
    main_row.append(&avatar_or_icon);

    let text_col = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .valign(Align::Center)
        .hexpand(true)
        .build();

    let title_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();

    let title_text = if !rec.summary.trim().is_empty() {
        rec.summary.as_str()
    } else if !rec.app_name.trim().is_empty() {
        rec.app_name.as_str()
    } else {
        t("notifications.default_title")
    };
    let title_compact = compact_notification_text(
        title_text,
        CENTER_TITLE_MAX_LINES as usize,
        NOTIF_TITLE_MAX_CHARS,
    );
    let sum_lbl = Label::builder()
        .label(&title_compact)
        .css_classes(["notif-title"])
        .xalign(0.0)
        .hexpand(true)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(CENTER_TITLE_MAX_LINES)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(28)
        .build();
    title_row.append(&sum_lbl);

    if stacked_count > 1 {
        let extra = (stacked_count - 1).to_string();
        let expand_btn = Button::builder()
            .label(&tf("notifications.stack_more", &[("count", &extra)]))
            .css_classes(["notif-stack-pill"])
            .has_frame(false)
            .valign(Align::Start)
            .tooltip_text(t("notifications.stack_expand_tooltip"))
            .build();
        let gk = group_key.to_string();
        let app_c = app.clone();
        expand_btn.connect_clicked(move |_| {
            EXPANDED_CENTER_GROUPS.with(|s| {
                s.borrow_mut().insert(gk.clone());
            });
            rebuild_notification_center_contents(&app_c);
        });
        title_row.append(&expand_btn);
    }

    if rec.silenced_by_focus {
        let badge = Label::builder()
            .label(t("notifications.focus_badge"))
            .css_classes(["notif-center-silenced-badge"])
            .valign(Align::Start)
            .build();
        title_row.append(&badge);
    }

    text_col.append(&title_row);

    if !rec.body.trim().is_empty() {
        let body_compact = compact_notification_text(
            &rec.body,
            CENTER_BODY_MAX_LINES as usize,
            NOTIF_BODY_MAX_CHARS,
        );
        let body_lbl = Label::builder()
            .label(&body_compact)
            .css_classes(["notif-body"])
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(CENTER_BODY_MAX_LINES)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(32)
            .build();
        text_col.append(&body_lbl);
    }

    main_row.append(&text_col);

    {
        let click = GestureClick::new();
        click.set_button(1);
        let rid = rec.id;
        let de = rec.desktop_entry.clone();
        let an = rec.app_name.clone();
        let ai = rec.app_icon.clone();
        let hd = rec.has_default_action;
        let app_c = app.clone();
        click.connect_released(move |_, _, _, _| {
            activate_notification_source_app(rid, &de, &an, &ai, hd);
            NOTIFICATION_HISTORY.with(|h| {
                h.borrow_mut().remove(rid);
            });
            close_banner_immediately(rid, false);
            hide_notification_center();
            rebuild_notification_center_contents(&app_c);
        });
        main_row.add_controller(click);
    }

    content.append(&main_row);

    if !rec.actions.is_empty() {
        let actions_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .halign(Align::End)
            .build();
        for action in &rec.actions {
            let btn = Button::builder()
                .label(&action.label)
                .css_classes(["notif-action-btn"])
                .has_frame(false)
                .valign(Align::Center)
                .build();
            let rid = rec.id;
            let key = action.key.clone();
            let app_c = app.clone();
            btn.connect_clicked(move |_| {
                emit_dbus_action(rid, &key);
                emit_dbus_closed(rid, 2);
                NOTIFICATION_HISTORY.with(|h| {
                    h.borrow_mut().remove(rid);
                });
                close_banner_immediately(rid, false);
                rebuild_notification_center_contents(&app_c);
            });
            actions_row.append(&btn);
        }
        content.append(&actions_row);
    }

    let (overlay, bg, bottom_trim_px) =
        wrap_center_card(&content, stacked_count, extra_bottom_stack);

    // Botón circular discreto × flotando sobre la esquina superior izquierda del squircle
    // en la misma posición exacta que los banners flotantes (visible solo al pasar el cursor).
    let close_btn = Button::builder()
        .child(
            &Image::builder()
                .icon_name("window-close-symbolic")
                .pixel_size(11)
                .build(),
        )
        .css_classes(["notif-center-card-close"])
        .has_frame(false)
        .halign(Align::Start)
        .valign(Align::Start)
        .can_target(false)
        .tooltip_text(t("notifications.clear_group_tooltip"))
        .build();
    {
        let rid = rec.id;
        let gk = group_key.to_string();
        let app_c = app.clone();
        let overlay_c = overlay.clone();
        close_btn.connect_clicked(move |_| {
            let gk_done = gk.clone();
            animate_dismiss_center_widget(
                &app_c,
                overlay_c.upcast_ref(),
                Box::new(move || {
                    if dismiss_entire_group {
                        NOTIFICATION_HISTORY.with(|h| {
                            h.borrow_mut().remove_group(&gk_done);
                        });
                        EXPANDED_CENTER_GROUPS.with(|s| {
                            s.borrow_mut().remove(&gk_done);
                        });
                        close_banners_for_group(&gk_done);
                    } else {
                        NOTIFICATION_HISTORY.with(|h| {
                            h.borrow_mut().remove(rid);
                        });
                        close_banner_immediately(rid, false);
                    }
                }),
            );
        });
    }
    overlay.add_overlay(&close_btn);

    let motion = EventControllerMotion::new();
    {
        let cb = close_btn.clone();
        motion.connect_enter(move |_, _, _| {
            cb.add_css_class("visible");
            cb.set_can_target(true);
        });
    }
    {
        let cb = close_btn.clone();
        motion.connect_leave(move |_| {
            cb.remove_css_class("visible");
            cb.set_can_target(false);
        });
    }
    overlay.add_controller(motion);

    (overlay, bg, bottom_trim_px)
}

enum CenterCandidateItem {
    ExpandedHeader {
        group_key: String,
        app_name: String,
    },
    Card {
        rec: NotificationRecord,
        group_key: String,
        app_icon: String,
        stacked_count: usize,
        dismiss_entire_group: bool,
    },
}

fn build_center_expanded_header(
    app: &Application,
    group_key: &str,
    app_name: &str,
) -> (GtkBox, Button, Button) {
    let hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["notif-center-group-header"])
        .margin_start(CLOSE_OVERHANG_PX)
        .margin_top(CLOSE_OVERHANG_PX)
        .spacing(8)
        .build();
    let app_lbl = Label::builder()
        .label(app_name)
        .css_classes(["notif-center-group-app"])
        .hexpand(true)
        .xalign(0.0)
        .build();
    hdr.append(&app_lbl);

    let collapse_btn = Button::builder()
        .label(t("notifications.collapse"))
        .css_classes(["notif-center-footer-btn"])
        .has_frame(false)
        .build();
    {
        let gk = group_key.to_string();
        let app_c = app.clone();
        collapse_btn.connect_clicked(move |_| {
            EXPANDED_CENTER_GROUPS.with(|s| {
                s.borrow_mut().remove(&gk);
            });
            rebuild_notification_center_contents(&app_c);
        });
    }
    hdr.append(&collapse_btn);

    let clear_group_btn = Button::builder()
        .child(
            &Image::builder()
                .icon_name("window-close-symbolic")
                .pixel_size(11)
                .build(),
        )
        .css_classes(["notif-center-footer-btn", "notif-center-footer-close"])
        .has_frame(false)
        .tooltip_text(t("notifications.clear_group_tooltip"))
        .build();
    {
        let gk = group_key.to_string();
        let app_c = app.clone();
        clear_group_btn.connect_clicked(move |_| {
            animate_dismiss_center_group(&app_c, &gk);
        });
    }
    hdr.append(&clear_group_btn);
    (hdr, collapse_btn, clear_group_btn)
}

fn rebuild_notification_center_contents(app: &Application) {
    let groups = NOTIFICATION_HISTORY.with(|cell| cell.borrow().grouped());
    let focus_cfg = malus_de_common::config::FocusConfig::load();
    let active_focus = focus_cfg.active_mode_now().cloned();

    NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return;
        };

        if let Some(mode) = active_focus {
            rt.focus_lbl.set_label(&tf(
                "notifications.focus_active",
                &[("name", &mode.name)],
            ));
            rt.focus_bar.set_visible(true);
        } else {
            rt.focus_bar.set_visible(false);
        }

        rt.clear_btn.set_visible(!groups.is_empty());

        while let Some(child) = rt.list_box.first_child() {
            rt.list_box.remove(&child);
        }
        CENTER_CARD_BGS.with(|c| c.borrow_mut().retain(|w| w.upgrade().is_some()));

        rt.glass_widgets.clear();
        rt.visible_rows.clear();
        if rt.focus_bar.is_visible() {
            rt.glass_widgets.push(CenterGlassEntry {
                widget: rt.focus_bar.clone().upcast(),
                radius: 18.0,
                is_capsule: false,
                exponent: None,
                inset_top_left_px: 0,
                bottom_trim_px: 0,
            });
        }

        if groups.is_empty() {
            rt.scroll_offset = 0;
            rt.max_scroll_offset = 0;
            let empty = Label::builder()
                .label(t("notifications.empty_state"))
                .css_classes(["notif-center-empty"])
                .halign(Align::Center)
                .hexpand(true)
                .build();
            rt.list_box.append(&empty);
        } else {
            let mut candidates: Vec<CenterCandidateItem> = Vec::new();
            for group in groups {
                let is_expanded = group.items.len() > 1
                    && EXPANDED_CENTER_GROUPS.with(|s| s.borrow().contains(&group.group_key));
                if is_expanded {
                    candidates.push(CenterCandidateItem::ExpandedHeader {
                        group_key: group.group_key.clone(),
                        app_name: group.app_name.clone(),
                    });
                    for rec in group.items {
                        candidates.push(CenterCandidateItem::Card {
                            rec,
                            group_key: group.group_key.clone(),
                            app_icon: group.app_icon.clone(),
                            stacked_count: 1,
                            dismiss_entire_group: false,
                        });
                    }
                } else if let Some(first) = group.items.first().cloned() {
                    candidates.push(CenterCandidateItem::Card {
                        rec: first,
                        group_key: group.group_key.clone(),
                        app_icon: group.app_icon.clone(),
                        stacked_count: group.items.len(),
                        dismiss_entire_group: true,
                    });
                }
            }

            // Medir la altura natural real de cada tarjeta al ancho fijo (`CENTER_LIST_WIDTH`) para llenar la altura
            // útil del escritorio sin cortar ninguna tarjeta y apilar limpiamente las restantes debajo.
            let mut measured_heights: Vec<i32> = Vec::with_capacity(candidates.len());
            let mut built_widgets: Vec<(gtk4::Widget, String, Vec<CenterGlassEntry>)> =
                Vec::with_capacity(candidates.len());

            for item in &candidates {
                match item {
                    CenterCandidateItem::ExpandedHeader {
                        group_key,
                        app_name,
                    } => {
                        let (hdr, collapse_btn, clear_group_btn) =
                            build_center_expanded_header(app, group_key, app_name);
                        let (_, nat_h, _, _) = hdr.measure(Orientation::Vertical, CENTER_LIST_WIDTH);
                        measured_heights.push(nat_h.max(30));
                        built_widgets.push((
                            hdr.upcast(),
                            group_key.clone(),
                            vec![
                                CenterGlassEntry {
                                    widget: collapse_btn.upcast(),
                                    radius: 12.0,
                                    is_capsule: true,
                                    exponent: None,
                                    inset_top_left_px: 0,
                                    bottom_trim_px: 0,
                                },
                                CenterGlassEntry {
                                    widget: clear_group_btn.upcast(),
                                    radius: 12.0,
                                    is_capsule: true,
                                    exponent: None,
                                    inset_top_left_px: 0,
                                    bottom_trim_px: 0,
                                },
                            ],
                        ));
                    }
                    CenterCandidateItem::Card {
                        rec,
                        group_key,
                        app_icon,
                        stacked_count,
                        dismiss_entire_group,
                    } => {
                        let (overlay, bg, trim_px) = build_center_notification_card(
                            app,
                            rec,
                            group_key,
                            app_icon,
                            *stacked_count,
                            0,
                            *dismiss_entire_group,
                        );
                        let (_, nat_h, _, _) =
                            overlay.measure(Orientation::Vertical, CENTER_LIST_WIDTH);
                        measured_heights.push(nat_h.max(64));
                        built_widgets.push((
                            overlay.upcast(),
                            group_key.clone(),
                            vec![CenterGlassEntry {
                                widget: bg.upcast(),
                                radius: CENTER_CARD_SQUIRCLE_RADIUS as f32,
                                is_capsule: false,
                                exponent: None,
                                inset_top_left_px: CLOSE_OVERHANG_PX,
                                bottom_trim_px: trim_px,
                            }],
                        ));
                    }
                }
            }

            let avail_h =
                compute_center_available_list_height(&rt.window, rt.focus_bar.is_visible());
            let slice = compute_center_visible_slice(
                &measured_heights,
                CENTER_LIST_GAP,
                avail_h,
                rt.scroll_offset,
            );
            rt.scroll_offset = slice.start_idx;
            rt.max_scroll_offset = slice.max_start;

            for idx in slice.start_idx..slice.end_idx {
                let is_last_visible = idx + 1 == slice.end_idx;
                let (row_widget, row_group_key, row_glass): (
                    gtk4::Widget,
                    String,
                    Vec<CenterGlassEntry>,
                ) = if is_last_visible && slice.hidden_below > 0 {
                    if let CenterCandidateItem::Card {
                        ref rec,
                        ref group_key,
                        ref app_icon,
                        stacked_count,
                        dismiss_entire_group,
                    } = candidates[idx]
                    {
                        let (overlay, bg, trim_px) = build_center_notification_card(
                            app,
                            rec,
                            group_key,
                            app_icon,
                            stacked_count,
                            slice.hidden_below.min(2),
                            dismiss_entire_group,
                        );
                        (
                            overlay.upcast(),
                            group_key.clone(),
                            vec![CenterGlassEntry {
                                widget: bg.upcast(),
                                radius: CENTER_CARD_SQUIRCLE_RADIUS as f32,
                                is_capsule: false,
                                exponent: None,
                                inset_top_left_px: CLOSE_OVERHANG_PX,
                                bottom_trim_px: trim_px,
                            }],
                        )
                    } else {
                        let (ref w, ref gk, ref g) = built_widgets[idx];
                        (w.clone(), gk.clone(), g.clone())
                    }
                } else {
                    let (ref w, ref gk, ref g) = built_widgets[idx];
                    (w.clone(), gk.clone(), g.clone())
                };

                row_widget.set_width_request(CENTER_LIST_WIDTH);
                row_widget.set_halign(Align::Start);
                let revealer = gtk4::Revealer::builder()
                    .transition_type(gtk4::RevealerTransitionType::SlideUp)
                    .transition_duration(190)
                    .reveal_child(true)
                    .overflow(gtk4::Overflow::Hidden)
                    .child(&row_widget)
                    .build();
                rt.list_box.append(&revealer);
                rt.visible_rows.push(CenterVisibleRow {
                    revealer,
                    content: row_widget,
                    group_key: row_group_key,
                    glass_widgets: row_glass.iter().map(|e| e.widget.clone()).collect(),
                });
                for g in row_glass {
                    rt.glass_widgets.push(g);
                }
            }
        }

        // Registrar las píldoras flotantes del pie ([Editar widgets] squircle n=4.2 y [×] circular) como regiones de cristal GPU
        rt.glass_widgets.push(CenterGlassEntry {
            widget: rt.edit_btn.clone().upcast(),
            radius: CENTER_EDIT_BTN_SQUIRCLE_RADIUS as f32,
            is_capsule: false,
            exponent: Some(SQUIRCLE_EXPONENT as f32),
            inset_top_left_px: 0,
            bottom_trim_px: 0,
        });
        if rt.clear_btn.is_visible() {
            rt.glass_widgets.push(CenterGlassEntry {
                widget: rt.clear_btn.clone().upcast(),
                radius: 12.0,
                is_capsule: true,
                exponent: None,
                inset_top_left_px: 0,
                bottom_trim_px: 0,
            });
        }
        rt.window.set_default_size(CENTER_WINDOW_WIDTH, -1);
        rt.window.queue_resize();
    });

    schedule_notification_center_glass_sync();
}

const CENTER_DISMISS_SLIDE_PX: f64 = 52.0;

/// Calcula el estado de animación de salida de una tarjeta del Centro de Notificaciones:
/// devuelve `(opacity, slide_right_px, finished)` con curva cúbica ease-out.
fn compute_dismiss_anim_frame(
    elapsed_secs: f64,
    delay_secs: f64,
    duration_secs: f64,
) -> (f64, i32, bool) {
    let dur = duration_secs.max(0.01);
    let local = elapsed_secs - delay_secs;
    if local <= 0.0 {
        return (1.0, 0, false);
    }
    let t = (local / dur).clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    let opacity = (1.0 - eased).clamp(0.0, 1.0);
    let slide_px = (eased * CENTER_DISMISS_SLIDE_PX).round() as i32;
    (opacity, slide_px, t >= 1.0)
}

fn fade_in_center_empty_state() {
    let empty_widget: Option<gtk4::Widget> = NOTIFICATION_CENTER.with(|cell| {
        let borrow = cell.borrow();
        let rt = borrow.as_ref()?;
        let child = rt.list_box.first_child()?;
        if child.has_css_class("notif-center-empty") {
            Some(child)
        } else {
            None
        }
    });
    let Some(w) = empty_widget else {
        return;
    };
    w.set_opacity(0.0);
    let started = Instant::now();
    w.add_tick_callback(move |widget, _| {
        let t = (started.elapsed().as_secs_f64() / 0.16).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(2);
        widget.set_opacity(eased);
        if t >= 1.0 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn animate_center_rows_cascade(
    app: Application,
    rows: Vec<CenterVisibleRow>,
    stagger_secs: f64,
    duration_secs: f64,
    fade_empty_after: bool,
    on_complete: Box<dyn FnOnce()>,
) {
    let tick_host: Option<ApplicationWindow> = NOTIFICATION_CENTER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let rt = borrow.as_mut()?;
        if rows.is_empty() {
            return None;
        }
        rt.deleting_in_progress = true;
        // Retirar inmediatamente las regiones de cristal GPU de las filas que salen
        // para que no queden halos congelados durante el deslizamiento y colapso.
        rt.glass_widgets.retain(|entry| {
            !rows
                .iter()
                .any(|r| r.glass_widgets.iter().any(|gw| gw == &entry.widget))
        });
        Some(rt.window.clone())
    });

    let Some(host_win) = tick_host else {
        on_complete();
        rebuild_notification_center_contents(&app);
        return;
    };

    for row in &rows {
        row.revealer.set_sensitive(false);
        row.revealer.set_can_target(false);
    }
    send_notification_center_glass_regions_now();

    let started = Instant::now();
    let collapsed: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(vec![false; rows.len()]));
    let on_complete_slot: Rc<RefCell<Option<Box<dyn FnOnce()>>>> =
        Rc::new(RefCell::new(Some(on_complete)));

    host_win.add_tick_callback(move |_, _| {
        let elapsed = started.elapsed().as_secs_f64();
        let mut all_done = true;
        let mut collapsed_flags = collapsed.borrow_mut();

        for (i, row) in rows.iter().enumerate() {
            let delay = (i as f64) * stagger_secs;
            let (opacity, slide_px, done) = compute_dismiss_anim_frame(elapsed, delay, duration_secs);
            if elapsed >= delay && !collapsed_flags[i] {
                collapsed_flags[i] = true;
                row.revealer.set_reveal_child(false);
            }
            row.content.set_opacity(opacity);
            row.content.set_margin_start(slide_px);
            if !done {
                all_done = false;
            }
        }
        drop(collapsed_flags);

        send_notification_center_glass_regions_now();

        if all_done {
            if let Some(cb) = on_complete_slot.borrow_mut().take() {
                cb();
            }
            NOTIFICATION_CENTER.with(|cell| {
                if let Some(ref mut rt) = *cell.borrow_mut() {
                    rt.deleting_in_progress = false;
                }
            });
            if is_notification_center_open() {
                rebuild_notification_center_contents(&app);
                if fade_empty_after {
                    fade_in_center_empty_state();
                }
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn animate_dismiss_center_widget(
    app: &Application,
    target_content: &gtk4::Widget,
    on_complete: Box<dyn FnOnce()>,
) {
    let matched = NOTIFICATION_CENTER.with(|cell| {
        let borrow = cell.borrow();
        let rt = borrow.as_ref()?;
        if rt.deleting_in_progress {
            return Some(None);
        }
        let found = rt
            .visible_rows
            .iter()
            .find(|row| &row.content == target_content)
            .cloned();
        Some(found)
    });

    match matched {
        Some(Some(row)) => {
            animate_center_rows_cascade(
                app.clone(),
                vec![row],
                0.0,
                0.195,
                true,
                on_complete,
            );
        }
        Some(None) => {
            // Ya hay una animación en curso o la fila no está en la vista actual
        }
        None => {
            on_complete();
            rebuild_notification_center_contents(app);
        }
    }
}

fn animate_dismiss_center_group(app: &Application, group_key: &str) {
    let rows = NOTIFICATION_CENTER.with(|cell| {
        let borrow = cell.borrow();
        let Some(ref rt) = *borrow else {
            return Some(Vec::new());
        };
        if rt.deleting_in_progress {
            return None;
        }
        Some(
            rt.visible_rows
                .iter()
                .filter(|row| row.group_key == group_key)
                .cloned()
                .collect::<Vec<_>>(),
        )
    });

    let Some(rows) = rows else {
        return;
    };
    let gk = group_key.to_string();
    animate_center_rows_cascade(
        app.clone(),
        rows,
        0.024,
        0.185,
        true,
        Box::new(move || {
            NOTIFICATION_HISTORY.with(|h| {
                h.borrow_mut().remove_group(&gk);
            });
            EXPANDED_CENTER_GROUPS.with(|s| {
                s.borrow_mut().remove(&gk);
            });
            close_banners_for_group(&gk);
        }),
    );
}

fn animate_clear_all_center_rows(app: &Application) {
    let rows = NOTIFICATION_CENTER.with(|cell| {
        let borrow = cell.borrow();
        let Some(ref rt) = *borrow else {
            return Some(Vec::new());
        };
        if rt.deleting_in_progress {
            return None;
        }
        Some(rt.visible_rows.clone())
    });

    let Some(rows) = rows else {
        return;
    };
    animate_center_rows_cascade(
        app.clone(),
        rows,
        0.028,
        0.185,
        true,
        Box::new(move || {
            NOTIFICATION_HISTORY.with(|cell| cell.borrow_mut().clear());
            EXPANDED_CENTER_GROUPS.with(|cell| cell.borrow_mut().clear());
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn squircle_radius_and_damped_slide_animation_converge_smoothly() {
        assert!((CARD_SQUIRCLE_RADIUS - 44.0).abs() < f64::EPSILON);
        assert!((CARD_SQUIRCLE_EXPONENT - 4.2).abs() < f64::EPSILON);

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
    fn center_glass_region_clipping_and_equality() {
        assert_eq!(
            clip_center_glass_region(-4.0, 10.0, 360.0, 72.0, 356, 200, 26.0, false, None),
            Some(GlassRegion {
                x: 0,
                y: 10,
                width: 356,
                height: 72,
                radius: 26.0,
                is_capsule: false,
                exponent: None,
            })
        );
        assert_eq!(
            clip_center_glass_region(400.0, 10.0, 80.0, 30.0, 356, 200, 15.0, true, None),
            None
        );
        let a = vec![GlassRegion {
            x: 100,
            y: 90,
            width: 120,
            height: 30,
            radius: 15.0,
            is_capsule: false,
            exponent: Some(4.2),
        }];
        let b = vec![GlassRegion {
            x: 100,
            y: 90,
            width: 120,
            height: 30,
            radius: 15.1,
            is_capsule: false,
            exponent: Some(4.2),
        }];
        assert!(glass_regions_equal(&a, &b));

        // Una tarjeta dentro del scroller que sobresale virtualmente hacia el pie debe recortarse al borde del scroller
        assert_eq!(
            clip_center_glass_region_in_rect(
                0.0, 380.0, 356.0, 96.0, 0, 0, 356, 420, 26.0, false, None
            ),
            Some(GlassRegion {
                x: 0,
                y: 380,
                width: 356,
                height: 40,
                radius: 26.0,
                is_capsule: false,
                exponent: None,
            })
        );
        assert_eq!(
            clip_center_glass_region_in_rect(
                0.0, 425.0, 356.0, 96.0, 0, 0, 356, 420, 26.0, false, None
            ),
            None
        );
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

    #[test]
    fn center_visible_slice_fits_full_desktop_and_stacks_overflow_without_clipping() {
        // 4 tarjetas de 90 px + 3 gaps de 10 px = 390 px <= 800 px -> todas visibles sin scroll
        let fit = compute_center_visible_slice(&[90, 90, 90, 90], 10, 800, 0);
        assert_eq!(fit.start_idx, 0);
        assert_eq!(fit.end_idx, 4);
        assert_eq!(fit.max_start, 0);
        assert_eq!(fit.hidden_below, 0);

        // 8 tarjetas de 100 px con 340 px disponibles: caben 3 completas (320 + 14 peek <= 340) y 5 apiladas debajo
        let heights = [100; 8];
        let top = compute_center_visible_slice(&heights, 10, 340, 0);
        assert_eq!((top.start_idx, top.end_idx), (0, 3));
        assert_eq!(top.hidden_above, 0);
        assert_eq!(top.hidden_below, 5);
        assert_eq!(top.max_start, 5);

        // Al hacer scroll hasta el final, se acota a max_start y no quedan tarjetas ocultas debajo
        let bottom = compute_center_visible_slice(&heights, 10, 340, 99);
        assert_eq!((bottom.start_idx, bottom.end_idx), (5, 8));
        assert_eq!(bottom.hidden_above, 5);
        assert_eq!(bottom.hidden_below, 0);
    }

    #[test]
    fn dismiss_anim_frame_respects_stagger_delay_and_eases_out_cleanly() {
        // Antes del retardo escalonado: intacta
        assert_eq!(compute_dismiss_anim_frame(0.01, 0.05, 0.19), (1.0, 0, false));

        // A mitad de la animación: opacidad decrece y desliza hacia la derecha
        let (mid_op, mid_dx, mid_done) = compute_dismiss_anim_frame(0.145, 0.05, 0.19);
        assert!(mid_op > 0.0 && mid_op < 0.35, "opacidad esperada baja con ease-out, fue {mid_op}");
        assert!(mid_dx > 20 && mid_dx < CENTER_DISMISS_SLIDE_PX as i32);
        assert!(!mid_done);

        // Al completar: totalmente desvanecida y desplazada
        assert_eq!(
            compute_dismiss_anim_frame(0.25, 0.05, 0.19),
            (0.0, CENTER_DISMISS_SLIDE_PX as i32, true)
        );
    }
}

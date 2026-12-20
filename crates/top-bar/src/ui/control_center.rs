use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, DropTarget, EventControllerKey, GestureClick, Grid,
    Image, Label, Orientation, Overlay, Picture, PolicyType, Scale, ScrolledWindow, Separator,
    Spinner, Stack, StackTransitionType, ToggleButton, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{ControlCenterConfig, ControlWidgetKind};
use malus_de_common::i18n::{t, tf};
use malus_de_common::ipc::{GlassRegion, IpcClient, IpcMessage};
use malus_de_ui::switch::MacSwitch as Switch;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::info;

use crate::services::audio::{AudioService, MprisService};
use crate::services::bluetooth::{BluetoothService, BtDeviceInfo};
use crate::services::brightness::BrightnessService;
use crate::services::network::{NetworkService, WifiApInfo};
use crate::ui::cc_dnd::{
    active_drag_payload, apply_capsule_glass_fill_button, apply_squircle_glass_button,
    apply_subview_squircle_button,
    attach_drag_source_with_preview, draw_morph_glass_surface, unpin_widget_from_tray,
    wrap_capsule_glass_container, wrap_scrolled_with_edge_fade, wrap_squircle_glass_container,
    wrap_squircle_glass_container_conditional, wrap_subview_squircle_card, DragPayload,
};
use crate::ui::control_center_editor::{
    create_control_center_editor_window, ControlCenterEditorHandle,
};

struct ControlCenterRuntime {
    window: Window,
    toggle_btn: ToggleButton,
    edit_mode: Rc<Cell<bool>>,
    is_dragging: Rc<Cell<bool>>,
    editor: Rc<RefCell<Option<ControlCenterEditorHandle>>>,
    sync_glass: Rc<dyn Fn()>,
    rebuild_grid: Rc<dyn Fn()>,
    refresh_all: Rc<dyn Fn()>,
    set_tiling_state: Rc<dyn Fn(bool)>,
    sync_theme_fn: Rc<dyn Fn(bool)>,
    set_edit_mode_fn: Rc<dyn Fn(bool)>,
    is_open: bool,
    /// Inicio de la animación de entrada/salida en curso (`None` = en reposo).
    anim_start: Option<Instant>,
    /// Capas al empezar la animación (permite invertirla a mitad).
    anim_from: CcReveal,
    /// Estado actual de las capas.
    reveal: CcReveal,
}

thread_local! {
    static CC_RUNTIME: RefCell<Option<ControlCenterRuntime>> = const { RefCell::new(None) };
    static CC_ANIM_RUNNING: Cell<bool> = const { Cell::new(false) };
    /// Proveedor CSS del desenfoque animado del contenido («sale del agua») y último radio aplicado.
    static CC_CONTENT_BLUR: RefCell<Option<(gtk4::CssProvider, i32)>> = const { RefCell::new(None) };
    /// Botones del Centro de Control de todas las barras de menús. El primero (el de la barra
    /// principal) es el que manda: el panel es uno solo y se abre en la pantalla del botón pulsado.
    static CC_TOGGLES: RefCell<Vec<glib::WeakRef<ToggleButton>>> = const { RefCell::new(Vec::new()) };
    /// Mientras se sincronizan los botones entre barras (sus `toggled` no deben actuar).
    static CC_TOGGLE_SYNCING: Cell<bool> = const { Cell::new(false) };
    /// Se está abriendo desde el botón de una barra secundaria (no recolocar en la principal).
    static CC_OPENING_FROM_SECONDARY: Cell<bool> = const { Cell::new(false) };
    /// Pantalla y modo de ocultación de la barra desde la que se abre el panel.
    static CC_TARGET: RefCell<Option<(gtk4::gdk::Monitor, u8)>> = const { RefCell::new(None) };
}

/// Recuerda en qué pantalla abrir el panel: la de la barra de `btn`, con su modo de ocultación
/// (guardado por la barra en su ventana como `topbar_auto_hide_mode`).
fn set_cc_target_from(btn: &ToggleButton) {
    let Some(root) = btn.root() else {
        return;
    };
    let auto_hide = unsafe { root.data::<u8>("topbar_auto_hide_mode").map(|p| *p.as_ref()) }
        .unwrap_or_else(|| malus_de_common::config::MenuBarConfig::load().auto_hide_mode);
    let monitor = root
        .native()
        .and_then(|n| n.surface())
        .and_then(|surf| gtk4::gdk::Display::default()?.monitor_at_surface(&surf));
    if let Some(monitor) = monitor {
        CC_TARGET.with(|c| *c.borrow_mut() = Some((monitor, auto_hide)));
    }
}

fn master_cc_toggle() -> Option<ToggleButton> {
    CC_TOGGLES.with(|c| c.borrow().iter().find_map(|w| w.upgrade()))
}

/// Pone los botones de las barras secundarias en `active` sin que reaccionen.
fn sync_secondary_cc_toggles(active: bool) {
    let toggles: Vec<ToggleButton> = CC_TOGGLES.with(|c| {
        c.borrow().iter().skip(1).filter_map(|w| w.upgrade()).collect()
    });
    CC_TOGGLE_SYNCING.with(|s| s.set(true));
    for t in toggles {
        if t.is_active() != active {
            t.set_active(active);
        }
    }
    CC_TOGGLE_SYNCING.with(|s| s.set(false));
}

/// Reconstruye la cuadrícula del Centro de Control y refresca la galería «Editar controles» si está abierta.
pub fn refresh_control_center_layout() {
    let handles = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| (rt.rebuild_grid.clone(), rt.editor.clone()))
    });
    if let Some((rebuild_grid, editor)) = handles {
        rebuild_grid();
        if let Some(ref ed) = *editor.borrow() {
            ed.refresh();
        }
    }
}

/// Redibuja las superficies squircle del Centro de Control (al cambiar apariencia Liquid Glass o tema).
pub fn redraw_control_center_surfaces() {
    crate::ui::cc_dnd::reload_control_center_appearance();
    let handles = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| (rt.window.clone(), rt.editor.clone()))
    });
    if let Some((window, editor)) = handles {
        window.queue_draw();
        if let Some(ref ed) = *editor.borrow() {
            ed.window.queue_draw();
        }
    }
}

/// Abre el Centro de Control si estaba cerrado (usado cuando el usuario arrastra un icono de la bandeja).
pub fn open_control_center_for_drag() {
    let btn_to_open = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|rt| !rt.is_open)
            .map(|rt| rt.toggle_btn.clone())
    });
    if let Some(btn) = btn_to_open {
        btn.set_active(true);
    }
}

/// Alterna la visibilidad del Centro de Control (invocado por atajo o IPC).
#[allow(dead_code)]
pub fn toggle_control_center() {
    let action = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| (rt.toggle_btn.clone(), !rt.is_open))
    });
    if let Some((btn, next)) = action {
        btn.set_active(next);
    }
}

/// Indica si el Centro de Control se encuentra actualmente en modo «Editar controles».
pub fn is_edit_mode_active() -> bool {
    CC_RUNTIME.with(|cell| cell.borrow().as_ref().is_some_and(|rt| rt.edit_mode.get()))
}

/// Cierra el Centro de Control cuando el usuario enfoca otra aplicación (salvo si está en modo edición o arrastrando).
pub fn close_control_center_if_not_editing() {
    let btn_to_close = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|rt| rt.is_open && !rt.edit_mode.get() && !rt.is_dragging.get())
            .map(|rt| rt.toggle_btn.clone())
    });
    if let Some(btn) = btn_to_close {
        btn.set_active(false);
    }
}

/// Sincroniza el tema claro/oscuro en el Centro de Control y su ventana «Editar controles».
pub fn sync_control_center_theme(is_dark: bool) {
    let handles = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| (rt.sync_theme_fn.clone(), rt.editor.clone()))
    });
    if let Some((sync_theme_fn, editor)) = handles {
        sync_theme_fn(is_dark);
        if let Some(ref ed) = *editor.borrow() {
            ed.sync_theme(is_dark);
        }
    }
}

/// Actualiza el estado visual del botón Organizador Visual / Auto-Tiling en el Centro de Control.
pub fn set_auto_tiling_cc_state(enabled: bool) {
    let cb = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| rt.set_tiling_state.clone())
    });
    if let Some(set_tiling_state) = cb {
        set_tiling_state(enabled);
    }
}

pub fn create_control_center_widget() -> ToggleButton {
    let toggle_btn = ToggleButton::builder()
        .css_classes(["control-center-toggle", "topbar-btn"])
        .tooltip_text(t("control_center.title"))
        .has_frame(false)
        .build();

    let cc_icon = Image::builder()
        .icon_name("control-center-symbolic")
        .pixel_size(16)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    toggle_btn.set_child(Some(&cc_icon));

    let initialized = Rc::new(Cell::new(false));
    let ensure_init: Rc<dyn Fn(&ToggleButton)> = {
        let init_flag = initialized.clone();
        Rc::new(move |btn: &ToggleButton| {
            if init_flag.replace(true) {
                return;
            }
            let app = btn
                .root()
                .and_then(|r| r.downcast::<gtk4::Window>().ok())
                .and_then(|w| w.application());
            build_control_center_overlay(btn, app.as_ref());
        })
    };

    let is_master = CC_TOGGLES.with(|c| {
        let mut list = c.borrow_mut();
        list.retain(|w| w.upgrade().is_some());
        list.push(toggle_btn.downgrade());
        list.len() == 1
    });
    if !is_master {
        // Botón de una barra secundaria: abre el panel en su pantalla a través del principal.
        toggle_btn.connect_toggled(|btn| {
            if CC_TOGGLE_SYNCING.with(|s| s.get()) {
                return;
            }
            let Some(master) = master_cc_toggle() else {
                return;
            };
            if btn.is_active() {
                if master.is_active() {
                    // Ya abierto en otra pantalla: se cierra (no puede saltar de pantalla abierto).
                    master.set_active(false);
                    return;
                }
                set_cc_target_from(btn);
                CC_OPENING_FROM_SECONDARY.with(|f| f.set(true));
                master.set_active(true);
                CC_OPENING_FROM_SECONDARY.with(|f| f.set(false));
            } else {
                master.set_active(false);
            }
        });
        return toggle_btn;
    }

    let init_on_toggle = ensure_init.clone();
    toggle_btn.connect_toggled(move |btn| {
        init_on_toggle(btn);
        let active = btn.is_active();
        if active {
            if !CC_OPENING_FROM_SECONDARY.with(|f| f.get()) {
                set_cc_target_from(btn);
                sync_secondary_cc_toggles(false);
            }
            show_control_center_animated();
        } else {
            sync_secondary_cc_toggles(false);
            hide_control_center_animated();
        }
    });

    // Precalentar la ventana flotante oculta tras 350ms para que abrir el Centro de Control sea instantáneo
    let btn_warm = toggle_btn.clone();
    let init_warm = ensure_init;
    glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
        init_warm(&btn_warm);
    });

    toggle_btn
}

/// Tamaño base (ancho = alto) de una celda 1×1 del Centro de Control (estilo macOS Tahoe).
const CC_CELL_SIZE: i32 = 64;
/// Separación uniforme entre columnas y filas del Centro de Control.
const CC_GRID_SPACING: i32 = 12;
/// Ancho de los módulos de 2 columnas (`2 × 64 + 12 = 140 px`).
const CC_PILL_WIDTH: i32 = CC_CELL_SIZE * 2 + CC_GRID_SPACING;
/// Ancho total de los módulos de 4 columnas y la cuadrícula (`4 × 64 + 3 × 12 = 292 px`).
const CC_FULL_WIDTH: i32 = CC_CELL_SIZE * 4 + CC_GRID_SPACING * 3;

const CC_TILE_SQUIRCLE_RADIUS: f64 = 44.0;
/// Relleno inferior de `.cc-floating-stack` (style.css).
const CC_STACK_BOTTOM_PAD: f64 = 8.0;
const CC_SUBVIEW_SQUIRCLE_RADIUS: f64 = 32.0;
const CC_EDIT_BTN_SQUIRCLE_RADIUS: f64 = 16.0;

/// Separación del Centro de Control por debajo de la barra de menús.
const CC_TOP_MARGIN: i32 = 10;
/// Separación del Centro de Control respecto al borde derecho de la pantalla.
const CC_RIGHT_MARGIN: i32 = 10;
// Animación de entrada/salida por capas con morph de cristal líquido. Sin desplazamiento ni
// escala: las tarjetas aparecen ya con su tamaño final. Al abrir: 1) telón desenfocado, 2) el
// cristal se dibuja sobre él y la lente va deformando y esmerilando el fondo hasta asentarse con
// una ondulación (el compositor aplica la curva a `lens`), 3) el contenido aparece al final.
// Al cerrar, en orden inverso: el contenido se va, la lente devuelve el fondo a nítido y el
// cristal y el telón se desvanecen.
/// Fundido de entrada del telón.
const CC_OPEN_BACKDROP_MS: f64 = 90.0;
/// El cristal se dibuja tras el inicio del telón (su opacidad sube casi de golpe).
const CC_OPEN_GLASS_DELAY_MS: f64 = 30.0;
const CC_OPEN_GLASS_MS: f64 = 320.0;
/// Morph de la lente (lineal: la curva con ondulación la aplica el compositor).
const CC_OPEN_LENS_DELAY_MS: f64 = 40.0;
const CC_OPEN_LENS_MS: f64 = 340.0;
/// El contenido aparece con el cristal casi asentado.
const CC_OPEN_CONTENT_DELAY_MS: f64 = 210.0;
const CC_OPEN_CONTENT_MS: f64 = 130.0;
/// Fundido de salida del contenido.
const CC_CLOSE_CONTENT_MS: f64 = 60.0;
/// El cristal empieza a encogerse tras el contenido.
const CC_CLOSE_GLASS_DELAY_MS: f64 = 30.0;
/// Morph inverso de la lente y salida del cristal.
const CC_CLOSE_GLASS_MS: f64 = 220.0;
/// Fundido de salida del telón.
const CC_CLOSE_BACKDROP_MS: f64 = 200.0;

/// Desenfoque máximo del contenido al empezar a emerger (y al terminar de hundirse al cerrar).
const CC_CONTENT_MAX_BLUR_PX: f64 = 8.0;

/// Desenfoca el contenido según su progreso (`0` = sumergido y borroso, `1` = nítido), como un
/// objeto que sale del agua visto desde arriba.
fn apply_cc_content_blur(content: f64) {
    // Décimas de píxel: evita recargar el CSS cuando el radio no cambia de forma visible.
    let tenths = ((1.0 - content.clamp(0.0, 1.0)) * CC_CONTENT_MAX_BLUR_PX * 10.0).round() as i32;
    CC_CONTENT_BLUR.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let Some(display) = gtk4::gdk::Display::default() else {
                return;
            };
            let provider = gtk4::CssProvider::new();
            gtk4::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 20,
            );
            *slot = Some((provider, -1));
        }
        let Some((provider, last)) = slot.as_mut() else {
            return;
        };
        if *last == tenths {
            return;
        }
        *last = tenths;
        if tenths <= 0 {
            provider.load_from_string("");
        } else {
            provider.load_from_string(&format!(
                "window.cc-floating-window .cc-reveal-root {{ filter: blur({:.1}px); }}",
                tenths as f64 / 10.0
            ));
        }
    });
}

/// Capas animadas del Centro de Control (0 = oculto, 1 = visible).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CcReveal {
    /// Telón desenfocado (compositor).
    backdrop: f64,
    /// Texto, iconos y filos Cairo (opacidad de la ventana GTK).
    content: f64,
    /// Opacidad del cristal de las tarjetas (compositor).
    glass: f64,
    /// Fuerza de la lente: refracción y esmerilado (compositor).
    lens: f64,
}

impl CcReveal {
    const HIDDEN: Self = Self { backdrop: 0.0, content: 0.0, glass: 0.0, lens: 0.0 };
    const SHOWN: Self = Self { backdrop: 1.0, content: 1.0, glass: 1.0, lens: 1.0 };
}

fn linear(t: f64) -> f64 {
    t.clamp(0.0, 1.0)
}

fn ease_out_cubic(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lleva una capa de `from` a `to` con la curva dada; el retardo se acorta en proporción a lo que
/// la capa ya avanzó, para que invertir la animación a mitad no la congele.
fn cc_layer(from: f64, to: f64, elapsed_ms: f64, delay_ms: f64, dur_ms: f64, curve: fn(f64) -> f64) -> (f64, f64) {
    let remaining = (to - from).abs();
    let delay = delay_ms * remaining;
    let end = delay + dur_ms * remaining.max(0.0);
    let v = from + (to - from) * curve((elapsed_ms - delay) / (dur_ms * remaining).max(1.0));
    (v, end)
}

/// Estado de las capas a `elapsed_ms` del inicio, partiendo de `from`, y si terminó.
fn cc_reveal_at(is_open: bool, from: CcReveal, elapsed_ms: f64) -> (CcReveal, bool) {
    let (target, specs) = if is_open {
        (
            1.0,
            [
                (0.0, CC_OPEN_BACKDROP_MS, ease_out_cubic as fn(f64) -> f64),
                (CC_OPEN_CONTENT_DELAY_MS, CC_OPEN_CONTENT_MS, ease_out_cubic),
                (CC_OPEN_GLASS_DELAY_MS, CC_OPEN_GLASS_MS, linear),
                (CC_OPEN_LENS_DELAY_MS, CC_OPEN_LENS_MS, linear),
            ],
        )
    } else {
        (
            0.0,
            [
                (0.0, CC_CLOSE_BACKDROP_MS, ease_in_out as fn(f64) -> f64),
                (0.0, CC_CLOSE_CONTENT_MS, ease_in_out),
                (CC_CLOSE_GLASS_DELAY_MS, CC_CLOSE_GLASS_MS, linear),
                (CC_CLOSE_GLASS_DELAY_MS, CC_CLOSE_GLASS_MS, linear),
            ],
        )
    };
    let froms = [from.backdrop, from.content, from.glass, from.lens];
    let mut out = [0.0; 4];
    let mut end = 0.0_f64;
    for i in 0..4 {
        let (delay, dur, curve) = specs[i];
        let (v, e) = cc_layer(froms[i], target, elapsed_ms, delay, dur, curve);
        out[i] = v;
        end = end.max(e);
    }
    let reveal = CcReveal { backdrop: out[0], content: out[1], glass: out[2], lens: out[3] };
    (reveal, elapsed_ms >= end)
}

/// Inicia (o invierte) la animación hacia abierto/cerrado desde la opacidad actual.
fn start_cc_reveal(rt: &mut ControlCenterRuntime, open: bool) {
    rt.is_open = open;
    rt.anim_from = rt.reveal;
    rt.anim_start = Some(Instant::now());
}

fn send_cc_reveal(reveal: CcReveal) {
    let _ = IpcClient::send_command(IpcMessage::SetControlCenterReveal {
        backdrop: reveal.backdrop as f32,
        tiles: reveal.glass as f32,
        lens: reveal.lens as f32,
    });
}

fn ensure_cc_animation_loop() {
    let already = CC_ANIM_RUNNING.with(|c| {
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

    glib::timeout_add_local(Duration::from_millis(8), || {
        let now = Instant::now();
        let mut keep_running = false;
        let mut sync_glass_cb: Option<Rc<dyn Fn()>> = None;
        let mut hide_window: Option<Window> = None;
        let mut frame_apply: Option<(Window, CcReveal)> = None;

        CC_RUNTIME.with(|cell| {
            let mut borrow = cell.borrow_mut();
            let Some(ref mut rt) = *borrow else {
                return;
            };
            let Some(start) = rt.anim_start else {
                return;
            };
            if !rt.window.is_visible() {
                rt.anim_start = None;
                return;
            }
            let elapsed_ms = now.saturating_duration_since(start).as_secs_f64() * 1000.0;
            let (reveal, done) = cc_reveal_at(rt.is_open, rt.anim_from, elapsed_ms);
            rt.reveal = reveal;
            if done {
                rt.anim_start = None;
                if rt.is_open {
                    rt.reveal = CcReveal::SHOWN;
                    sync_glass_cb = Some(rt.sync_glass.clone());
                } else {
                    rt.reveal = CcReveal::HIDDEN;
                    hide_window = Some(rt.window.clone());
                }
            } else {
                keep_running = true;
            }
            frame_apply = Some((rt.window.clone(), rt.reveal));
        });

        if let Some((win, reveal)) = frame_apply {
            win.set_opacity(reveal.content);
            apply_cc_content_blur(reveal.content);
            send_cc_reveal(reveal);
        }
        if let Some(win) = hide_window {
            win.set_visible(false);
        }
        if let Some(cb) = sync_glass_cb {
            cb();
        }

        if keep_running {
            glib::ControlFlow::Continue
        } else {
            CC_ANIM_RUNNING.with(|c| c.set(false));
            glib::ControlFlow::Break
        }
    });
}

fn show_control_center_animated() {
    let supported = gtk4_layer_shell::is_supported();
    let plan: Option<(Window, bool, Rc<dyn Fn()>, Rc<dyn Fn()>)> = CC_RUNTIME.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let rt = borrow.as_mut()?;
        let needs_present = !rt.window.is_visible();
        if needs_present {
            rt.reveal = CcReveal::HIDDEN;
        }
        start_cc_reveal(rt, true);
        Some((
            rt.window.clone(),
            needs_present,
            rt.refresh_all.clone(),
            rt.sync_glass.clone(),
        ))
    });
    if let Some((window, needs_present, refresh_all, sync_glass)) = plan {
        let _ = IpcClient::send_command(IpcMessage::HideNotificationCenter);
        sync_cc_top_margin(&window);
        if needs_present {
            // Sin desplazamiento: la ventana aparece ya en su sitio, invisible, y se materializa.
            if supported {
                window.set_margin(Edge::Right, CC_RIGHT_MARGIN);
                // En la pantalla de la barra cuyo botón se pulsó (solo mientras está oculta).
                if let Some((monitor, _)) = CC_TARGET.with(|c| c.borrow().clone()) {
                    window.set_monitor(&monitor);
                }
            }
            send_cc_reveal(CcReveal::HIDDEN);
            apply_cc_content_blur(0.0);
            window.set_opacity(0.0);
            window.present();
        }
        refresh_all();
        sync_glass();
        ensure_cc_animation_loop();
    }
}

fn hide_control_center_animated() {
    let mut exit_edit_fn: Option<Rc<dyn Fn(bool)>> = None;
    let should_animate = CC_RUNTIME.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(ref mut rt) = *borrow else {
            return false;
        };
        if rt.edit_mode.get() {
            exit_edit_fn = Some(rt.set_edit_mode_fn.clone());
        }
        if !rt.window.is_visible() {
            rt.is_open = false;
            return false;
        }
        start_cc_reveal(rt, false);
        true
    });
    if let Some(set_edit) = exit_edit_fn {
        set_edit(false);
    }
    if should_animate {
        ensure_cc_animation_loop();
    } else {
        let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions {
            regions: Vec::new(),
        });
    }
}

/// Desactiva el cambio accidental por rueda de ratón o scroll de trackpad en un `GtkScale`,
/// dejando que el desplazamiento fluya normalmente hacia cualquier `ScrolledWindow` padre.
pub fn disable_scale_scroll(scale: &Scale) {
    let controllers = scale.observe_controllers();
    for idx in 0..controllers.n_items() {
        if let Some(obj) = controllers.item(idx) {
            if let Ok(scroll_ctrl) = obj.downcast::<gtk4::EventControllerScroll>() {
                scroll_ctrl.set_propagation_phase(gtk4::PropagationPhase::None);
            }
        }
    }
}

fn sync_cc_top_margin(cc_window: &Window) {
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    // El compositor ya coloca las layer surfaces por debajo de la zona exclusiva
    // de la Top Bar cuando ésta la reserva. Por eso, en los modos con reserva
    // (0 y 3) el margen superior es sólo `CC_TOP_MARGIN`; sumar el alto de la
    // barra lo contaba dos veces y dejaba el Centro de Control demasiado abajo.
    // En los modos de auto-ocultación (1 y 2) la barra tiene zona exclusiva 0,
    // así que ahí sí hay que sumar su alto para no pegarse a la pantalla.
    // El modo de la barra desde la que se abre (cada barra tiene el suyo).
    let auto_hide = CC_TARGET
        .with(|c| c.borrow().as_ref().map(|(_, mode)| *mode))
        .unwrap_or_else(|| malus_de_common::config::MenuBarConfig::load().auto_hide_mode);
    let bar_offset = if matches!(auto_hide, 1 | 2) {
        malus_de_common::config::TOP_BAR_HEIGHT
    } else {
        0
    };
    cc_window.set_margin(Edge::Top, bar_offset + CC_TOP_MARGIN);
}

fn build_control_center_overlay(toggle_btn: &ToggleButton, app: Option<&gtk4::Application>) {
    let mut win_builder = Window::builder()
        .title(t("control_center.title"))
        .decorated(false)
        .resizable(false)
        .css_classes(["cc-floating-window"]);
    if let Some(a) = app {
        win_builder = win_builder.application(a);
    }
    let cc_window = win_builder.build();
    if !malus_de_common::config::is_dark_mode_active() {
        cc_window.add_css_class("light-mode");
    }
    crate::ui::cc_dnd::register_cc_text_contrast_widget(&cc_window);

    if gtk4_layer_shell::is_supported() {
        cc_window.init_layer_shell();
        cc_window.set_layer(Layer::Overlay);
        cc_window.set_namespace("malus-control-center");
        cc_window.set_anchor(Edge::Top, true);
        cc_window.set_anchor(Edge::Right, true);
        sync_cc_top_margin(&cc_window);
        cc_window.set_margin(Edge::Right, CC_RIGHT_MARGIN);
        cc_window.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    let stack = Stack::builder()
        .transition_type(StackTransitionType::None)
        .interpolate_size(false)
        .vhomogeneous(false)
        .hhomogeneous(false)
        .halign(Align::End)
        .valign(Align::Start)
        .css_classes(["cc-floating-stack"])
        .build();

    let edit_mode = Rc::new(Cell::new(false));
    let is_dragging = Rc::new(Cell::new(false));
    let cell_coords: Rc<RefCell<HashMap<ControlWidgetKind, (u8, u8)>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let glass_targets: Rc<RefCell<Vec<(gtk4::Widget, f32, bool)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let editor_handle: Rc<RefCell<Option<ControlCenterEditorHandle>>> =
        Rc::new(RefCell::new(None));

    // ==========================================
    // Construcción de los 11 controles visibles (1×1 totalmente redondos; resto squircle igual que 2×2)
    // ==========================================
    let (wifi_inner, wifi_power_btn, wifi_nav_btn, wifi_icon, wifi_sub) =
        create_tahoe_connectivity_pill(
            "network-wireless-symbolic",
            t("tray.wifi"),
            t("control_center.searching"),
            true,
        );
    let wifi_surface = wrap_capsule_glass_container(&wifi_inner);
    let (bt_inner, bt_power_btn, bt_nav_btn, bt_icon, bt_sub) = create_tahoe_connectivity_pill(
        "bluetooth-active-symbolic",
        t("tray.bluetooth"),
        t("control_center.on"),
        true,
    );
    let bt_surface = wrap_capsule_glass_container(&bt_inner);
    let (airdrop_inner, airdrop_power_btn, airdrop_nav_btn, airdrop_icon, airdrop_sub) =
        create_tahoe_connectivity_pill(
            "network-wireless-hotspot-symbolic",
            t("tray.airdrop_title"),
            t("control_center.everyone"),
            false,
        );
    let airdrop_surface = wrap_capsule_glass_container(&airdrop_inner);

    let (media_inner, refresh_media) = create_tahoe_now_playing_card();
    let media_surface = wrap_squircle_glass_container(&media_inner, CC_TILE_SQUIRCLE_RADIUS);

    let (stage_btn, stage_icon, stage_active_flag) = create_tahoe_circle_control(
        "view-paged-symbolic",
        t("control_center.stage_manager_tooltip"),
    );

    let (mirror_btn, mirror_icon, _) = create_tahoe_circle_control(
        "video-display-symbolic",
        t("control_center.screen_mirroring_tooltip"),
    );

    let (dark_btn, _, dark_state_flag) = create_tahoe_circle_control(
        "dark-mode-symbolic",
        t("control_center.dark_mode_tooltip"),
    );

    let (desktop_btn, _, _) = create_tahoe_circle_control(
        "user-desktop-symbolic",
        t("control_center.desktop_finder_tooltip"),
    );

    let (focus_btn, focus_row, focus_icon_circle, focus_icon, focus_title, focus_sub) =
        create_tahoe_focus_pill();

    let (clipboard_btn, clipboard_row, clipboard_sub) = create_tahoe_clipboard_pill();

    let current_disp_cfg = malus_de_common::config::DisplaysConfig::load();
    let (display_inner, display_header, brightness_scale, disp_pct, disp_icon) =
        create_tahoe_display_slider_pill(&current_disp_cfg);
    let display_surface = wrap_squircle_glass_container(&display_inner, CC_TILE_SQUIRCLE_RADIUS);

    let (
        sound_inner,
        sound_header,
        volume_scale,
        sound_pct,
        vol_icon,
        vol_icon_low,
        vol_mute_btn,
        sound_output_btn,
    ) = create_tahoe_sound_slider_pill();
    let sound_surface = wrap_squircle_glass_container(&sound_inner, CC_TILE_SQUIRCLE_RADIUS);

    // Controles auxiliares para la subvista de pantallas
    let monitors_info = Label::builder()
        .label(&format_monitors_summary(&current_disp_cfg))
        .css_classes(["cc-tile-subtitle"])
        .build();
    let link_btn = Button::builder()
        .css_classes(["cc-pill-btn"])
        .has_frame(false)
        .build();
    let link_icon_label = Label::builder()
        .label(if current_disp_cfg.linked_physical_1to1 {
            t("control_center.truesize_linked_btn")
        } else {
            t("control_center.truesize_free_btn")
        })
        .build();
    link_btn.set_child(Some(&link_icon_label));
    let master_scale_slider = Scale::with_range(Orientation::Horizontal, 100.0, 250.0, 5.0);
    malus_de_ui::range::style(&master_scale_slider);
    disable_scale_scroll(&master_scale_slider);
    master_scale_slider.set_value((current_disp_cfg.master_scale * 100.0).clamp(100.0, 250.0));
    let scale_row_val = Label::builder()
        .label(&format!("{:.1}%", current_disp_cfg.master_scale * 100.0))
        .build();
    let is_updating_master_scale = Rc::new(RefCell::new(false));
    let is_updating_volume = Rc::new(RefCell::new(false));
    let is_updating_brightness = Rc::new(RefCell::new(false));

    // ==========================================
    // Vista Principal ("main") — Cuadrícula flotante de 4 columnas
    // ==========================================
    let main_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-main-floating"])
        .spacing(12)
        .build();

    let grid = Grid::builder()
        .column_homogeneous(true)
        .column_spacing(CC_GRID_SPACING)
        .row_spacing(CC_GRID_SPACING)
        .width_request(CC_FULL_WIDTH)
        .halign(Align::Center)
        .build();

    let edit_controls_lbl = Label::builder()
        .label(t("control_center.edit_controls"))
        .css_classes(["cc-glass-edit-label"])
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let edit_controls_btn = Button::builder()
        .css_classes(["cc-glass-edit-pill"])
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .has_frame(false)
        .focus_on_click(false)
        .child(&edit_controls_lbl)
        .build();
    apply_squircle_glass_button(&edit_controls_btn, CC_EDIT_BTN_SQUIRCLE_RADIUS, 5, 14);

    main_box.append(&grid);
    main_box.append(&edit_controls_btn);
    stack.add_named(&main_box, Some("main"));

    // ==========================================
    // Subvistas envueltas en tarjeta semitransparente squircle (con soporte morph)
    // ==========================================
    let hide_subview_bg = Rc::new(Cell::new(false));
    let subview_bgs: Rc<RefCell<Vec<DrawingArea>>> = Rc::new(RefCell::new(Vec::new()));
    let close_subview_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let make_on_back = || -> Rc<dyn Fn()> {
        let slot = close_subview_slot.clone();
        Rc::new(move || {
            if let Some(ref f) = *slot.borrow() {
                f();
            }
        })
    };

    let wrap_subview = |inner: &GtkBox| -> (Overlay, GtkBox) {
        let card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["cc-subview-glass-card", "cc-subview-morph-target"])
            .width_request(318)
            .build();
        card.append(inner);
        let (overlay, bg) = wrap_squircle_glass_container_conditional(
            &card,
            CC_SUBVIEW_SQUIRCLE_RADIUS,
            hide_subview_bg.clone(),
        );
        subview_bgs.borrow_mut().push(bg);
        (overlay, card)
    };

    let (wifi_subview, refresh_wifi) = create_wifi_subview(
        &stack,
        make_on_back(),
        &cc_window,
        &wifi_power_btn,
        &wifi_icon,
        &wifi_sub,
    );
    let (wifi_card, wifi_card_inner) = wrap_subview(&wifi_subview);
    stack.add_named(&wifi_card, Some("wifi"));

    let (bt_subview, refresh_bt) = create_bt_subview(
        &stack,
        make_on_back(),
        &cc_window,
        &bt_power_btn,
        &bt_icon,
        &bt_sub,
    );
    let (bt_card, bt_card_inner) = wrap_subview(&bt_subview);
    stack.add_named(&bt_card, Some("bluetooth"));

    let (airdrop_subview, refresh_airdrop) = create_airdrop_subview(
        make_on_back(),
        &cc_window,
        &airdrop_power_btn,
        &airdrop_icon,
        &airdrop_sub,
    );
    let (airdrop_card, airdrop_card_inner) = wrap_subview(&airdrop_subview);
    stack.add_named(&airdrop_card, Some("airdrop"));

    let (displays_subview, refresh_displays_subview) = create_displays_subview(
        make_on_back(),
        &cc_window,
        &brightness_scale,
        &disp_pct,
        &is_updating_brightness,
        &dark_btn,
        &monitors_info,
        &link_btn,
        &link_icon_label,
        &master_scale_slider,
        &scale_row_val,
        &is_updating_master_scale,
    );
    let (displays_card, displays_card_inner) = wrap_subview(&displays_subview);
    stack.add_named(&displays_card, Some("displays"));

    let (sound_subview, refresh_sound_subview) = create_sound_subview(
        &stack,
        make_on_back(),
        &cc_window,
        &volume_scale,
        &sound_pct,
        &vol_icon,
        &is_updating_volume,
    );
    let (sound_card, sound_card_inner) = wrap_subview(&sound_subview);
    stack.add_named(&sound_card, Some("sound"));

    // 9. Estado visual del tile de Enfoque (compartido con la subvista selector de perfiles)
    let update_focus_ui: Rc<dyn Fn()> = {
        let btn_c = focus_btn.clone();
        let circle_c = focus_icon_circle.clone();
        let ico_c = focus_icon.clone();
        let title_c = focus_title.clone();
        let sub_c = focus_sub.clone();
        Rc::new(move || {
            let focus_cfg = malus_de_common::config::FocusConfig::load();
            if let Some(mode) = focus_cfg.active_mode_now() {
                btn_c.add_css_class("cc-tile-active");
                circle_c.add_css_class("cc-focus-circle-active");
                ico_c.set_icon_name(Some(&mode.icon));
                title_c.set_label(mode.display_name());
                sub_c.set_label(t("control_center.on"));
            } else if is_focus_active() {
                btn_c.add_css_class("cc-tile-active");
                circle_c.add_css_class("cc-focus-circle-active");
                ico_c.set_icon_name(Some("weather-clear-night-symbolic"));
                title_c.set_label(t("control_center.focus_dnd_multiline"));
                sub_c.set_label(t("control_center.on"));
            } else {
                btn_c.remove_css_class("cc-tile-active");
                circle_c.remove_css_class("cc-focus-circle-active");
                ico_c.set_icon_name(Some("weather-clear-night-symbolic"));
                title_c.set_label(t("control_center.focus_title"));
                sub_c.set_label(t("control_center.off"));
            }
        })
    };

    let (focus_subview, refresh_focus_subview) =
        create_focus_subview(make_on_back(), &cc_window, &update_focus_ui);
    let (focus_card, focus_card_inner) = wrap_subview(&focus_subview);
    stack.add_named(&focus_card, Some("focus"));

    let (clipboard_subview, refresh_clipboard_subview) =
        create_clipboard_subview(make_on_back(), &cc_window);
    let (clipboard_card, clipboard_card_inner) = wrap_subview(&clipboard_subview);
    stack.add_named(&clipboard_card, Some("clipboard"));

    // ==========================================
    // Capa de animación morph (widget ↔ subvista, 60 fps + blur GPU sincronizado)
    // ==========================================
    let morph_backdrop_pic = Picture::builder()
        .css_classes(["cc-morph-backdrop"])
        .can_target(false)
        .can_shrink(true)
        .content_fit(gtk4::ContentFit::Fill)
        .halign(Align::End)
        .valign(Align::Start)
        .margin_end(8)
        .visible(false)
        .build();

    let morph_glass_state: Rc<RefCell<Option<(MorphRect, f64, f64)>>> =
        Rc::new(RefCell::new(None));
    let active_morph_glass: Rc<RefCell<Option<(MorphRect, f32, bool)>>> =
        Rc::new(RefCell::new(None));

    let morph_glass_area = DrawingArea::builder()
        .can_target(false)
        .hexpand(true)
        .vexpand(true)
        .visible(false)
        .build();
    {
        let mgs = morph_glass_state.clone();
        morph_glass_area.set_draw_func(move |_, cr, _, _| {
            if let Some((rect, radius, exponent)) = *mgs.borrow() {
                draw_morph_glass_surface(cr, rect.x, rect.y, rect.w, rect.h, radius, exponent);
            }
        });
    }

    let morph_widget_pic = Picture::builder()
        .css_classes(["cc-morph-widget"])
        .can_target(false)
        .can_shrink(true)
        .content_fit(gtk4::ContentFit::Fill)
        .halign(Align::Start)
        .valign(Align::Start)
        .visible(false)
        .build();

    let morph_subview_pic = Picture::builder()
        .css_classes(["cc-morph-subview"])
        .can_target(false)
        .can_shrink(true)
        .content_fit(gtk4::ContentFit::Fill)
        .halign(Align::Start)
        .valign(Align::Start)
        .visible(false)
        .build();

    let morph_underlay = Overlay::builder()
        .can_target(false)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .build();
    morph_underlay.set_child(Some(&morph_backdrop_pic));
    morph_underlay.add_overlay(&morph_glass_area);

    let root_overlay = Overlay::builder()
        .halign(Align::Fill)
        .valign(Align::Fill)
        .css_classes(["cc-reveal-root"])
        .build();
    root_overlay.set_child(Some(&morph_underlay));
    root_overlay.add_overlay(&stack);
    root_overlay.set_measure_overlay(&stack, true);
    root_overlay.add_overlay(&morph_widget_pic);
    root_overlay.add_overlay(&morph_subview_pic);

    cc_window.set_child(Some(&root_overlay));

    let morph_provider = gtk4::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &morph_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
    }

    // ==========================================
    // Sincronización de regiones GPU Liquid Glass (refracción por cápsula)
    // ==========================================
    let last_sent_glass: Rc<RefCell<Option<Vec<GlassRegion>>>> = Rc::new(RefCell::new(None));
    let subview_cards: Rc<HashMap<&'static str, gtk4::Widget>> = Rc::new(HashMap::from([
        ("wifi", wifi_card.clone().upcast()),
        ("bluetooth", bt_card.clone().upcast()),
        ("airdrop", airdrop_card.clone().upcast()),
        ("displays", displays_card.clone().upcast()),
        ("sound", sound_card.clone().upcast()),
        ("focus", focus_card.clone().upcast()),
        ("clipboard", clipboard_card.clone().upcast()),
    ]));
    let subview_inners: Rc<HashMap<&'static str, gtk4::Widget>> = Rc::new(HashMap::from([
        ("wifi", wifi_card_inner.clone().upcast()),
        ("bluetooth", bt_card_inner.clone().upcast()),
        ("airdrop", airdrop_card_inner.clone().upcast()),
        ("displays", displays_card_inner.clone().upcast()),
        ("sound", sound_card_inner.clone().upcast()),
        ("focus", focus_card_inner.clone().upcast()),
        ("clipboard", clipboard_card_inner.clone().upcast()),
    ]));

    let send_glass_now: Rc<dyn Fn()> = {
        let win_c = cc_window.clone();
        let stack_c = stack.clone();
        let targets_c = glass_targets.clone();
        let last_sent_c = last_sent_glass.clone();
        let subview_cards_c = subview_cards.clone();
        let active_morph_c = active_morph_glass.clone();

        Rc::new(move || {
            let mut regions = Vec::new();
            if win_c.is_visible() {
                let win_w = win_c.width();
                let win_h = win_c.height();
                if let Some((mr, r, is_cap)) = *active_morph_c.borrow() {
                    if let Some(region) = clip_glass_region_to_window(
                        mr.x as f32,
                        mr.y as f32,
                        mr.w as f32,
                        mr.h as f32,
                        win_w,
                        win_h,
                        r,
                        is_cap,
                    ) {
                        regions.push(region);
                    }
                } else {
                    let page = stack_c.visible_child_name();
                    if page.as_deref() == Some("main") {
                        for (w, radius, is_capsule) in targets_c.borrow().iter() {
                            if !w.is_visible() || !w.is_mapped() {
                                continue;
                            }
                            if let Some(bounds) = w.compute_bounds(&win_c) {
                                if let Some(region) = clip_glass_region_to_window(
                                    bounds.x(),
                                    bounds.y(),
                                    bounds.width(),
                                    bounds.height(),
                                    win_w,
                                    win_h,
                                    *radius,
                                    *is_capsule,
                                ) {
                                    regions.push(region);
                                }
                            }
                        }
                    } else if let Some(name) = page.as_deref() {
                        if let Some(card) = subview_cards_c.get(name) {
                            if let Some(bounds) = card.compute_bounds(&win_c) {
                                if let Some(region) = clip_glass_region_to_window(
                                    bounds.x(),
                                    bounds.y(),
                                    bounds.width(),
                                    bounds.height(),
                                    win_w,
                                    win_h,
                                    CC_SUBVIEW_SQUIRCLE_RADIUS as f32,
                                    false,
                                ) {
                                    regions.push(region);
                                }
                            }
                        }
                    }
                }
            }

            let unchanged = last_sent_c
                .borrow()
                .as_ref()
                .is_some_and(|prev| glass_regions_equal(prev, &regions));
            if unchanged {
                return;
            }
            *last_sent_c.borrow_mut() = Some(regions.clone());
            let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions { regions });
        })
    };

    let sync_glass: Rc<dyn Fn()> = {
        let send_now = send_glass_now.clone();
        Rc::new(move || {
            let s1 = send_now.clone();
            glib::idle_add_local_once(move || s1());
            for delay_ms in [45u64, 120, 240] {
                let s = send_now.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
                    s();
                });
            }
        })
    };

    // Estado persistido de la subvista abierta (origen y captura de la rejilla) para poder
    // contraer suavemente la subvista de vuelta al widget que la abrió.
    struct MorphSession {
        subview_name: &'static str,
        src_rect_in_main: MorphRect,
        src_is_circle: bool,
        main_win_w: f64,
        main_win_h: f64,
        main_snapshot: Option<(gdk::Paintable, i32, i32)>,
        widget_snapshot: Option<(gdk::Paintable, i32, i32)>,
    }

    let morph_session: Rc<RefCell<Option<MorphSession>>> = Rc::new(RefCell::new(None));
    let morph_gen = Rc::new(Cell::new(0u64));

    let origin_widgets: Rc<HashMap<ControlWidgetKind, (gtk4::Widget, gtk4::Widget, bool)>> =
        Rc::new(HashMap::from([
            (
                ControlWidgetKind::Wifi,
                (
                    wifi_surface.clone().upcast(),
                    wifi_inner.clone().upcast(),
                    true,
                ),
            ),
            (
                ControlWidgetKind::Bluetooth,
                (bt_surface.clone().upcast(), bt_inner.clone().upcast(), true),
            ),
            (
                ControlWidgetKind::AirDrop,
                (
                    airdrop_surface.clone().upcast(),
                    airdrop_inner.clone().upcast(),
                    true,
                ),
            ),
            (
                ControlWidgetKind::ScreenMirroring,
                (
                    mirror_btn.clone().upcast(),
                    mirror_icon.clone().upcast(),
                    true,
                ),
            ),
            (
                ControlWidgetKind::Focus,
                (focus_btn.clone().upcast(), focus_row.clone().upcast(), true),
            ),
            (
                ControlWidgetKind::Clipboard,
                (
                    clipboard_btn.clone().upcast(),
                    clipboard_row.clone().upcast(),
                    true,
                ),
            ),
            (
                ControlWidgetKind::Sound,
                (
                    sound_surface.clone().upcast(),
                    sound_inner.clone().upcast(),
                    false,
                ),
            ),
        ]));

    let redraw_subview_bgs: Rc<dyn Fn()> = {
        let bgs = subview_bgs.clone();
        Rc::new(move || {
            for bg in bgs.borrow().iter() {
                bg.queue_draw();
            }
        })
    };

    let cancel_morph: Rc<dyn Fn()> = {
        let gen = morph_gen.clone();
        let hide_bg = hide_subview_bg.clone();
        let redraw_bgs = redraw_subview_bgs.clone();
        let mgs = morph_glass_state.clone();
        let amg = active_morph_glass.clone();
        let mga = morph_glass_area.clone();
        let mbp = morph_backdrop_pic.clone();
        let mwp = morph_widget_pic.clone();
        let msp = morph_subview_pic.clone();
        let mp = morph_provider.clone();
        let ro = root_overlay.clone();
        let st = stack.clone();
        let sess = morph_session.clone();
        Rc::new(move || {
            gen.set(gen.get().wrapping_add(1));
            hide_bg.set(false);
            redraw_bgs();
            *mgs.borrow_mut() = None;
            *amg.borrow_mut() = None;
            *sess.borrow_mut() = None;
            mga.set_visible(false);
            mbp.set_visible(false);
            mbp.set_paintable(gdk::Paintable::NONE);
            mwp.set_visible(false);
            mwp.set_paintable(gdk::Paintable::NONE);
            msp.set_visible(false);
            msp.set_paintable(gdk::Paintable::NONE);
            mp.load_from_string("");
            ro.set_size_request(-1, -1);
            st.set_opacity(1.0);
        })
    };

    let open_subview: Rc<dyn Fn(&'static str, ControlWidgetKind)> = {
        let win_c = cc_window.clone();
        let stack_c = stack.clone();
        let main_box_c = main_box.clone();
        let ro_c = root_overlay.clone();
        let origins_c = origin_widgets.clone();
        let cards_c = subview_cards.clone();
        let hide_bg_c = hide_subview_bg.clone();
        let redraw_bgs_c = redraw_subview_bgs.clone();
        let mgs_c = morph_glass_state.clone();
        let amg_c = active_morph_glass.clone();
        let mga_c = morph_glass_area.clone();
        let mbp_c = morph_backdrop_pic.clone();
        let mwp_c = morph_widget_pic.clone();
        let msp_c = morph_subview_pic.clone();
        let mp_c = morph_provider.clone();
        let sess_c = morph_session.clone();
        let gen_c = morph_gen.clone();
        let send_now_c = send_glass_now.clone();
        let sync_c = sync_glass.clone();

        Rc::new(move |subview_name: &'static str, kind: ControlWidgetKind| {
            let Some((glass_w, content_w, is_circle)) = origins_c.get(&kind) else {
                stack_c.set_visible_child_name(subview_name);
                sync_c();
                return;
            };
            let Some(sub_card) = cards_c.get(subview_name).cloned() else {
                stack_c.set_visible_child_name(subview_name);
                sync_c();
                return;
            };
            let Some(src_bounds) = glass_w.compute_bounds(&win_c) else {
                stack_c.set_visible_child_name(subview_name);
                sync_c();
                return;
            };

            let main_win_w = win_c.width().max(CC_FULL_WIDTH + 16) as f64;
            let main_win_h = win_c.height().max(240) as f64;
            let src_in_main = MorphRect {
                x: src_bounds.x() as f64,
                y: src_bounds.y() as f64,
                w: src_bounds.width() as f64,
                h: src_bounds.height() as f64,
            };

            // Capturar instantáneas GPU de la rejilla principal y del contenido del widget origen
            let main_snap = {
                let mw = main_box_c.width();
                let mh = main_box_c.height();
                if mw > 8 && mh > 8 {
                    Some((
                        gtk4::WidgetPaintable::new(Some(&main_box_c)).current_image(),
                        mw,
                        mh,
                    ))
                } else {
                    None
                }
            };
            let widget_snap = {
                let cw = content_w.width();
                let ch = content_w.height();
                if cw > 4 && ch > 4 {
                    Some((
                        gtk4::WidgetPaintable::new(Some(content_w)).current_image(),
                        cw,
                        ch,
                    ))
                } else {
                    None
                }
            };

            // Medir tamaño destino estimado de la subvista (se refina en vivo en cuanto GTK4 la mapea)
            let sub_w = sub_card.measure(Orientation::Horizontal, -1).1.max(318) as f64;
            let sub_h = sub_card
                .measure(Orientation::Vertical, sub_w as i32)
                .1
                .max(200) as f64;
            let sub_win_w = sub_w + 16.0;
            let sub_win_h = sub_h + 8.0;

            let canvas_w = main_win_w.max(sub_win_w);
            let canvas_h = main_win_h.max(sub_win_h);

            let src_rect = morph_shift_for_right_anchor(src_in_main, main_win_w, canvas_w);
            let dst_rect_cell = Rc::new(Cell::new(MorphRect {
                x: canvas_w - 8.0 - sub_w,
                y: 0.0,
                w: sub_w,
                h: sub_h,
            }));

            *sess_c.borrow_mut() = Some(MorphSession {
                subview_name,
                src_rect_in_main: src_in_main,
                src_is_circle: *is_circle,
                main_win_w,
                main_win_h,
                main_snapshot: main_snap.clone(),
                widget_snapshot: widget_snap.clone(),
            });

            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);

            // Configurar lienzo común para evitar recortes durante la expansión
            ro_c.set_size_request(canvas_w.ceil() as i32, canvas_h.ceil() as i32);
            hide_bg_c.set(true);
            redraw_bgs_c();
            msp_c.set_visible(false);
            msp_c.set_paintable(gdk::Paintable::NONE);

            if let Some((ref paint, mw, mh)) = main_snap {
                mbp_c.set_paintable(Some(paint));
                mbp_c.set_size_request(mw, mh);
                mbp_c.set_visible(true);
            } else {
                mbp_c.set_visible(false);
            }
            let (widget_cw, widget_ch) = if let Some((ref paint, cw, ch)) = widget_snap {
                mwp_c.set_paintable(Some(paint));
                mwp_c.set_size_request(cw, ch);
                mwp_c.set_visible(true);
                (cw as f64, ch as f64)
            } else {
                mwp_c.set_visible(false);
                (src_rect.w, src_rect.h)
            };

            let init_frame = compute_morph_frame(
                src_rect,
                dst_rect_cell.get(),
                CC_TILE_SQUIRCLE_RADIUS,
                CC_SUBVIEW_SQUIRCLE_RADIUS,
                *is_circle,
                0.0,
                true,
            );
            *mgs_c.borrow_mut() = Some((init_frame.rect, init_frame.radius, init_frame.exponent));
            *amg_c.borrow_mut() = Some((
                init_frame.rect,
                init_frame.radius as f32,
                init_frame.is_capsule_blur,
            ));
            mga_c.set_visible(true);
            mga_c.queue_draw();

            let (cx0, cy0) = init_frame.rect.center();
            mp_c.load_from_string(&format!(
                ".cc-morph-backdrop {{ opacity: {:.3}; transform: scale({:.4}); }}\n\
                 .cc-morph-widget {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px); }}\n\
                 .cc-subview-morph-target {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}",
                init_frame.backdrop_alpha,
                init_frame.backdrop_scale,
                init_frame.widget_alpha,
                cx0 - widget_cw * 0.5,
                cy0 - widget_ch * 0.5,
                init_frame.subview_alpha,
                init_frame.subview_dx,
                init_frame.subview_dy,
                init_frame.subview_scale,
            ));

            stack_c.set_opacity(1.0);
            stack_c.set_visible_child_name(subview_name);
            send_now_c();

            let started_at = std::time::Instant::now();
            let duration = std::time::Duration::from_millis(260);
            let is_circle_v = *is_circle;

            let win_t = win_c.clone();
            let ro_t = ro_c.clone();
            let stack_t = stack_c.clone();
            let sub_card_t = sub_card.clone();
            let dst_cell_t = dst_rect_cell.clone();
            let hide_bg_t = hide_bg_c.clone();
            let redraw_bgs_t = redraw_bgs_c.clone();
            let mgs_t = mgs_c.clone();
            let amg_t = amg_c.clone();
            let mga_t = mga_c.clone();
            let mbp_t = mbp_c.clone();
            let mwp_t = mwp_c.clone();
            let mp_t = mp_c.clone();
            let gen_t = gen_c.clone();
            let send_t = send_now_c.clone();
            let sync_t = sync_c.clone();

            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                if gen_t.get() != my_gen || !win_t.is_visible() {
                    return glib::ControlFlow::Break;
                }

                // Refinar destino con las medidas reales de la subvista ya mapeada
                if let Some(real_b) = sub_card_t.compute_bounds(&win_t) {
                    if real_b.width() > 32.0 && real_b.height() > 32.0 {
                        dst_cell_t.set(MorphRect {
                            x: real_b.x() as f64,
                            y: real_b.y() as f64,
                            w: real_b.width() as f64,
                            h: real_b.height() as f64,
                        });
                    }
                }

                let t = (started_at.elapsed().as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0);
                let frame = compute_morph_frame(
                    src_rect,
                    dst_cell_t.get(),
                    CC_TILE_SQUIRCLE_RADIUS,
                    CC_SUBVIEW_SQUIRCLE_RADIUS,
                    is_circle_v,
                    t,
                    true,
                );

                if t >= 1.0 {
                    hide_bg_t.set(false);
                    redraw_bgs_t();
                    *mgs_t.borrow_mut() = None;
                    *amg_t.borrow_mut() = None;
                    mga_t.set_visible(false);
                    mbp_t.set_visible(false);
                    mwp_t.set_visible(false);
                    mp_t.load_from_string("");
                    ro_t.set_size_request(-1, -1);
                    sync_t();
                    return glib::ControlFlow::Break;
                }

                // Si la subvista es más baja que la rejilla, la ventana se encoge poco a poco hasta
                // su alto final en vez de hacerlo de golpe al terminar: el telón del compositor sigue
                // el alto de la ventana y saltaba en el último fotograma.
                let final_h = {
                    let fw = stack_t.width();
                    stack_t
                        .measure(Orientation::Vertical, if fw > 0 { fw } else { -1 })
                        .1 as f64
                };
                if final_h > 0.0 && final_h < canvas_h {
                    let s = ((t - 0.2) / 0.7).clamp(0.0, 1.0);
                    let s = s * s * (3.0 - 2.0 * s);
                    let curve = canvas_h + (final_h - canvas_h) * s;
                    // Nunca por debajo de lo que aún se dibuja: el cristal en morph y la subvista
                    // desplazada/escalada (más el relleno inferior de la pila).
                    let dst = dst_cell_t.get();
                    let card_bottom = dst.y
                        + dst.h * 0.5
                        + frame.subview_dy
                        + dst.h * 0.5 * frame.subview_scale;
                    let morph_bottom = frame.rect.y + frame.rect.h;
                    let h = curve
                        .max(card_bottom.max(morph_bottom) + CC_STACK_BOTTOM_PAD)
                        .clamp(final_h, canvas_h);
                    ro_t.set_size_request(canvas_w.ceil() as i32, h.ceil() as i32);
                }

                *mgs_t.borrow_mut() = Some((frame.rect, frame.radius, frame.exponent));
                *amg_t.borrow_mut() =
                    Some((frame.rect, frame.radius as f32, frame.is_capsule_blur));
                mga_t.queue_draw();

                let (cx, cy) = frame.rect.center();
                let w_scale = 1.0 + 0.08 * (1.0 - frame.widget_alpha);
                mp_t.load_from_string(&format!(
                    ".cc-morph-backdrop {{ opacity: {:.3}; transform: scale({:.4}); }}\n\
                     .cc-morph-widget {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}\n\
                     .cc-subview-morph-target {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}",
                    frame.backdrop_alpha,
                    frame.backdrop_scale,
                    frame.widget_alpha,
                    cx - widget_cw * 0.5,
                    cy - widget_ch * 0.5,
                    w_scale,
                    frame.subview_alpha,
                    frame.subview_dx,
                    frame.subview_dy,
                    frame.subview_scale,
                ));
                send_t();
                glib::ControlFlow::Continue
            });
        })
    };

    let close_subview: Rc<dyn Fn()> = {
        let win_c = cc_window.clone();
        let stack_c = stack.clone();
        let ro_c = root_overlay.clone();
        let cards_c = subview_cards.clone();
        let inners_c = subview_inners.clone();
        let hide_bg_c = hide_subview_bg.clone();
        let redraw_bgs_c = redraw_subview_bgs.clone();
        let mgs_c = morph_glass_state.clone();
        let amg_c = active_morph_glass.clone();
        let mga_c = morph_glass_area.clone();
        let mbp_c = morph_backdrop_pic.clone();
        let mwp_c = morph_widget_pic.clone();
        let msp_c = morph_subview_pic.clone();
        let mp_c = morph_provider.clone();
        let sess_c = morph_session.clone();
        let gen_c = morph_gen.clone();
        let cancel_c = cancel_morph.clone();
        let send_now_c = send_glass_now.clone();
        let sync_c = sync_glass.clone();

        Rc::new(move || {
            let sess_opt = sess_c.borrow_mut().take();
            let Some(sess) = sess_opt else {
                cancel_c();
                stack_c.set_visible_child_name("main");
                sync_c();
                return;
            };

            let cur_win_w = win_c.width().max(334) as f64;
            let cur_win_h = win_c.height().max(200) as f64;

            // Si estábamos a mitad de una apertura, partir desde el rectángulo interpolado actual
            let current_morph_rect = mgs_c.borrow().map(|(r, _, _)| r);
            let sub_bounds = current_morph_rect.or_else(|| {
                cards_c
                    .get(sess.subview_name)
                    .and_then(|card| card.compute_bounds(&win_c))
                    .map(|b| MorphRect {
                        x: b.x() as f64,
                        y: b.y() as f64,
                        w: b.width() as f64,
                        h: b.height() as f64,
                    })
            });

            let Some(raw_dst_rect) = sub_bounds else {
                cancel_c();
                stack_c.set_visible_child_name("main");
                sync_c();
                return;
            };

            // Capturar instantánea del contenido de la subvista (sin fondo cristal) antes de ocultarla
            let sub_snap = inners_c.get(sess.subview_name).and_then(|inner| {
                let sw = inner.width();
                let sh = inner.height();
                if sw > 8 && sh > 8 {
                    Some((
                        gtk4::WidgetPaintable::new(Some(inner)).current_image(),
                        sw,
                        sh,
                    ))
                } else {
                    None
                }
            });

            let canvas_w = sess.main_win_w.max(cur_win_w);
            let canvas_h = sess.main_win_h.max(cur_win_h);

            let dst_rect = morph_shift_for_right_anchor(raw_dst_rect, cur_win_w, canvas_w);
            let src_rect =
                morph_shift_for_right_anchor(sess.src_rect_in_main, sess.main_win_w, canvas_w);

            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);

            ro_c.set_size_request(canvas_w.ceil() as i32, canvas_h.ceil() as i32);
            hide_bg_c.set(true);
            redraw_bgs_c();
            stack_c.set_opacity(0.0);

            if let Some((ref paint, mw, mh)) = sess.main_snapshot {
                mbp_c.set_paintable(Some(paint));
                mbp_c.set_size_request(mw, mh);
                mbp_c.set_visible(true);
            } else {
                mbp_c.set_visible(false);
            }
            let (widget_cw, widget_ch) = if let Some((ref paint, cw, ch)) = sess.widget_snapshot {
                mwp_c.set_paintable(Some(paint));
                mwp_c.set_size_request(cw, ch);
                mwp_c.set_visible(true);
                (cw as f64, ch as f64)
            } else {
                mwp_c.set_visible(false);
                (src_rect.w, src_rect.h)
            };
            let has_sub_snap = if let Some((ref paint, sw, sh)) = sub_snap {
                msp_c.set_paintable(Some(paint));
                msp_c.set_size_request(sw, sh);
                msp_c.set_visible(true);
                true
            } else {
                msp_c.set_visible(false);
                false
            };

            let init_frame = compute_morph_frame(
                src_rect,
                dst_rect,
                CC_TILE_SQUIRCLE_RADIUS,
                CC_SUBVIEW_SQUIRCLE_RADIUS,
                sess.src_is_circle,
                0.0,
                false,
            );
            *mgs_c.borrow_mut() = Some((init_frame.rect, init_frame.radius, init_frame.exponent));
            *amg_c.borrow_mut() = Some((
                init_frame.rect,
                init_frame.radius as f32,
                init_frame.is_capsule_blur,
            ));
            mga_c.set_visible(true);
            mga_c.queue_draw();

            let (cx0, cy0) = init_frame.rect.center();
            let sub_css_0 = if has_sub_snap {
                format!(
                    ".cc-morph-subview {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}",
                    init_frame.subview_alpha,
                    dst_rect.x + init_frame.subview_dx,
                    dst_rect.y + init_frame.subview_dy,
                    init_frame.subview_scale,
                )
            } else {
                String::new()
            };
            mp_c.load_from_string(&format!(
                ".cc-morph-backdrop {{ opacity: {:.3}; transform: scale({:.4}); }}\n\
                 .cc-morph-widget {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px); }}\n\
                 {sub_css_0}",
                init_frame.backdrop_alpha,
                init_frame.backdrop_scale,
                init_frame.widget_alpha,
                cx0 - widget_cw * 0.5,
                cy0 - widget_ch * 0.5,
            ));
            send_now_c();

            let started_at = std::time::Instant::now();
            let duration = std::time::Duration::from_millis(240);
            let is_circle_v = sess.src_is_circle;

            let win_t = win_c.clone();
            let stack_t = stack_c.clone();
            let ro_t = ro_c.clone();
            let hide_bg_t = hide_bg_c.clone();
            let redraw_bgs_t = redraw_bgs_c.clone();
            let mgs_t = mgs_c.clone();
            let amg_t = amg_c.clone();
            let mga_t = mga_c.clone();
            let mbp_t = mbp_c.clone();
            let mwp_t = mwp_c.clone();
            let msp_t = msp_c.clone();
            let mp_t = mp_c.clone();
            let gen_t = gen_c.clone();
            let send_t = send_now_c.clone();
            let sync_t = sync_c.clone();

            glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                if gen_t.get() != my_gen || !win_t.is_visible() {
                    return glib::ControlFlow::Break;
                }

                let t = (started_at.elapsed().as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0);
                let frame = compute_morph_frame(
                    src_rect,
                    dst_rect,
                    CC_TILE_SQUIRCLE_RADIUS,
                    CC_SUBVIEW_SQUIRCLE_RADIUS,
                    is_circle_v,
                    t,
                    false,
                );

                if t >= 1.0 {
                    hide_bg_t.set(false);
                    redraw_bgs_t();
                    *mgs_t.borrow_mut() = None;
                    *amg_t.borrow_mut() = None;
                    mga_t.set_visible(false);
                    mbp_t.set_visible(false);
                    mbp_t.set_paintable(gdk::Paintable::NONE);
                    mwp_t.set_visible(false);
                    mwp_t.set_paintable(gdk::Paintable::NONE);
                    msp_t.set_visible(false);
                    msp_t.set_paintable(gdk::Paintable::NONE);
                    mp_t.load_from_string("");
                    stack_t.set_visible_child_name("main");
                    stack_t.set_opacity(1.0);
                    ro_t.set_size_request(-1, -1);
                    sync_t();
                    return glib::ControlFlow::Break;
                }

                *mgs_t.borrow_mut() = Some((frame.rect, frame.radius, frame.exponent));
                *amg_t.borrow_mut() =
                    Some((frame.rect, frame.radius as f32, frame.is_capsule_blur));
                mga_t.queue_draw();

                let (cx, cy) = frame.rect.center();
                let w_scale = 1.0 + 0.08 * (1.0 - frame.widget_alpha);
                let sub_css = if has_sub_snap {
                    format!(
                        ".cc-morph-subview {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}",
                        frame.subview_alpha,
                        dst_rect.x + frame.subview_dx,
                        dst_rect.y + frame.subview_dy,
                        frame.subview_scale,
                    )
                } else {
                    String::new()
                };
                mp_t.load_from_string(&format!(
                    ".cc-morph-backdrop {{ opacity: {:.3}; transform: scale({:.4}); }}\n\
                     .cc-morph-widget {{ opacity: {:.3}; transform: translate({:.2}px, {:.2}px) scale({:.4}); }}\n\
                     {sub_css}",
                    frame.backdrop_alpha,
                    frame.backdrop_scale,
                    frame.widget_alpha,
                    cx - widget_cw * 0.5,
                    cy - widget_ch * 0.5,
                    w_scale,
                ));
                send_t();
                glib::ControlFlow::Continue
            });
        })
    };
    *close_subview_slot.borrow_mut() = Some(close_subview.clone());

    // ==========================================
    // Envolver cada uno de los 11 widgets con Overlay (badge "−" en edición + DnD)
    // ==========================================
    struct TileEntry {
        overlay: Overlay,
        glass_widget: gtk4::Widget,
        remove_btn: Button,
        radius: f32,
        is_capsule: bool,
    }

    let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let mut tile_map: HashMap<ControlWidgetKind, TileEntry> = HashMap::new();

    let tile_r = CC_TILE_SQUIRCLE_RADIUS as f32;
    let all_specs: Vec<(ControlWidgetKind, gtk4::Widget, gtk4::Widget, f32, bool)> = vec![
        (
            ControlWidgetKind::Wifi,
            wifi_surface.clone().upcast(),
            wifi_surface.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::Bluetooth,
            bt_surface.clone().upcast(),
            bt_surface.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::AirDrop,
            airdrop_surface.clone().upcast(),
            airdrop_surface.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::NowPlaying,
            media_surface.clone().upcast(),
            media_surface.clone().upcast(),
            tile_r,
            false,
        ),
        (
            ControlWidgetKind::StageManager,
            stage_btn.clone().upcast(),
            stage_btn.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::ScreenMirroring,
            mirror_btn.clone().upcast(),
            mirror_btn.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::DarkMode,
            dark_btn.clone().upcast(),
            dark_btn.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::DesktopFinder,
            desktop_btn.clone().upcast(),
            desktop_btn.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::Focus,
            focus_btn.clone().upcast(),
            focus_btn.clone().upcast(),
            tile_r,
            true,
        ),
        (
            ControlWidgetKind::Display,
            display_surface.clone().upcast(),
            display_header.clone().upcast(),
            tile_r,
            false,
        ),
        (
            ControlWidgetKind::Sound,
            sound_surface.clone().upcast(),
            sound_header.clone().upcast(),
            tile_r,
            false,
        ),
        (
            ControlWidgetKind::Clipboard,
            clipboard_btn.clone().upcast(),
            clipboard_btn.clone().upcast(),
            tile_r,
            true,
        ),
    ];

    struct DragPreviewState {
        original_cfg: Option<ControlCenterConfig>,
        last_target: Option<(u8, u8)>,
        preview_cfg: Option<ControlCenterConfig>,
        committed: bool,
        locked_total_rows: Option<u8>,
    }

    let drag_preview = Rc::new(RefCell::new(DragPreviewState {
        original_cfg: None,
        last_target: None,
        preview_cfg: None,
        committed: false,
        locked_total_rows: None,
    }));
    let empty_slots: Rc<RefCell<Vec<GtkBox>>> = Rc::new(RefCell::new(Vec::new()));
    let drag_placeholder: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));
    let current_cell_size = Rc::new(Cell::new(CC_CELL_SIZE));
    let current_total_rows = Rc::new(Cell::new(8u8));

    // Proveedor CSS ligero y compartido para animar suavemente (FLIP 60fps) los desplazamientos
    // e intercambios de controles dentro de la cuadrícula sin alterar el layout del `GtkGrid`.
    let anim_provider = gtk4::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &anim_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );
    }
    let active_tile_anims: Rc<RefCell<HashMap<ControlWidgetKind, TileSlideAnim>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let anim_ticker_running = Rc::new(Cell::new(false));
    let apply_layout_slot: Rc<
        RefCell<Option<Rc<dyn Fn(&ControlCenterConfig, Option<ControlWidgetKind>)>>>,
    > = Rc::new(RefCell::new(None));

    for (kind, glass_widget, drag_handle, radius, is_capsule) in all_specs {
        let overlay = Overlay::new();
        overlay.add_css_class(&format!("cc-tile-anim-{}", kind.id()));
        overlay.set_child(Some(&glass_widget));

        let remove_btn = Button::builder()
            .label("−")
            .css_classes(["cc-edit-remove-badge"])
            .halign(Align::Start)
            .valign(Align::Start)
            .has_frame(false)
            .visible(false)
            .tooltip_text(t("control_center.remove_from_cc"))
            .build();
        overlay.add_overlay(&remove_btn);

        // Quitar control al pulsar el botón "−" (conservando los huecos de la rejilla durante edición)
        {
            let rb_slot = rebuild_slot.clone();
            let ed_c = editor_handle.clone();
            remove_btn.connect_clicked(move |_| {
                let mut cfg = ControlCenterConfig::load();
                if cfg.remove_widget_preserve_layout(kind) {
                    let _ = cfg.save();
                    if let Some(ref f) = *rb_slot.borrow() {
                        f();
                    }
                    if let Some(ref ed) = *ed_c.borrow() {
                        ed.refresh();
                    }
                }
            });
        }

        // DragSource bidireccional: el widget flotante se captura al 100% de opacidad y en la
        // rejilla se muestra únicamente el hueco exacto del espacio a ocupar (1×1, 2×1, 2×2 o 4×1).
        {
            let make_begin = || -> Rc<dyn Fn()> {
                let drag_flag_b = is_dragging.clone();
                let preview_b = drag_preview.clone();
                let rows_b = current_total_rows.clone();
                let apply_slot_b = apply_layout_slot.clone();
                Rc::new(move || {
                    drag_flag_b.set(true);
                    let orig = ControlCenterConfig::load();
                    {
                        let mut st = preview_b.borrow_mut();
                        st.original_cfg = Some(orig.clone());
                        st.last_target = None;
                        st.preview_cfg = None;
                        st.committed = false;
                        st.locked_total_rows = Some(rows_b.get());
                    }
                    crate::ui::status_tray::set_tray_drag_highlight(true);
                    if let Some(ref apply_fn) = *apply_slot_b.borrow() {
                        apply_fn(&orig, Some(kind));
                    }
                })
            };
            let make_end = || -> Rc<dyn Fn()> {
                let drag_flag_e = is_dragging.clone();
                let preview_e = drag_preview.clone();
                let rb_e = rebuild_slot.clone();
                Rc::new(move || {
                    drag_flag_e.set(false);
                    crate::ui::status_tray::set_tray_drag_highlight(false);
                    let was_committed = {
                        let mut st = preview_e.borrow_mut();
                        let c = st.committed;
                        st.original_cfg = None;
                        st.last_target = None;
                        st.preview_cfg = None;
                        st.committed = false;
                        st.locked_total_rows = None;
                        c
                    };
                    if !was_committed {
                        if let Some(ref f) = *rb_e.borrow() {
                            f();
                        }
                    }
                })
            };

            attach_drag_source_with_preview(
                &drag_handle,
                &glass_widget,
                DragPayload::FromControlCenter(kind),
                None,
                Some(make_begin()),
                Some(make_end()),
            );

            // Para Pantalla y Sonido, en modo edición permitir arrastrar desde toda la tarjeta
            // (los sliders ya están deshabilitados durante edición), manteniendo el arrastre desde
            // la cabecera en modo normal.
            if drag_handle != glass_widget {
                let edit_allow = edit_mode.clone();
                attach_drag_source_with_preview(
                    &glass_widget,
                    &glass_widget,
                    DragPayload::FromControlCenter(kind),
                    Some(Rc::new(move || edit_allow.get())),
                    Some(make_begin()),
                    Some(make_end()),
                );
            }
        }

        tile_map.insert(
            kind,
            TileEntry {
                overlay,
                glass_widget,
                remove_btn,
                radius,
                is_capsule,
            },
        );
    }

    let tile_map = Rc::new(tile_map);

    // Helper que aplica una disposición `ControlCenterConfig` al `GtkGrid` IN-PLACE mediante
    // `GridLayoutChild::set_column/set_row` sin desanclar ningún widget activo durante un arrastre,
    // animando suavemente (FLIP) los controles que intercambian o ceden su posición.
    let apply_grid_layout: Rc<dyn Fn(&ControlCenterConfig, Option<ControlWidgetKind>)> = {
        let grid_c = grid.clone();
        let tiles_c = tile_map.clone();
        let coords_c = cell_coords.clone();
        let targets_c = glass_targets.clone();
        let slots_c = empty_slots.clone();
        let placeholder_c = drag_placeholder.clone();
        let edit_c = edit_mode.clone();
        let edit_btn_c = edit_controls_btn.clone();
        let br_scale_c = brightness_scale.clone();
        let vol_scale_c = volume_scale.clone();
        let cell_c = current_cell_size.clone();
        let rows_c = current_total_rows.clone();
        let preview_c = drag_preview.clone();
        let anims_c = active_tile_anims.clone();
        let anim_prov_c = anim_provider.clone();
        let anim_tick_c = anim_ticker_running.clone();
        let sync_c = sync_glass.clone();

        Rc::new(move |cfg: &ControlCenterConfig, dragging_kind: Option<ControlWidgetKind>| {
            let editing = edit_c.get();
            let prev_coords = coords_c.borrow().clone();
            coords_c.borrow_mut().clear();
            targets_c.borrow_mut().clear();

            br_scale_c.set_sensitive(!editing);
            vol_scale_c.set_sensitive(!editing);

            // Limpiar los huecos vacíos anteriores y el marcador de destino previo (no tienen DragSource).
            for slot in slots_c.borrow_mut().drain(..) {
                if slot.parent().as_ref() == Some(grid_c.upcast_ref::<gtk4::Widget>()) {
                    grid_c.remove(&slot);
                }
            }
            if let Some(prev_ph) = placeholder_c.borrow_mut().take() {
                if prev_ph.parent().as_ref() == Some(grid_c.upcast_ref::<gtk4::Widget>()) {
                    grid_c.remove(&prev_ph);
                }
            }

            // Quitar del Grid cualquier control que ya no pertenezca a `cfg`
            // (nunca desanclamos el control activamente arrastrado para no cortar el DnD).
            for (&kind, tile) in tiles_c.iter() {
                let in_cfg = cfg.contains(kind);
                let is_attached =
                    tile.overlay.parent().as_ref() == Some(grid_c.upcast_ref::<gtk4::Widget>());
                if !in_cfg && is_attached && Some(kind) != dragging_kind {
                    grid_c.remove(&tile.overlay);
                }
                if Some(kind) == dragging_kind {
                    // Ocultar el widget original en su celda para mostrar solo el hueco destino
                    // con su tamaño exacto (1×1, 2×1, 2×2 o 4×1), sin duplicar vista previa.
                    tile.overlay.set_opacity(0.0);
                } else {
                    tile.overlay.set_opacity(1.0);
                }
            }

            let grid_layout = grid_c
                .layout_manager()
                .and_then(|lm| lm.downcast::<gtk4::GridLayout>().ok());

            let mut dragged_entry_bounds: Option<(u8, u8, u8, u8)> = None;

            for entry in &cfg.widgets {
                if let Some(tile) = tiles_c.get(&entry.kind) {
                    let is_dragged_tile = Some(entry.kind) == dragging_kind;
                    tile.remove_btn.set_visible(editing && !is_dragged_tile);
                    if editing {
                        tile.glass_widget.add_css_class("cc-tile-editing");
                    } else {
                        tile.glass_widget.remove_css_class("cc-tile-editing");
                    }
                    let is_attached = tile.overlay.parent().as_ref()
                        == Some(grid_c.upcast_ref::<gtk4::Widget>());
                    if is_attached {
                        if let Some(ref gl) = grid_layout {
                            if let Ok(lc) = gl
                                .layout_child(&tile.overlay)
                                .downcast::<gtk4::GridLayoutChild>()
                            {
                                lc.set_column(entry.col as i32);
                                lc.set_row(entry.row as i32);
                                lc.set_column_span(entry.col_span as i32);
                                lc.set_row_span(entry.row_span as i32);
                            }
                        }
                    } else {
                        grid_c.attach(
                            &tile.overlay,
                            entry.col as i32,
                            entry.row as i32,
                            entry.col_span as i32,
                            entry.row_span as i32,
                        );
                    }
                    coords_c
                        .borrow_mut()
                        .insert(entry.kind, (entry.col, entry.row));
                    if is_dragged_tile {
                        dragged_entry_bounds =
                            Some((entry.col, entry.row, entry.col_span, entry.row_span));
                    } else {
                        targets_c.borrow_mut().push((
                            tile.glass_widget.clone(),
                            tile.radius,
                            tile.is_capsule,
                        ));
                    }
                }
            }

            // Mantener los controles 1×1 exactamente cuadrados al ancho real de columna
            // (sin re-medición durante arrastre para evitar saltos de tamaño en vivo).
            let cell = if dragging_kind.is_some() {
                cell_c.get()
            } else {
                for entry in &cfg.widgets {
                    if entry.col_span == 1 && entry.row_span == 1 {
                        if let Some(tile) = tiles_c.get(&entry.kind) {
                            tile.overlay.set_width_request(-1);
                            tile.overlay.set_height_request(-1);
                        }
                    }
                }
                let cols = ControlCenterConfig::GRID_COLS as i32;
                let col_spacing = grid_c.column_spacing() as i32;
                let natural_width = grid_c.measure(Orientation::Horizontal, -1).1;
                let computed = ((natural_width - col_spacing * (cols - 1)) / cols).max(CC_CELL_SIZE);
                cell_c.set(computed);
                computed
            };
            for entry in &cfg.widgets {
                if entry.col_span == 1 && entry.row_span == 1 {
                    if let Some(tile) = tiles_c.get(&entry.kind) {
                        tile.overlay.set_halign(Align::Center);
                        tile.overlay.set_valign(Align::Center);
                        tile.overlay.set_width_request(cell);
                        tile.overlay.set_height_request(cell);
                    }
                }
            }

            // Mostrar únicamente el espacio que ocupará el widget arrastrado (simple 1×1,
            // doble 2×1, cuádruple 2×2 o ancho 4×1) en la celda destino.
            if let Some((col, row, col_span, row_span)) = dragged_entry_bounds {
                let (ph_w, ph_h) =
                    drag_target_span_size(col_span, row_span, cell, CC_GRID_SPACING);
                let ph_is_circle = col_span == 1 && row_span == 1;
                let ph = GtkBox::builder()
                    .css_classes(if ph_is_circle {
                        vec!["cc-drag-target-slot", "cc-drag-target-capsule"]
                    } else {
                        vec!["cc-drag-target-slot"]
                    })
                    .width_request(ph_w)
                    .height_request(ph_h)
                    .halign(Align::Fill)
                    .valign(Align::Fill)
                    .can_target(false)
                    .build();
                grid_c.attach(&ph, col as i32, row as i32, col_span as i32, row_span as i32);
                *placeholder_c.borrow_mut() = Some(ph);
            }

            // Animación FLIP (220 ms cubic ease-out) para todos los widgets que cambiaron de celda
            // al intercambiarse o apartarse durante el arrastre.
            let stride = (cell + CC_GRID_SPACING) as f64;
            let now = std::time::Instant::now();
            let mut started_anim = false;
            {
                let mut anims = anims_c.borrow_mut();
                if let Some(dk) = dragging_kind {
                    anims.remove(&dk);
                }
                for entry in &cfg.widgets {
                    if Some(entry.kind) == dragging_kind {
                        continue;
                    }
                    if let Some(&(old_col, old_row)) = prev_coords.get(&entry.kind) {
                        if (old_col, old_row) != (entry.col, entry.row) {
                            let (cur_dx, cur_dy) = anims
                                .get(&entry.kind)
                                .and_then(|a| tile_slide_anim_offset(a, now))
                                .unwrap_or((0.0, 0.0));
                            let start_dx = (old_col as f64 - entry.col as f64) * stride + cur_dx;
                            let start_dy = (old_row as f64 - entry.row as f64) * stride + cur_dy;
                            anims.insert(
                                entry.kind,
                                TileSlideAnim {
                                    start_dx,
                                    start_dy,
                                    started_at: now,
                                    duration: std::time::Duration::from_millis(220),
                                },
                            );
                            started_anim = true;
                        }
                    }
                }
                if started_anim {
                    let css = build_tile_anims_css(&anims, now);
                    anim_prov_c.load_from_string(&css);
                }
            }
            if started_anim && !anim_tick_c.get() {
                anim_tick_c.set(true);
                let anims_t = anims_c.clone();
                let prov_t = anim_prov_c.clone();
                let tick_flag = anim_tick_c.clone();
                let sync_t = sync_c.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
                    let t_now = std::time::Instant::now();
                    let (css, done) = {
                        let mut anims = anims_t.borrow_mut();
                        anims.retain(|_, a| tile_slide_anim_offset(a, t_now).is_some());
                        if anims.is_empty() {
                            (String::new(), true)
                        } else {
                            (build_tile_anims_css(&anims, t_now), false)
                        }
                    };
                    prov_t.load_from_string(&css);
                    sync_t();
                    if done {
                        tick_flag.set(false);
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                });
            }

            if editing {
                edit_btn_c.set_visible(false);
                let min_rows = preview_c
                    .borrow()
                    .locked_total_rows
                    .unwrap_or(8)
                    .max(8);
                let total_rows = cfg.max_row_end().saturating_add(1).max(min_rows);
                rows_c.set(total_rows);
                let mut slots_guard = slots_c.borrow_mut();
                for target_row in 0..total_rows {
                    for c in 0..ControlCenterConfig::GRID_COLS {
                        if cfg.is_cell_occupied(c, target_row) {
                            continue;
                        }
                        let slot = GtkBox::builder()
                            .css_classes(["cc-edit-empty-slot"])
                            .width_request(cell)
                            .height_request(cell)
                            .halign(Align::Center)
                            .valign(Align::Center)
                            .build();
                        grid_c.attach(&slot, c as i32, target_row as i32, 1, 1);
                        slots_guard.push(slot);
                    }
                }
            } else {
                rows_c.set(cfg.max_row_end().max(1));
                // Rellenar los huecos con celdas invisibles del tamaño de una celda: GtkGrid deja las
                // filas sin controles propios a 0 px, y un control de 2 filas (p. ej. Reproduciendo)
                // estiraría al vecino de la otra fila (Wi-Fi al quitar Bluetooth).
                let mut slots_guard = slots_c.borrow_mut();
                for target_row in 0..cfg.max_row_end() {
                    for c in 0..ControlCenterConfig::GRID_COLS {
                        if cfg.is_cell_occupied(c, target_row) {
                            continue;
                        }
                        let filler = GtkBox::builder()
                            .width_request(cell)
                            .height_request(cell)
                            .halign(Align::Center)
                            .valign(Align::Center)
                            .can_target(false)
                            .build();
                        grid_c.attach(&filler, c as i32, target_row as i32, 1, 1);
                        slots_guard.push(filler);
                    }
                }
                drop(slots_guard);
                edit_btn_c.set_visible(true);
                targets_c.borrow_mut().push((
                    edit_btn_c.clone().upcast::<gtk4::Widget>(),
                    CC_EDIT_BTN_SQUIRCLE_RADIUS as f32,
                    false,
                ));
            }

            sync_c();
        })
    };
    *apply_layout_slot.borrow_mut() = Some(apply_grid_layout.clone());

    // Función de reconstrucción del Grid (carga configuración persistida y aplica layout)
    let rebuild_grid: Rc<dyn Fn()> = {
        let edit_c = edit_mode.clone();
        let apply_c = apply_grid_layout.clone();

        Rc::new(move || {
            let mb_cfg = malus_de_common::config::MenuBarConfig::load();
            let mut cfg = ControlCenterConfig::load();
            let editing = edit_c.get();
            let synced = if editing {
                cfg.sync_with_menubar_preserve_layout(&mb_cfg)
            } else {
                cfg.sync_with_menubar(&mb_cfg)
            };
            if synced {
                let _ = cfg.save();
            }
            apply_c(&cfg, None);
        })
    };
    *rebuild_slot.borrow_mut() = Some(rebuild_grid.clone());

    // DropTarget único y persistente sobre el `Grid` para reordenar en vivo (los widgets se mueven
    // en tiempo real al pasar el cursor por encima de cada celda sin desanclar el DragSource).
    {
        let grid_drop = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );

        let update_live_preview: Rc<dyn Fn(f64, f64) -> gdk::DragAction> = {
            let preview_m = drag_preview.clone();
            let apply_m = apply_grid_layout.clone();
            let cell_m = current_cell_size.clone();
            let rows_m = current_total_rows.clone();
            Rc::new(move |x: f64, y: f64| {
                let Some(payload) = active_drag_payload() else {
                    return gdk::DragAction::MOVE;
                };
                let (col, row) = grid_cell_from_point(
                    x,
                    y,
                    cell_m.get(),
                    CC_GRID_SPACING,
                    rows_m.get(),
                );
                let next_cfg_opt = {
                    let mut st = preview_m.borrow_mut();
                    if st.last_target == Some((col, row)) {
                        return gdk::DragAction::MOVE;
                    }
                    let base = st
                        .original_cfg
                        .get_or_insert_with(ControlCenterConfig::load)
                        .clone();
                    if st.locked_total_rows.is_none() {
                        st.locked_total_rows = Some(rows_m.get());
                    }
                    let mut candidate = base;
                    candidate.place_widget_at(payload.kind(), col, row);
                    st.last_target = Some((col, row));
                    st.preview_cfg = Some(candidate.clone());
                    Some(candidate)
                };
                if let Some(next_cfg) = next_cfg_opt {
                    apply_m(&next_cfg, Some(payload.kind()));
                }
                gdk::DragAction::MOVE
            })
        };

        {
            let upd_enter = update_live_preview.clone();
            grid_drop.connect_enter(move |_, x, y| upd_enter(x, y));
        }
        {
            let upd_motion = update_live_preview.clone();
            grid_drop.connect_motion(move |_, x, y| upd_motion(x, y));
        }
        {
            let preview_l = drag_preview.clone();
            let apply_l = apply_grid_layout.clone();
            grid_drop.connect_leave(move |_| {
                let restore = {
                    let mut st = preview_l.borrow_mut();
                    if st.committed {
                        return;
                    }
                    st.last_target = None;
                    st.preview_cfg = None;
                    st.original_cfg.clone()
                };
                if let Some(orig) = restore {
                    let dragging = active_drag_payload().map(|p| p.kind());
                    apply_l(&orig, dragging);
                }
            });
        }
        {
            let preview_d = drag_preview.clone();
            let rb_d = rebuild_slot.clone();
            let ed_d = editor_handle.clone();
            let cell_d = current_cell_size.clone();
            let rows_d = current_total_rows.clone();
            grid_drop.connect_drop(move |_, value, x, y| {
                let payload = value
                    .get::<String>()
                    .ok()
                    .and_then(|raw| DragPayload::decode(&raw))
                    .or_else(active_drag_payload);
                let Some(payload) = payload else {
                    return false;
                };
                let (col, row) = grid_cell_from_point(
                    x,
                    y,
                    cell_d.get(),
                    CC_GRID_SPACING,
                    rows_d.get(),
                );
                let dropped_kind = payload.kind();
                let mut cfg = {
                    let mut st = preview_d.borrow_mut();
                    st.committed = true;
                    st.last_target = None;
                    let res = st
                        .preview_cfg
                        .take()
                        .or_else(|| st.original_cfg.clone())
                        .unwrap_or_else(ControlCenterConfig::load);
                    st.original_cfg = None;
                    st.locked_total_rows = None;
                    res
                };
                if matches!(payload, DragPayload::FromTray(_)) {
                    unpin_widget_from_tray(dropped_kind);
                }
                if !cfg.contains(dropped_kind) {
                    cfg.place_widget_at(dropped_kind, col, row);
                }
                let _ = cfg.save();
                if let Some(ref f) = *rb_d.borrow() {
                    f();
                }
                if let Some(ref ed) = *ed_d.borrow() {
                    ed.refresh();
                }
                info!(
                    "🎛 [ControlCenter] Soltado {:?} en ({}, {})",
                    dropped_kind, col, row
                );
                true
            });
        }

        grid.add_controller(grid_drop);
    }

    // DropTarget global sobre el contenedor exterior (respaldo si se suelta fuera del Grid)
    {
        let root_drop = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let rb_slot = rebuild_slot.clone();
        let ed_c = editor_handle.clone();
        let preview_r = drag_preview.clone();
        root_drop.connect_drop(move |_, value, _, _| {
            let Ok(raw) = value.get::<String>() else {
                return false;
            };
            let Some(payload) = DragPayload::decode(&raw) else {
                return false;
            };
            preview_r.borrow_mut().committed = true;
            let mut cfg = ControlCenterConfig::load();
            match payload {
                DragPayload::FromTray(kind) => {
                    unpin_widget_from_tray(kind);
                    cfg.add_widget(kind);
                    let _ = cfg.save();
                }
                DragPayload::FromControlCenter(kind) => {
                    if cfg.add_widget(kind) {
                        let _ = cfg.save();
                    }
                }
            }
            if let Some(ref f) = *rb_slot.borrow() {
                f();
            }
            if let Some(ref ed) = *ed_c.borrow() {
                ed.refresh();
            }
            true
        });
        main_box.add_controller(root_drop);
    }

    // Activar / desactivar Modo Edición (abre o cierra «Editar controles» y el botón [+] en el tray)
    let set_edit_mode: Rc<dyn Fn(bool)> = {
        let edit_c = edit_mode.clone();
        let rb_c = rebuild_grid.clone();
        let ed_c = editor_handle.clone();
        let stack_c = stack.clone();
        let app_c = app.cloned();
        let cancel_m = cancel_morph.clone();
        let edit_mode_self: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
        let self_holder = edit_mode_self.clone();
        let f: Rc<dyn Fn(bool)> = Rc::new(move |active: bool| {
            edit_c.set(active);
            if !active {
                // Al salir del modo edición, compactar únicamente filas horizontales
                // completamente vacías, preservando la posición exacta del resto de controles.
                let mut cc_cfg = ControlCenterConfig::load();
                if cc_cfg.compact_empty_rows() {
                    let _ = cc_cfg.save();
                }
            }
            cancel_m();
            stack_c.set_visible_child_name("main");
            crate::ui::status_tray::set_tray_edit_mode(active);
            rb_c();

            if active {
                let mut ed_opt = ed_c.borrow_mut();
                if ed_opt.is_none() {
                    let rb_for_ed = rb_c.clone();
                    let self_for_done = self_holder.clone();
                    let handle = create_control_center_editor_window(
                        app_c.as_ref(),
                        rb_for_ed,
                        Rc::new(move || {
                            if let Some(ref set_ed) = *self_for_done.borrow() {
                                set_ed(false);
                            }
                        }),
                    );
                    *ed_opt = Some(handle);
                }
                if let Some(ref handle) = *ed_opt {
                    handle.show();
                }
            } else if let Some(ref handle) = *ed_c.borrow() {
                handle.hide();
            }
        });
        *edit_mode_self.borrow_mut() = Some(f.clone());
        f
    };

    // ==========================================
    // Conexiones de interactividad de los 11 controles
    // ==========================================

    // 1. Wi-Fi (clic círculo: encender/apagar; clic texto: subvista)
    {
        let w_btn = wifi_power_btn.clone();
        let w_ico = wifi_icon.clone();
        let w_sub = wifi_sub.clone();
        let em = edit_mode.clone();
        wifi_power_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            let btn = w_btn.clone();
            let ico = w_ico.clone();
            let sub = w_sub.clone();
            glib::MainContext::default().spawn_local(async move {
                let current = NetworkService::is_wifi_enabled().await;
                let _ = NetworkService::set_wifi_enabled(!current).await;
                update_wifi_ui_async(&btn, &ico, &sub).await;
            });
        });

        let open_s = open_subview.clone();
        let rf = refresh_wifi.clone();
        let em = edit_mode.clone();
        wifi_nav_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("wifi", ControlWidgetKind::Wifi);
        });
    }

    // 2. Bluetooth (clic círculo: encender/apagar; clic texto: subvista)
    {
        let b_btn = bt_power_btn.clone();
        let b_ico = bt_icon.clone();
        let b_sub = bt_sub.clone();
        let em = edit_mode.clone();
        bt_power_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            let btn = b_btn.clone();
            let ico = b_ico.clone();
            let sub = b_sub.clone();
            glib::MainContext::default().spawn_local(async move {
                let current = BluetoothService::is_powered().await;
                let _ = BluetoothService::set_powered(!current).await;
                update_bluetooth_ui_async(&btn, &ico, &sub).await;
            });
        });

        let open_s = open_subview.clone();
        let rf = refresh_bt.clone();
        let em = edit_mode.clone();
        bt_nav_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("bluetooth", ControlWidgetKind::Bluetooth);
        });
    }

    // 3. AirDrop (abre subvista AirDrop)
    {
        let open1 = open_subview.clone();
        let rf1 = refresh_airdrop.clone();
        let em1 = edit_mode.clone();
        airdrop_power_btn.connect_clicked(move |_| {
            if em1.get() {
                return;
            }
            rf1();
            open1("airdrop", ControlWidgetKind::AirDrop);
        });
        let open2 = open_subview.clone();
        let rf2 = refresh_airdrop.clone();
        let em2 = edit_mode.clone();
        airdrop_nav_btn.connect_clicked(move |_| {
            if em2.get() {
                return;
            }
            rf2();
            open2("airdrop", ControlWidgetKind::AirDrop);
        });
    }

    // 5. Organizador visual / Auto-Tiling
    let set_tiling_state: Rc<dyn Fn(bool)> = {
        let btn_c = stage_btn.clone();
        let ico_c = stage_icon.clone();
        let flag_c = stage_active_flag.clone();
        Rc::new(move |enabled: bool| {
            flag_c.set(enabled);
            if enabled {
                ico_c.set_icon_name(Some("view-grid-symbolic"));
                btn_c.add_css_class("cc-glass-circle-active");
            } else {
                ico_c.set_icon_name(Some("view-paged-symbolic"));
                btn_c.remove_css_class("cc-glass-circle-active");
            }
            btn_c.queue_draw();
        })
    };
    {
        let flag_c = stage_active_flag;
        let set_c = set_tiling_state.clone();
        let em = edit_mode.clone();
        stage_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            let next = !flag_c.get();
            set_c(next);
            let _ = IpcClient::send_command(IpcMessage::ToggleAutoTiling);
        });
    }

    // 6. Duplicar pantalla / Disposición de monitores
    {
        let open_s = open_subview.clone();
        let rf = refresh_displays_subview.clone();
        let em = edit_mode.clone();
        mirror_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("displays", ControlWidgetKind::ScreenMirroring);
        });
    }

    // 7. Modo oscuro (glifo simbólico del sistema `dark-mode-symbolic`)
    let sync_theme_fn: Rc<dyn Fn(bool)> = {
        let win_c = cc_window.clone();
        let flag_c = dark_state_flag.clone();
        let btn_c = dark_btn.clone();
        Rc::new(move |is_dark: bool| {
            flag_c.set(is_dark);
            if is_dark {
                win_c.remove_css_class("light-mode");
                btn_c.add_css_class("cc-glass-circle-active");
            } else {
                win_c.add_css_class("light-mode");
                btn_c.remove_css_class("cc-glass-circle-active");
            }
            btn_c.queue_draw();
        })
    };
    {
        let sync_t = sync_theme_fn.clone();
        let em = edit_mode.clone();
        dark_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            let target_dark = !malus_de_common::config::is_dark_mode_active();
            apply_system_appearance_mode(target_dark);
            sync_t(target_dark);
            crate::ui::status_tray::refresh_tray_visibility();
        });
    }

    // 8. Escritorio y Finder (clic: Mostrar escritorio; clic derecho: Branches)
    {
        let em = edit_mode.clone();
        let tgl_c = toggle_btn.clone();
        desktop_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            tgl_c.set_active(false);
            let _ = IpcClient::send_command(IpcMessage::ToggleShowDesktop);
        });

        let rclick = GestureClick::new();
        rclick.set_button(3);
        let em_r = edit_mode.clone();
        let tgl_r = toggle_btn.clone();
        rclick.connect_pressed(move |_, _, _, _| {
            if em_r.get() {
                return;
            }
            tgl_r.set_active(false);
            let mut cmd = Command::new("malus-de-branches");
            malus_de_common::config::set_cursor_environment(&mut cmd);
            let _ = cmd.spawn();
        });
        desktop_btn.add_controller(rclick);
    }

    // 8b. Portapapeles (clic: subvista con lo último copiado; subtítulo: el último elemento)
    {
        let open_s = open_subview.clone();
        let rf = refresh_clipboard_subview.clone();
        let em = edit_mode.clone();
        clipboard_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("clipboard", ControlWidgetKind::Clipboard);
        });

        let refresh = {
            let sub = clipboard_sub.clone();
            move || {
                let text = crate::ui::clipboard_tray::latest_preview()
                    .unwrap_or_else(|| t("clipboard.cc_subtitle_empty").to_string());
                sub.set_label(&text);
            }
        };
        refresh();
        // El gestor reescribe el historial en cada cambio: vigilarlo mantiene el subtítulo al día.
        if let Some(path) = malus_de_common::clipboard::history_path() {
            let file = gtk4::gio::File::for_path(path);
            if let Ok(monitor) =
                file.monitor_file(gtk4::gio::FileMonitorFlags::WATCH_MOVES, gtk4::gio::Cancellable::NONE)
            {
                monitor.connect_changed(move |_, _, _, _| refresh());
                clipboard_btn.connect_destroy(move |_| {
                    let _ = &monitor;
                });
            }
        }
    }

    // 9. No molestar / Enfoque (clic abre selector de perfiles; clic derecho alterna rápido No molestar)
    {
        let open_s = open_subview.clone();
        let rf = refresh_focus_subview.clone();
        let em = edit_mode.clone();
        focus_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("focus", ControlWidgetKind::Focus);
        });
    }
    {
        let uf = update_focus_ui.clone();
        let em = edit_mode.clone();
        let rclick = GestureClick::new();
        rclick.set_button(3);
        rclick.connect_released(move |_, _, _, _| {
            if em.get() {
                return;
            }
            set_focus_active(!is_focus_active());
            uf();
            crate::ui::status_tray::refresh_tray_visibility();
        });
        focus_btn.add_controller(rclick);
    }

    // 10. Pantalla (slider de brillo)
    {
        let upd_b = is_updating_brightness.clone();
        let pct_b = disp_pct.clone();
        let ico_b = disp_icon.clone();
        brightness_scale.connect_value_changed(move |scale| {
            if *upd_b.borrow() {
                return;
            }
            let val = scale.value();
            pct_b.set_label(&format!("{}%", val.round() as i32));
            if val < 35.0 {
                ico_b.set_icon_name(Some("display-brightness-low-symbolic"));
            } else if val < 70.0 {
                ico_b.set_icon_name(Some("display-brightness-medium-symbolic"));
            } else {
                ico_b.set_icon_name(Some("display-brightness-symbolic"));
            }
            BrightnessService::set_brightness(val);
        });
    }

    // 11. Sonido (slider de volumen + silenciar + botón de salida)
    {
        let open_s = open_subview.clone();
        let rf = refresh_sound_subview.clone();
        let em = edit_mode.clone();
        sound_output_btn.connect_clicked(move |_| {
            if em.get() {
                return;
            }
            rf();
            open_s("sound", ControlWidgetKind::Sound);
        });

        let v_sc = volume_scale.clone();
        let v_pc = sound_pct.clone();
        let v_ic = vol_icon.clone();
        let v_li = vol_icon_low.clone();
        let v_lk = is_updating_volume.clone();
        let em_m = edit_mode.clone();
        vol_mute_btn.connect_clicked(move |_| {
            if em_m.get() {
                return;
            }
            AudioService::toggle_mute();
            let sc = v_sc.clone();
            let pc = v_pc.clone();
            let ic = v_ic.clone();
            let li = v_li.clone();
            let lk = v_lk.clone();
            glib::MainContext::default().spawn_local(async move {
                let (vol, muted) = AudioService::get_volume().await;
                *lk.borrow_mut() = true;
                sc.set_value(if muted { 0.0 } else { vol });
                pc.set_label(&format!("{}%", if muted { 0 } else { vol.round() as i32 }));
                let icon_name = if muted || vol < 1.0 {
                    "audio-volume-muted-symbolic"
                } else if vol < 40.0 {
                    "audio-volume-low-symbolic"
                } else if vol < 75.0 {
                    "audio-volume-medium-symbolic"
                } else {
                    "audio-volume-high-symbolic"
                };
                ic.set_icon_name(Some(icon_name));
                li.set_icon_name(Some(if muted || vol < 1.0 {
                    "audio-volume-muted-symbolic"
                } else {
                    "audio-volume-low-symbolic"
                }));
                *lk.borrow_mut() = false;
                crate::ui::status_tray::refresh_volume_tray();
            });
        });

        let upd_v = is_updating_volume.clone();
        let pct_v = sound_pct.clone();
        let ico_v = vol_icon.clone();
        let low_v = vol_icon_low.clone();
        let last_fb = Rc::new(RefCell::new(
            std::time::Instant::now() - std::time::Duration::from_secs(1),
        ));
        volume_scale.connect_value_changed(move |scale| {
            if *upd_v.borrow() {
                return;
            }
            let val = scale.value();
            pct_v.set_label(&format!("{}%", val.round() as i32));
            if val < 1.0 {
                ico_v.set_icon_name(Some("audio-volume-muted-symbolic"));
                low_v.set_icon_name(Some("audio-volume-muted-symbolic"));
            } else if val < 40.0 {
                ico_v.set_icon_name(Some("audio-volume-low-symbolic"));
                low_v.set_icon_name(Some("audio-volume-low-symbolic"));
            } else if val < 75.0 {
                ico_v.set_icon_name(Some("audio-volume-medium-symbolic"));
                low_v.set_icon_name(Some("audio-volume-low-symbolic"));
            } else {
                ico_v.set_icon_name(Some("audio-volume-high-symbolic"));
                low_v.set_icon_name(Some("audio-volume-low-symbolic"));
            }
            AudioService::set_volume(val);
            let now = std::time::Instant::now();
            if now.duration_since(*last_fb.borrow()) >= std::time::Duration::from_millis(180) {
                *last_fb.borrow_mut() = now;
                AudioService::play_volume_feedback_if_enabled();
            }
        });
    }

    // Botón "Editar controles"
    {
        let set_ed = set_edit_mode.clone();
        edit_controls_btn.connect_clicked(move |_| {
            set_ed(true);
        });
    }

    // Tecla Escape: salir de subvista -> salir de modo edición -> cerrar Centro de Control
    {
        let key_ctrl = EventControllerKey::new();
        let st_k = stack.clone();
        let close_k = close_subview.clone();
        let em_k = edit_mode.clone();
        let set_ed_k = set_edit_mode.clone();
        let tgl_k = toggle_btn.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if st_k.visible_child_name().as_deref() != Some("main") {
                    close_k();
                } else if em_k.get() {
                    set_ed_k(false);
                } else {
                    tgl_k.set_active(false);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        cc_window.add_controller(key_ctrl);
    }

    // Actualizar regiones GPU al cambiar de página o al ocultarse
    {
        let sg = sync_glass.clone();
        stack.connect_visible_child_name_notify(move |_| {
            sg();
        });
    }
    {
        let tgl_h = toggle_btn.clone();
        let last_h = last_sent_glass;
        let cancel_h = cancel_morph.clone();
        cc_window.connect_hide(move |_| {
            cancel_h();
            if tgl_h.is_active() {
                tgl_h.set_active(false);
            }
            *last_h.borrow_mut() = Some(Vec::new());
            let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions {
                regions: Vec::new(),
            });
        });
    }

    // Refresco completo al abrir el Centro de Control
    let refresh_all: Rc<dyn Fn()> = {
        let st_r = stack.clone();
        let cancel_r = cancel_morph.clone();
        let rb_r = rebuild_grid.clone();
        let sync_t = sync_theme_fn.clone();
        let uf_r = update_focus_ui.clone();
        let rm_r = refresh_media.clone();
        let rd_r = refresh_displays_subview.clone();
        let wb = wifi_power_btn.clone();
        let wi = wifi_icon.clone();
        let ws = wifi_sub.clone();
        let bb = bt_power_btn.clone();
        let bi = bt_icon.clone();
        let bs = bt_sub.clone();
        let ab = airdrop_power_btn.clone();
        let ai = airdrop_icon.clone();
        let asub = airdrop_sub.clone();
        let vs = volume_scale.clone();
        let vp = sound_pct.clone();
        let vi = vol_icon.clone();
        let vl = is_updating_volume.clone();
        let brs = brightness_scale.clone();
        let brp = disp_pct.clone();
        let bri = disp_icon.clone();
        let brl = is_updating_brightness.clone();

        Rc::new(move || {
            cancel_r();
            st_r.set_visible_child_name("main");
            rb_r();
            sync_t(malus_de_common::config::is_dark_mode_active());
            uf_r();
            rm_r();
            rd_r();

            let wb_i = wb.clone();
            let wi_i = wi.clone();
            let ws_i = ws.clone();
            let bb_i = bb.clone();
            let bi_i = bi.clone();
            let bs_i = bs.clone();
            let ab_i = ab.clone();
            let ai_i = ai.clone();
            let asub_i = asub.clone();
            let vs_i = vs.clone();
            let vp_i = vp.clone();
            let vi_i = vi.clone();
            let vl_i = vl.clone();
            let brs_i = brs.clone();
            let brp_i = brp.clone();
            let bri_i = bri.clone();
            let brl_i = brl.clone();

            glib::MainContext::default().spawn_local(async move {
                update_wifi_ui_async(&wb_i, &wi_i, &ws_i).await;
                update_bluetooth_ui_async(&bb_i, &bi_i, &bs_i).await;
                let mode = get_airdrop_mode_dbus().await;
                update_airdrop_ui_mode(&ab_i, &ai_i, &asub_i, &mode);
                refresh_volume_ui_async(&vs_i, &vp_i, &vi_i, &vl_i).await;
                refresh_brightness_ui_async(&brs_i, &brp_i, &bri_i, &brl_i).await;
            });
        })
    };

    // Construcción inicial del Grid y estado
    rebuild_grid();
    (sync_theme_fn)(malus_de_common::config::is_dark_mode_active());
    update_focus_ui();

    CC_RUNTIME.with(|cell| {
        *cell.borrow_mut() = Some(ControlCenterRuntime {
            window: cc_window,
            toggle_btn: toggle_btn.clone(),
            edit_mode,
            is_dragging,
            editor: editor_handle,
            sync_glass,
            rebuild_grid,
            refresh_all,
            set_tiling_state,
            sync_theme_fn,
            set_edit_mode_fn: set_edit_mode,
            is_open: false,
            anim_start: None,
            anim_from: CcReveal::HIDDEN,
            reveal: CcReveal::HIDDEN,
        });
    });
}

// ==========================================
// Constructores de Controles Tahoe Liquid Glass
// ==========================================

fn is_focus_active() -> bool {
    let focus_cfg = malus_de_common::config::FocusConfig::load();
    if focus_cfg.is_active_now() {
        return true;
    }
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.notifications", "show-banners"])
        .output();
    if let Ok(out) = output {
        let text = String::from_utf8_lossy(&out.stdout).trim().to_lowercase();
        text == "false"
    } else {
        false
    }
}

fn set_focus_mode_active(mode_id: Option<&str>) {
    let mut focus_cfg = malus_de_common::config::FocusConfig::load();
    focus_cfg.active_focus_id = mode_id.map(str::to_string);
    let _ = focus_cfg.save();

    let active = focus_cfg.is_active_now();
    let val = if active { "false" } else { "true" };
    let _ = Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.notifications",
            "show-banners",
            val,
        ])
        .spawn();
}

fn set_focus_active(active: bool) {
    set_focus_mode_active(if active { Some("do-not-disturb") } else { None });
}

/// Píldora 2×1 de conectividad (Wi-Fi, Bluetooth, AirDrop) con círculo blanco de icono + título + subtítulo.
fn create_tahoe_connectivity_pill(
    icon_name: &str,
    title: &str,
    subtitle: &str,
    wrap_subtitle: bool,
) -> (GtkBox, Button, Button, Image, Label) {
    let pill = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-glass-pill"])
        .spacing(8)
        .width_request(CC_PILL_WIDTH)
        .height_request(CC_CELL_SIZE)
        .valign(Align::Fill)
        .halign(Align::Fill)
        .build();

    let power_btn = Button::builder()
        .css_classes(["cc-tahoe-icon-circle"])
        .has_frame(false)
        .width_request(38)
        .height_request(38)
        .valign(Align::Center)
        .halign(Align::Start)
        .tooltip_text(title)
        .build();

    let icon = Image::builder()
        .icon_name(icon_name)
        .pixel_size(17)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    power_btn.set_child(Some(&icon));

    let nav_btn = Button::builder()
        .css_classes(["cc-tile-nav-btn"])
        .has_frame(false)
        .hexpand(true)
        .valign(Align::Fill)
        .build();

    let text_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Center)
        .hexpand(true)
        .spacing(1)
        .build();

    let title_lbl = Label::builder()
        .label(title)
        .css_classes(["cc-glass-title"])
        .xalign(0.0)
        .width_chars(4)
        .max_width_chars(8)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();

    let sub_lbl = Label::builder()
        .label(subtitle)
        .css_classes(["cc-glass-subtitle"])
        .xalign(0.0)
        .wrap(wrap_subtitle)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(2)
        .width_chars(4)
        .max_width_chars(9)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();

    text_box.append(&title_lbl);
    text_box.append(&sub_lbl);
    nav_btn.set_child(Some(&text_box));

    pill.append(&power_btn);
    pill.append(&nav_btn);

    (pill, power_btn, nav_btn, icon, sub_lbl)
}

/// Control circular 1×1 con glifo simbólico uniforme del sistema (`20px` de `*/symbolic/`).
fn create_tahoe_circle_control(icon_name: &str, tooltip: &str) -> (Button, Image, Rc<Cell<bool>>) {
    let btn = Button::builder()
        .css_classes(["cc-glass-circle"])
        .has_frame(false)
        .focus_on_click(false)
        .width_request(CC_CELL_SIZE)
        .height_request(CC_CELL_SIZE)
        .halign(Align::Fill)
        .valign(Align::Fill)
        .tooltip_text(tooltip)
        .build();

    let icon = Image::builder()
        .icon_name(icon_name)
        .pixel_size(26)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    btn.set_child(Some(&icon));
    apply_capsule_glass_fill_button(&btn, 0, 0);

    (btn, icon, Rc::new(Cell::new(false)))
}

/// Tarjeta 2×1 del Portapapeles: icono, título y el último elemento copiado.
fn create_tahoe_clipboard_pill() -> (Button, GtkBox, Label) {
    let btn = Button::builder()
        .css_classes(["cc-glass-pill", "cc-glass-focus-pill"])
        .has_frame(false)
        .focus_on_click(false)
        .width_request(CC_PILL_WIDTH)
        .height_request(CC_CELL_SIZE)
        .valign(Align::Fill)
        .halign(Align::Fill)
        .build();
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .valign(Align::Center)
        .hexpand(true)
        .build();
    let icon_circle = GtkBox::builder()
        .css_classes(["cc-tahoe-icon-circle"])
        .width_request(38)
        .height_request(38)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    icon_circle.append(
        &Image::builder()
            .icon_name("edit-paste-symbolic")
            .pixel_size(17)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(true)
            .build(),
    );
    let text_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Center)
        .hexpand(true)
        .spacing(1)
        .build();
    text_box.append(
        &Label::builder()
            .label(t("config_ui.widget_clipboard"))
            .css_classes(["cc-glass-title"])
            .xalign(0.0)
            .width_chars(4)
            .max_width_chars(9)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build(),
    );
    let sub = Label::builder()
        .css_classes(["cc-glass-subtitle"])
        .xalign(0.0)
        .width_chars(4)
        .max_width_chars(9)
        .single_line_mode(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    text_box.append(&sub);
    row.append(&icon_circle);
    row.append(&text_box);
    btn.set_child(Some(&row));
    apply_capsule_glass_fill_button(&btn, 7, 10);
    (btn, row, sub)
}

/// Tarjeta squircle 2×1 de No molestar / Enfoque con glifo simbólico uniforme (`17px`).
fn create_tahoe_focus_pill() -> (Button, GtkBox, GtkBox, Image, Label, Label) {
    let btn = Button::builder()
        .css_classes(["cc-glass-pill", "cc-glass-focus-pill"])
        .has_frame(false)
        .focus_on_click(false)
        .width_request(CC_PILL_WIDTH)
        .height_request(CC_CELL_SIZE)
        .valign(Align::Fill)
        .halign(Align::Fill)
        .tooltip_text(t("control_center.focus_tooltip"))
        .build();

    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(7)
        .halign(Align::Fill)
        .valign(Align::Center)
        .hexpand(true)
        .build();

    let icon_circle = GtkBox::builder()
        .css_classes(["cc-tahoe-icon-circle", "cc-focus-circle"])
        .width_request(38)
        .height_request(38)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();

    let icon = Image::builder()
        .icon_name("weather-clear-night-symbolic")
        .pixel_size(17)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .vexpand(true)
        .build();
    icon_circle.append(&icon);

    let text_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .valign(Align::Center)
        .hexpand(true)
        .spacing(1)
        .build();

    let title_lbl = Label::builder()
        .label(t("control_center.focus_title"))
        .css_classes(["cc-glass-title"])
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(2)
        .width_chars(4)
        .max_width_chars(7)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();

    let sub_lbl = Label::builder()
        .label(t("control_center.off"))
        .css_classes(["cc-glass-subtitle"])
        .xalign(0.0)
        .width_chars(4)
        .max_width_chars(8)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();

    text_box.append(&title_lbl);
    text_box.append(&sub_lbl);

    let chevron = Image::builder()
        .icon_name("go-next-symbolic")
        .pixel_size(11)
        .css_classes(["cc-focus-chevron"])
        .valign(Align::Center)
        .build();

    row.append(&icon_circle);
    row.append(&text_box);
    row.append(&chevron);
    btn.set_child(Some(&row));
    apply_capsule_glass_fill_button(&btn, 7, 10);

    (btn, row, icon_circle, icon, title_lbl, sub_lbl)
}

/// Subvista «Portapapeles»: fijados y copiados recientemente (clic: vuelve a copiarlo) y,
/// al final, el botón que abre la ventana completa.
fn create_clipboard_subview(on_back: Rc<dyn Fn()>, popover: &Window) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();
    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    back_btn.set_child(Some(&Image::from_icon_name("go-previous-symbolic")));
    back_btn.connect_clicked(move |_| on_back());
    header.append(&back_btn);
    header.append(
        &Label::builder()
            .label(t("config_ui.widget_clipboard"))
            .css_classes(["cc-subview-title"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    view_box.append(&header);

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(320)
        .propagate_natural_height(true)
        .vexpand(false)
        .build();
    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&content_box));
    view_box.append(&scrolled);

    view_box.append(&Separator::new(Orientation::Horizontal));
    let open_btn = Button::builder()
        .css_classes(["cc-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    open_btn.set_child(Some(
        &Label::builder()
            .label(t("clipboard.tray_open"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&open_btn, false, false, 4, 8);
    {
        let pop_c = popover.clone();
        open_btn.connect_clicked(move |_| {
            pop_c.set_visible(false);
            crate::ui::clipboard_tray::open_clipboard_window();
        });
    }
    view_box.append(&open_btn);

    let refresh: Rc<dyn Fn()> = {
        let pop_c = popover.clone();
        Rc::new(move || {
            while let Some(child) = content_box.first_child() {
                content_box.remove(&child);
            }
            let pop_r = pop_c.clone();
            crate::ui::clipboard_tray::append_history_sections(
                &content_box,
                Rc::new(move || pop_r.set_visible(false)),
            );
        })
    };
    (view_box, refresh)
}

fn create_focus_subview(
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    update_focus_ui: &Rc<dyn Fn()>,
) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    back_btn.set_child(Some(&Image::from_icon_name("go-previous-symbolic")));
    {
        back_btn.connect_clicked(move |_| {
            on_back();
        });
    }

    let title_lbl = Label::builder()
        .label(t("control_center.focus_title"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    header.append(&back_btn);
    header.append(&title_lbl);
    view_box.append(&header);

    let modes_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .build();
    view_box.append(&modes_box);

    view_box.append(&Separator::new(Orientation::Horizontal));

    let settings_btn = Button::builder()
        .label(t("control_center.focus_settings"))
        .css_classes(["cc-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .build();
    {
        let pop_c = popover.clone();
        settings_btn.connect_clicked(move |_| {
            pop_c.set_visible(false);
            let mut cmd = Command::new("malus-de-settings");
            cmd.args(["--panel", "focus"]);
            malus_de_common::config::set_cursor_environment(&mut cmd);
            let _ = cmd.spawn();
        });
    }
    view_box.append(&settings_btn);

    let refresh_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh: Rc<dyn Fn()> = {
        let mb = modes_box;
        let uf = update_focus_ui.clone();
        let slot_c = refresh_slot.clone();
        Rc::new(move || {
            while let Some(child) = mb.first_child() {
                mb.remove(&child);
            }
            let focus_cfg = malus_de_common::config::FocusConfig::load();
            let active_id = focus_cfg.active_mode_now().map(|m| m.id.clone());

            for mode in focus_cfg.modes {
                let is_active = active_id.as_deref() == Some(mode.id.as_str());
                let subtitle = if is_active {
                    t("control_center.focus_active_sub").to_string()
                } else if mode.schedule.enabled {
                    tf(
                        "control_center.focus_schedule_sub",
                        &[("schedule", &mode.schedule.summary_label())],
                    )
                } else if mode.allow_urgent {
                    t("control_center.focus_urgent_sub").to_string()
                } else {
                    t("control_center.focus_silence_all_sub").to_string()
                };

                let row_btn = Button::builder()
                    .css_classes(if is_active {
                        vec!["cc-list-row", "cc-list-row-active"]
                    } else {
                        vec!["cc-list-row"]
                    })
                    .has_frame(false)
                    .halign(Align::Fill)
                    .build();

                let hbox = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(10)
                    .build();
                let ico = Image::builder()
                    .icon_name(&mode.icon)
                    .pixel_size(18)
                    .valign(Align::Center)
                    .build();
                let tcol = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(1)
                    .hexpand(true)
                    .build();
                tcol.append(
                    &Label::builder()
                        .label(mode.display_name())
                        .css_classes(["cc-item-title"])
                        .xalign(0.0)
                        .build(),
                );
                tcol.append(
                    &Label::builder()
                        .label(&subtitle)
                        .css_classes(["cc-item-subtitle"])
                        .xalign(0.0)
                        .build(),
                );
                hbox.append(&ico);
                hbox.append(&tcol);

                if is_active {
                    hbox.append(
                        &Image::builder()
                            .icon_name("object-select-symbolic")
                            .pixel_size(15)
                            .valign(Align::Center)
                            .build(),
                    );
                }

                row_btn.set_child(Some(&hbox));
                let mode_id = mode.id.clone();
                let uf_c = uf.clone();
                let slot_click = slot_c.clone();
                row_btn.connect_clicked(move |_| {
                    if is_active {
                        set_focus_mode_active(None);
                    } else {
                        set_focus_mode_active(Some(&mode_id));
                    }
                    uf_c();
                    crate::ui::status_tray::refresh_tray_visibility();
                    if let Some(ref rf) = *slot_click.borrow() {
                        rf();
                    }
                });
                mb.append(&row_btn);
            }
        })
    };
    *refresh_slot.borrow_mut() = Some(refresh.clone());

    (view_box, refresh)
}

/// Tarjeta 2×2 de Ahora suena (MPRIS D-Bus) estilo macOS Tahoe.
fn create_tahoe_now_playing_card() -> (GtkBox, Rc<dyn Fn()>) {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-glass-media-card"])
        .width_request(CC_PILL_WIDTH)
        .height_request(CC_PILL_WIDTH)
        .spacing(4)
        .build();

    let art_box = GtkBox::builder()
        .css_classes(["cc-glass-media-art"])
        .width_request(40)
        .height_request(40)
        .halign(Align::Start)
        .valign(Align::Start)
        .build();
    let art_icon = Image::builder()
        .icon_name("audio-x-generic-symbolic")
        .pixel_size(19)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .vexpand(true)
        .build();
    art_box.append(&art_icon);
    // Portada del álbum: recortada en cuadrado y fija a 40×40 (un `Picture` pediría el tamaño
    // de la imagen y ensancharía la tarjeta), con las esquinas redondeadas del cuadro.
    let art_pic = Image::builder()
        .pixel_size(40)
        .halign(Align::Center)
        .valign(Align::Center)
        .visible(false)
        .build();
    art_box.append(&art_pic);
    art_box.set_overflow(gtk4::Overflow::Hidden);
    card.append(&art_box);

    let info_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .valign(Align::Center)
        .vexpand(true)
        .build();

    let title_lbl = Label::builder()
        .label(t("control_center.not_playing"))
        .css_classes(["cc-glass-media-title"])
        .xalign(0.0)
        .width_chars(6)
        .max_width_chars(13)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();

    let artist_lbl = Label::builder()
        .label("")
        .css_classes(["cc-glass-subtitle"])
        .xalign(0.0)
        .width_chars(6)
        .max_width_chars(13)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .visible(false)
        .build();

    info_box.append(&title_lbl);
    info_box.append(&artist_lbl);
    card.append(&info_box);

    let controls_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(Align::Fill)
        .valign(Align::End)
        .homogeneous(true)
        .spacing(2)
        .build();

    let prev_btn = Button::builder()
        .css_classes(["cc-glass-media-btn"])
        .has_frame(false)
        .focus_on_click(false)
        .tooltip_text(t("control_center.prev_track"))
        .build();
    let prev_ico = Image::from_icon_name("media-skip-backward-symbolic");
    prev_ico.set_pixel_size(24);
    prev_btn.set_child(Some(&prev_ico));

    let play_btn = Button::builder()
        .css_classes(["cc-glass-media-btn", "cc-glass-media-play"])
        .has_frame(false)
        .focus_on_click(false)
        .tooltip_text(t("control_center.play_pause"))
        .build();
    let play_icon = Image::from_icon_name("media-playback-start-symbolic");
    play_icon.set_pixel_size(28);
    play_btn.set_child(Some(&play_icon));

    let next_btn = Button::builder()
        .css_classes(["cc-glass-media-btn"])
        .has_frame(false)
        .focus_on_click(false)
        .tooltip_text(t("control_center.next_track"))
        .build();
    let next_ico = Image::from_icon_name("media-skip-forward-symbolic");
    next_ico.set_pixel_size(24);
    next_btn.set_child(Some(&next_ico));

    controls_box.append(&prev_btn);
    controls_box.append(&play_btn);
    controls_box.append(&next_btn);
    card.append(&controls_box);

    let current_bus = Rc::new(RefCell::new(String::new()));
    // Portada mostrada ahora (URL + título: algunos reproductores reutilizan la misma URL).
    let shown_art: Rc<RefCell<Option<(String, String)>>> = Rc::new(RefCell::new(None));
    let art_gen = Rc::new(Cell::new(0u64));
    let set_art: Rc<dyn Fn(Option<(String, String)>)> = {
        let pic = art_pic.clone();
        let icon = art_icon.clone();
        let shown = shown_art.clone();
        let gen = art_gen.clone();
        Rc::new(move |art: Option<(String, String)>| {
            if *shown.borrow() == art {
                return;
            }
            *shown.borrow_mut() = art.clone();
            let my_gen = gen.get().wrapping_add(1);
            gen.set(my_gen);
            let Some((url, _)) = art else {
                pic.set_paintable(gdk::Paintable::NONE);
                pic.set_visible(false);
                icon.set_visible(true);
                return;
            };
            let (pic, icon, gen) = (pic.clone(), icon.clone(), gen.clone());
            glib::MainContext::default().spawn_local(async move {
                let file = gtk4::gio::File::for_uri(&url);
                let texture = match file.load_contents_future().await {
                    Ok((bytes, _)) => square_cover_texture(&bytes, 80),
                    Err(_) => None,
                };
                if gen.get() != my_gen {
                    return;
                }
                pic.set_paintable(texture.as_ref());
                pic.set_visible(texture.is_some());
                icon.set_visible(texture.is_none());
            });
        })
    };
    let t_c = title_lbl.clone();
    let a_c = artist_lbl.clone();
    let pi_c = play_icon.clone();
    let bus_c = current_bus.clone();

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let t_lbl_ref = t_c.clone();
        let a = a_c.clone();
        let pi = pi_c.clone();
        let bus = bus_c.clone();
        let set_art = set_art.clone();

        glib::MainContext::default().spawn_local(async move {
            if let Some(media) = MprisService::get_current_media().await {
                *bus.borrow_mut() = media.player_bus.clone();
                set_art(media.art_url.clone().map(|u| (u, media.title.clone())));
                t_lbl_ref.set_label(&media.title);
                if media.artist.trim().is_empty() {
                    a.set_visible(false);
                } else {
                    a.set_label(&media.artist);
                    a.set_visible(true);
                }
                if media.is_playing {
                    pi.set_icon_name(Some("media-playback-pause-symbolic"));
                } else {
                    pi.set_icon_name(Some("media-playback-start-symbolic"));
                }
            } else {
                *bus.borrow_mut() = String::new();
                set_art(None);
                t_lbl_ref.set_label(t("control_center.not_playing"));
                a.set_label("");
                a.set_visible(false);
                pi.set_icon_name(Some("media-playback-start-symbolic"));
            }
        });
    });

    for (btn, action) in [(&prev_btn, 0u8), (&play_btn, 1u8), (&next_btn, 2u8)] {
        let bus_h = current_bus.clone();
        let rf_h = refresh.clone();
        btn.connect_clicked(move |_| {
            let bus = bus_h.borrow().clone();
            if bus.is_empty() {
                return;
            }
            let r = rf_h.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = match action {
                    0 => MprisService::previous(&bus).await,
                    1 => MprisService::play_pause(&bus).await,
                    _ => MprisService::next(&bus).await,
                };
                glib::timeout_future(std::time::Duration::from_millis(150)).await;
                r();
            });
        });
    }

    refresh();
    // Seguir al reproductor en vivo: al empezar a sonar algo (o pausarlo, o cambiar de
    // canción) la tarjeta se actualiza sin tener que volver a abrir el Centro de Control.
    {
        let card_w = card.downgrade();
        let rf = refresh.clone();
        MprisService::watch_changes(move || {
            if card_w.upgrade().is_some() {
                rf();
            }
        });
    }
    (card, refresh)
}

/// Recorta la imagen al cuadrado central y la escala a `side`×`side` píxeles (el doble del
/// cuadro de la portada, para que se vea nítida con escala 2×).
fn square_cover_texture(bytes: &[u8], side: i32) -> Option<gdk::Texture> {
    use gtk4::gdk_pixbuf::{InterpType, PixbufLoader};
    let loader = PixbufLoader::new();
    loader.write(bytes).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let crop = w.min(h);
    if crop <= 0 {
        return None;
    }
    let square = pixbuf.new_subpixbuf((w - crop) / 2, (h - crop) / 2, crop, crop);
    let scaled = square.scale_simple(side, side, InterpType::Bilinear)?;
    #[allow(deprecated)]
    let texture = gdk::Texture::for_pixbuf(&scaled);
    Some(texture)
}

/// Píldora 4×1 de Pantalla (brillo) estilo macOS Tahoe.
fn create_tahoe_display_slider_pill(
    cfg: &malus_de_common::config::DisplaysConfig,
) -> (GtkBox, GtkBox, Scale, Label, Image) {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-glass-slider-pill"])
        .width_request(CC_FULL_WIDTH)
        .height_request(CC_CELL_SIZE)
        .spacing(3)
        .valign(Align::Center)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();

    let title = Label::builder()
        .label(t("control_center.display_title"))
        .css_classes(["cc-glass-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let pct = Label::builder()
        .label(&format!("{}%", cfg.brightness.round() as i32))
        .css_classes(["cc-glass-subtitle"])
        .visible(false)
        .build();

    header.append(&title);
    header.append(&pct);

    let slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Center)
        .build();

    let low_ico = Image::from_icon_name("display-brightness-low-symbolic");
    low_ico.set_pixel_size(15);
    low_ico.add_css_class("cc-glass-slider-icon");

    let scale = Scale::with_range(Orientation::Horizontal, 5.0, 100.0, 1.0);
    disable_scale_scroll(&scale);
    scale.set_value(cfg.brightness.clamp(5.0, 100.0));
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.add_css_class("cc-tahoe-slider");

    let high_ico = Image::from_icon_name("display-brightness-symbolic");
    high_ico.set_pixel_size(18);
    high_ico.add_css_class("cc-glass-slider-icon");

    slider_row.append(&low_ico);
    slider_row.append(&scale);
    slider_row.append(&high_ico);

    card.append(&header);
    card.append(&slider_row);

    (card, header, scale, pct, high_ico)
}

/// Píldora 4×1 de Sonido (volumen + salida de audio) estilo macOS Tahoe.
#[allow(clippy::type_complexity)]
fn create_tahoe_sound_slider_pill() -> (
    GtkBox,
    GtkBox,
    Scale,
    Label,
    Image,
    Image,
    Button,
    Button,
) {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-glass-slider-pill"])
        .width_request(CC_FULL_WIDTH)
        .height_request(CC_CELL_SIZE)
        .spacing(3)
        .valign(Align::Center)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();

    let title = Label::builder()
        .label(t("control_center.sound_title"))
        .css_classes(["cc-glass-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let pct = Label::builder()
        .label("75%")
        .css_classes(["cc-glass-subtitle"])
        .visible(false)
        .build();

    header.append(&title);
    header.append(&pct);

    let slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();

    let mute_btn = Button::builder()
        .css_classes(["cc-glass-inline-icon-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("control_center.sound_mute_tooltip"))
        .build();
    let low_ico = Image::from_icon_name("audio-volume-low-symbolic");
    low_ico.set_pixel_size(16);
    low_ico.add_css_class("cc-glass-slider-icon");
    mute_btn.set_child(Some(&low_ico));

    let scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    disable_scale_scroll(&scale);
    scale.set_value(75.0);
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.add_css_class("cc-tahoe-slider");

    let high_ico = Image::from_icon_name("audio-volume-high-symbolic");
    high_ico.set_pixel_size(18);
    high_ico.add_css_class("cc-glass-slider-icon");

    let output_btn = Button::builder()
        .css_classes(["cc-glass-sound-output-btn"])
        .has_frame(false)
        .width_request(30)
        .height_request(30)
        .valign(Align::Center)
        .tooltip_text(t("control_center.sound_outputs_tooltip"))
        .build();
    let out_ico = Image::from_icon_name("audio-card-symbolic");
    out_ico.set_pixel_size(15);
    output_btn.set_child(Some(&out_ico));

    slider_row.append(&mute_btn);
    slider_row.append(&scale);
    slider_row.append(&high_ico);
    slider_row.append(&output_btn);

    card.append(&header);
    card.append(&slider_row);

    (
        card, header, scale, pct, high_ico, low_ico, mute_btn, output_btn,
    )
}

// ==========================================
// Subvista AirDrop (Link D-Bus)
// ==========================================

fn create_airdrop_subview(
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    main_ad_btn: &Button,
    main_ad_icon: &Image,
    main_ad_sub: &Label,
) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    // Header: Back btn + Title
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    let back_icon = Image::from_icon_name("go-previous-symbolic");
    back_btn.set_child(Some(&back_icon));

    back_btn.connect_clicked(move |_| {
        on_back();
    });

    let title_lbl = Label::builder()
        .label(t("tray.airdrop_title"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    header.append(&back_btn);
    header.append(&title_lbl);
    view_box.append(&header);

    let desc_lbl = Label::builder()
        .label(t("tray.airdrop_desc"))
        .css_classes(["cc-airdrop-desc"])
        .wrap(true)
        .xalign(0.0)
        .build();
    view_box.append(&desc_lbl);

    let status_lbl = Label::builder()
        .label(t("tray.airdrop_checking"))
        .css_classes(["cc-item-subtitle"])
        .wrap(true)
        .xalign(0.0)
        .build();
    view_box.append(&status_lbl);

    // Opciones de visibilidad
    let (row_off, check_off) =
        create_airdrop_option_row(t("tray.airdrop_off"), t("tray.airdrop_off_sub"));
    let (row_contacts, check_contacts) =
        create_airdrop_option_row(t("tray.airdrop_contacts"), t("tray.airdrop_contacts_sub"));
    let (row_everyone, check_everyone) =
        create_airdrop_option_row(t("tray.airdrop_everyone"), t("tray.airdrop_everyone_sub"));

    view_box.append(&row_off);
    view_box.append(&row_contacts);
    view_box.append(&row_everyone);

    let peers_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .visible(false)
        .build();
    view_box.append(&peers_box);

    // Acciones reales: buscar y enviar
    let actions_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .homogeneous(true)
        .build();

    let scan_btn = Button::builder()
        .css_classes(["cc-airdrop-sim-btn"])
        .label(t("tray.airdrop_scan"))
        .has_frame(false)
        .tooltip_text(t("control_center.airdrop_scan_tooltip"))
        .build();

    let send_btn = Button::builder()
        .css_classes(["cc-airdrop-sim-btn"])
        .label(t("tray.airdrop_send"))
        .has_frame(false)
        .tooltip_text(t("control_center.airdrop_send_tooltip"))
        .build();

    actions_row.append(&scan_btn);
    actions_row.append(&send_btn);
    view_box.append(&actions_row);

    // Conmutador opcional de compatibilidad Apple AirDrop (AWDL)
    let awdl_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(4)
        .build();
    let awdl_text = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .build();
    awdl_text.append(
        &Label::builder()
            .label(t("tray.airdrop_awdl_toggle"))
            .css_classes(["cc-item-title"])
            .xalign(0.0)
            .build(),
    );
    awdl_text.append(
        &Label::builder()
            .label(t("tray.airdrop_awdl_toggle_sub"))
            .css_classes(["cc-item-subtitle"])
            .xalign(0.0)
            .wrap(true)
            .build(),
    );
    let awdl_switch = gtk4::Switch::builder()
        .valign(Align::Center)
        .active(false)
        .build();
    awdl_row.append(&awdl_text);
    awdl_row.append(&awdl_switch);
    view_box.append(&awdl_row);
    let syncing_awdl = Rc::new(Cell::new(false));

    // Footer: Separador y acceso a Descargas
    let footer_sep = Separator::new(Orientation::Horizontal);
    let downloads_btn = Button::builder()
        .css_classes(["cc-footer-btn"])
        .label(t("tray.airdrop_open_downloads"))
        .has_frame(false)
        .build();

    let pop_c = popover.clone();
    downloads_btn.connect_clicked(move |_| {
        pop_c.set_visible(false);
        let home = glib::home_dir();
        let dl_dir = if home.join("Descargas").exists() {
            home.join("Descargas")
        } else {
            home.join("Downloads")
        };
        let mut command = Command::new("malus-de-branches");
        malus_de_common::config::set_cursor_environment(&mut command);
        if command.arg(&dl_dir).spawn().is_err() {
            let _ = Command::new("xdg-open").arg(&dl_dir).spawn();
        }
    });

    view_box.append(&footer_sep);
    view_box.append(&downloads_btn);

    // Manejador de cambio de opción
    let ro_c = row_off.clone();
    let rc_c = row_contacts.clone();
    let re_c = row_everyone.clone();
    let cho_c = check_off.clone();
    let chc_c = check_contacts.clone();
    let che_c = check_everyone.clone();
    let mb_c = main_ad_btn.clone();
    let mi_c = main_ad_icon.clone();
    let ms_c = main_ad_sub.clone();

    let update_selection = Rc::new(move |mode: &str| {
        ro_c.remove_css_class("cc-list-row-active");
        rc_c.remove_css_class("cc-list-row-active");
        re_c.remove_css_class("cc-list-row-active");

        cho_c.set_visible(false);
        chc_c.set_visible(false);
        che_c.set_visible(false);

        match mode {
            "contacts" => {
                rc_c.add_css_class("cc-list-row-active");
                chc_c.set_visible(true);
            }
            "everyone" => {
                re_c.add_css_class("cc-list-row-active");
                che_c.set_visible(true);
            }
            _ => {
                ro_c.add_css_class("cc-list-row-active");
                cho_c.set_visible(true);
            }
        }
        update_airdrop_ui_mode(&mb_c, &mi_c, &ms_c, mode);
    });

    let pop_send = popover.clone();
    send_btn.connect_clicked(move |_| {
        pop_send.set_visible(false);
        pick_and_send_airdrop_file_cc("auto".to_string());
    });

    let st_scan = status_lbl.clone();
    let pb_scan = peers_box.clone();
    let pop_scan = popover.clone();
    scan_btn.connect_clicked(move |btn| {
        btn.set_sensitive(false);
        btn.set_label(t("tray.airdrop_scanning"));
        st_scan.set_label(t("tray.airdrop_searching_peers"));
        let btn_c = btn.clone();
        let st_c = st_scan.clone();
        let pb_c = pb_scan.clone();
        let pop_peer = pop_scan.clone();
        glib::MainContext::default().spawn_local(async move {
            let peers = scan_airdrop_peers_cc_dbus(6).await;
            btn_c.set_sensitive(true);
            btn_c.set_label(t("tray.airdrop_scan"));
            populate_airdrop_peers_cc(&pb_c, &peers, &pop_peer);
            if peers.is_empty() {
                st_c.set_label(t("tray.airdrop_no_peers"));
            } else {
                st_c.set_label(&tf(
                    "control_center.airdrop_peers_found",
                    &[("count", &peers.len().to_string())],
                ));
            }
        });
    });

    // Callback de refresco al navegar a la subvista
    let sel_refresh = update_selection.clone();
    let st_refresh = status_lbl.clone();
    let pb_refresh = peers_box.clone();
    let pop_refresh = popover.clone();
    let awdl_sw_ref = awdl_switch.clone();
    let sync_awdl_ref = syncing_awdl.clone();
    let refresh_closure: Rc<dyn Fn()> = Rc::new(move || {
        let sel = sel_refresh.clone();
        let st = st_refresh.clone();
        let pb = pb_refresh.clone();
        let pop_inner = pop_refresh.clone();
        let sw = awdl_sw_ref.clone();
        let sync_flag = sync_awdl_ref.clone();
        glib::MainContext::default().spawn_local(async move {
            if let Some(v) = get_airdrop_status_json_cc_dbus().await {
                let mode = v["mode"].as_str().unwrap_or("off");
                sel(mode);
                let awdl_on = v["awdl_enabled"].as_bool().unwrap_or(false);
                if sw.is_active() != awdl_on {
                    sync_flag.set(true);
                    sw.set_active(awdl_on);
                    sync_flag.set(false);
                }
                st.set_label(&format_airdrop_status_cc(&v));
                let peers: Vec<(String, String, String)> = v["peers"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .map(|item| {
                                (
                                    item["id"].as_str().unwrap_or("").to_string(),
                                    item["name"].as_str().unwrap_or("Apple").to_string(),
                                    item["address"].as_str().unwrap_or("").to_string(),
                                )
                            })
                            .filter(|(id, _, _)| !id.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                populate_airdrop_peers_cc(&pb, &peers, &pop_inner);
            } else {
                let mode = get_airdrop_mode_dbus().await;
                sel(&mode);
                st.set_label(t("tray.airdrop_dbus_unavailable"));
            }
        });
    });

    // Conectar clics en filas
    let sel_off = update_selection.clone();
    let ref_off = refresh_closure.clone();
    row_off.connect_clicked(move |_| {
        sel_off("off");
        let r = ref_off.clone();
        glib::MainContext::default().spawn_local(async move {
            set_airdrop_mode_dbus("off").await;
            r();
        });
    });

    let sel_cont = update_selection.clone();
    let ref_cont = refresh_closure.clone();
    row_contacts.connect_clicked(move |_| {
        sel_cont("contacts");
        let r = ref_cont.clone();
        glib::MainContext::default().spawn_local(async move {
            set_airdrop_mode_dbus("contacts").await;
            r();
        });
    });

    {
        let sync_awdl = syncing_awdl.clone();
        let ref_awdl = refresh_closure.clone();
        awdl_switch.connect_state_set(move |_, enabled| {
            if sync_awdl.get() {
                return glib::Propagation::Proceed;
            }
            let r = ref_awdl.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = zbus::Connection::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.malus_de.Link"),
                            "/org/malus_de/Link",
                            Some("org.malus_de.Link"),
                            "SetAwdlEnabled",
                            &(enabled,),
                        )
                        .await;
                }
                r();
            });
            glib::Propagation::Proceed
        });
    }

    let sel_every = update_selection.clone();
    let ref_every = refresh_closure.clone();
    let st_every = status_lbl.clone();
    let sw_every = awdl_switch.clone();
    row_everyone.connect_clicked(move |_| {
        sel_every("everyone");
        if sw_every.is_active() {
            st_every.set_label(t("tray.airdrop_starting_radio"));
        }
        let r = ref_every.clone();
        glib::MainContext::default().spawn_local(async move {
            set_airdrop_mode_dbus("everyone").await;
            r();
            let r_later = r.clone();
            glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
                r_later();
            });
        });
    });

    (view_box, refresh_closure)
}

fn format_airdrop_status_cc(v: &serde_json::Value) -> String {
    let radio_state = v["radio_state"].as_str().unwrap_or("off");
    let rem = v["remaining_seconds"].as_u64().unwrap_or(0);
    let station = v["station"].as_str().unwrap_or("Wi-Fi");
    let rmode = v["radio_mode"].as_str().unwrap_or("");
    let hw_ready = v["hardware_ready"].as_bool().unwrap_or(false);
    if let Some(err) = v["last_error"].as_str() {
        if !err.trim().is_empty() {
            return format!("⚠️ {}", err);
        }
    }
    match radio_state {
        "localsend_active" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            let port = v["localsend_port"].as_u64().unwrap_or(53317).to_string();
            tf(
                "tray.airdrop_status_localsend_active",
                &[("name", name), ("port", &port)],
            )
        }
        "localsend_contacts" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            tf("tray.airdrop_status_localsend_contacts", &[("name", name)])
        }
        "localsend_off" => t("tray.airdrop_status_localsend_off").to_string(),
        "starting" => tf("tray.airdrop_status_starting", &[("station", station)]),
        "active" => {
            let name = v["device_name"].as_str().unwrap_or("Malus DE");
            let time_part = if rem > 0 {
                format!(" · {}:{:02}", rem / 60, rem % 60)
            } else {
                String::new()
            };
            tf(
                "tray.airdrop_status_active",
                &[("name", name), ("time", &time_part)],
            )
        }
        "error" => t("tray.airdrop_status_error").to_string(),
        _ => {
            if hw_ready {
                if rmode == "exclusive" {
                    tf("tray.airdrop_status_ready_exclusive", &[("station", station)])
                } else {
                    tf("tray.airdrop_status_ready_shared", &[("station", station)])
                }
            } else {
                t("tray.airdrop_status_not_ready").to_string()
            }
        }
    }
}

fn populate_airdrop_peers_cc(
    peers_box: &GtkBox,
    peers: &[(String, String, String)],
    popover: &Window,
) {
    while let Some(child) = peers_box.first_child() {
        peers_box.remove(&child);
    }
    if peers.is_empty() {
        peers_box.set_visible(false);
        return;
    }
    peers_box.set_visible(true);
    let hdr = Label::builder()
        .label(t("tray.airdrop_nearby_header"))
        .css_classes(["cc-item-subtitle"])
        .xalign(0.0)
        .build();
    peers_box.append(&hdr);

    for (id, name, addr) in peers {
        let subtitle = if addr.is_empty() {
            t("tray.airdrop_send_via").to_string()
        } else if addr.starts_with("LocalSend") {
            addr.clone()
        } else {
            format!("AWDL · {}", addr)
        };
        let (row, _) = create_airdrop_option_row(&format!("💻 {}", name), &subtitle);
        let target_id = id.clone();
        let pop_c = popover.clone();
        row.connect_clicked(move |_| {
            pop_c.set_visible(false);
            pick_and_send_airdrop_file_cc(target_id.clone());
        });
        peers_box.append(&row);
    }
}

fn pick_and_send_airdrop_file_cc(target: String) {
    // Sin ventana padre: el panel se abre como ventana suelta, no como hoja.
    let request =
        malus_de_common::file_chooser::ChooserRequest::open(t("tray.airdrop_file_dialog_title"));
    malus_de_common::file_chooser::choose(None, request, move |paths| {
        if let Some(path) = paths.into_iter().next() {
            let path_str = path.to_string_lossy().into_owned();
            let target_c = target.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok(conn) = zbus::Connection::session().await {
                    let _ = conn
                        .call_method(
                            Some("org.malus_de.Link"),
                            "/org/malus_de/Link",
                            Some("org.malus_de.Link"),
                            "SendAirDropFile",
                            &(target_c, path_str),
                        )
                        .await;
                }
            });
        }
    });
}

async fn get_airdrop_status_json_cc_dbus() -> Option<serde_json::Value> {
    let conn = zbus::Connection::session().await.ok()?;
    let reply = conn
        .call_method(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            Some("org.malus_de.Link"),
            "GetAirDropStatusJson",
            &(),
        )
        .await
        .ok()?;
    let raw: String = reply.body().deserialize().ok()?;
    serde_json::from_str(&raw).ok()
}

async fn scan_airdrop_peers_cc_dbus(seconds: u32) -> Vec<(String, String, String)> {
    if let Ok(conn) = zbus::Connection::session().await {
        if let Ok(reply) = conn
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "ScanAirDropPeers",
                &(seconds,),
            )
            .await
        {
            if let Ok(peers) = reply.body().deserialize::<Vec<(String, String, String)>>() {
                return peers;
            }
        }
    }
    Vec::new()
}

fn create_airdrop_option_row(title: &str, subtitle: &str) -> (Button, Image) {
    let btn = Button::builder()
        .css_classes(["cc-list-row"])
        .has_frame(false)
        .build();

    let content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .build();

    let text_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .hexpand(true)
        .spacing(1)
        .build();

    let title_lbl = Label::builder()
        .label(title)
        .css_classes(["cc-item-title"])
        .xalign(0.0)
        .build();

    let sub_lbl = Label::builder()
        .label(subtitle)
        .css_classes(["cc-item-subtitle"])
        .xalign(0.0)
        .build();

    text_box.append(&title_lbl);
    text_box.append(&sub_lbl);

    let check_icon = Image::builder()
        .icon_name("object-select-symbolic")
        .css_classes(["cc-item-check"])
        .pixel_size(14)
        .visible(false)
        .build();

    content.append(&text_box);
    content.append(&check_icon);
    btn.set_child(Some(&content));

    (btn, check_icon)
}

async fn get_airdrop_mode_dbus() -> String {
    if let Ok(connection) = zbus::Connection::session().await {
        if let Ok(reply) = connection
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "GetAirDropMode",
                &(),
            )
            .await
        {
            if let Ok(mode) = reply.body().deserialize::<String>() {
                return mode;
            }
        }
    }
    "off".to_string()
}

async fn set_airdrop_mode_dbus(mode: &str) {
    if let Ok(connection) = zbus::Connection::session().await {
        let _ = connection
            .call_method(
                Some("org.malus_de.Link"),
                "/org/malus_de/Link",
                Some("org.malus_de.Link"),
                "SetAirDropMode",
                &(mode,),
            )
            .await;
    }
}

fn update_airdrop_ui_mode(btn: &Button, icon: &Image, sub: &Label, mode: &str) {
    match mode {
        "contacts" => {
            btn.add_css_class("cc-tile-active");
            if let Some(icon_box) = icon.parent() {
                icon_box.add_css_class("cc-icon-circle-active");
            }
            sub.set_label(t("control_center.contacts_only"));
        }
        "everyone" => {
            btn.add_css_class("cc-tile-active");
            if let Some(icon_box) = icon.parent() {
                icon_box.add_css_class("cc-icon-circle-active");
            }
            sub.set_label(t("control_center.everyone"));
        }
        _ => {
            btn.remove_css_class("cc-tile-active");
            if let Some(icon_box) = icon.parent() {
                icon_box.remove_css_class("cc-icon-circle-active");
            }
            sub.set_label(t("control_center.off"));
        }
    }
}

// ==========================================
// Subvista Wi-Fi (NetworkManager D-Bus)
// ==========================================

fn create_wifi_subview(
    stack: &Stack,
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    main_wifi_btn: &Button,
    main_wifi_icon: &Image,
    main_wifi_sub: &Label,
) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    // Header: Back btn + Title + Switch
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    let back_icon = Image::from_icon_name("go-previous-symbolic");
    back_btn.set_child(Some(&back_icon));

    back_btn.connect_clicked(move |_| {
        on_back();
    });

    let title_lbl = Label::builder()
        .label(t("tray.wifi"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let wifi_switch = Switch::builder().valign(Align::Center).build();

    header.append(&back_btn);
    header.append(&title_lbl);
    header.append(&*wifi_switch);
    view_box.append(&header);

    // Contenedor con Scroll para redes
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_height(180)
        .max_content_height(250)
        .propagate_natural_height(true)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    scrolled.set_child(Some(&content_box));
    view_box.append(&scrolled);

    // Footer: Separador y acceso a Configuración del Sistema
    let footer_sep = Separator::new(Orientation::Horizontal);
    let pref_btn = Button::builder()
        .css_classes(["cc-footer-btn"])
        .label(t("tray.wifi_settings"))
        .has_frame(false)
        .build();

    let pop_c = popover.clone();
    pref_btn.connect_clicked(move |_| {
        pop_c.set_visible(false);
        let settings_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
        let mut command = Command::new(settings_bin);
        malus_de_common::config::set_cursor_environment(&mut command);
        let _ = command.args(["--panel", "wifi"]).spawn();
    });

    view_box.append(&footer_sep);
    view_box.append(&pref_btn);

    // Switch connect state
    let is_updating_switch = Rc::new(RefCell::new(false));
    let is_upd_sw = is_updating_switch.clone();
    let m_btn = main_wifi_btn.clone();
    let m_ico = main_wifi_icon.clone();
    let m_sub = main_wifi_sub.clone();
    let cb_for_sw = content_box.clone();
    let sw_for_sw = wifi_switch.clone();
    let st_for_sw = stack.clone();
    let po_for_sw = popover.clone();

    wifi_switch.connect_state_set(move |_sw, state| {
        if *is_upd_sw.borrow() {
            return glib::Propagation::Proceed;
        }
        info!("Switch Wi-Fi cambiado a: {}", state);

        let mb_inner = m_btn.clone();
        let mi_inner = m_ico.clone();
        let ms_inner = m_sub.clone();
        let cb_inner = cb_for_sw.clone();
        let sw_inner = sw_for_sw.clone();
        let upd_inner = is_upd_sw.clone();
        let st_inner = st_for_sw.clone();
        let po_inner = po_for_sw.clone();

        glib::MainContext::default().spawn_local(async move {
            let _ = NetworkService::set_wifi_enabled(state).await;
            update_wifi_ui_async(&mb_inner, &mi_inner, &ms_inner).await;
            trigger_wifi_scan(
                &cb_inner, &sw_inner, &upd_inner, &mb_inner, &mi_inner, &ms_inner, &st_inner,
                &po_inner,
            );
        });

        glib::Propagation::Proceed
    });

    let cb_clone = content_box.clone();
    let sw_clone = wifi_switch.clone();
    let is_upd_clone = is_updating_switch.clone();
    let mb_clone = main_wifi_btn.clone();
    let mi_clone = main_wifi_icon.clone();
    let ms_clone = main_wifi_sub.clone();
    let st_clone = stack.clone();
    let po_clone = popover.clone();

    let refresh_closure: Rc<dyn Fn()> = Rc::new(move || {
        trigger_wifi_scan(
            &cb_clone,
            &sw_clone,
            &is_upd_clone,
            &mb_clone,
            &mi_clone,
            &ms_clone,
            &st_clone,
            &po_clone,
        );
    });

    (view_box, refresh_closure)
}

fn trigger_wifi_scan(
    content_box: &GtkBox,
    wifi_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    m_btn: &Button,
    m_ico: &Image,
    m_sub: &Label,
    stack: &Stack,
    popover: &Window,
) {
    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    let loading_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .halign(Align::Center)
        .valign(Align::Center)
        .margin_top(30)
        .margin_bottom(30)
        .build();

    let spinner = Spinner::builder().spinning(true).build();
    let lbl = Label::builder()
        .label(t("control_center.wifi_scanning"))
        .css_classes(["cc-empty-label"])
        .build();
    loading_box.append(&spinner);
    loading_box.append(&lbl);
    content_box.append(&loading_box);

    let cb_clone = content_box.clone();
    let sw_clone = wifi_switch.clone();
    let is_upd_clone = is_upd_sw.clone();
    let mb_clone = m_btn.clone();
    let mi_clone = m_ico.clone();
    let ms_clone = m_sub.clone();
    let st_clone = stack.clone();
    let po_clone = popover.clone();

    glib::MainContext::default().spawn_local(async move {
        let (enabled, networks) = NetworkService::scan_networks().await;

        *is_upd_clone.borrow_mut() = true;
        sw_clone.set_state(enabled);
        *is_upd_clone.borrow_mut() = false;

        update_wifi_ui_async(&mb_clone, &mi_clone, &ms_clone).await;

        populate_wifi_list(
            &cb_clone,
            enabled,
            networks,
            &sw_clone,
            &is_upd_clone,
            &mb_clone,
            &mi_clone,
            &ms_clone,
            &st_clone,
            &po_clone,
        );
    });
}

fn populate_wifi_list(
    content_box: &GtkBox,
    enabled: bool,
    networks: Vec<WifiApInfo>,
    wifi_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    m_btn: &Button,
    m_ico: &Image,
    m_sub: &Label,
    stack: &Stack,
    popover: &Window,
) {
    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    if !enabled {
        let disabled_lbl = Label::builder()
            .label(t("control_center.wifi_disabled"))
            .css_classes(["cc-empty-label"])
            .halign(Align::Center)
            .margin_top(40)
            .margin_bottom(40)
            .build();
        content_box.append(&disabled_lbl);
        return;
    }

    // Red conectada actualmente (si existe)
    if let Some(active) = networks.iter().find(|n| n.in_use) {
        let active_header = Label::builder()
            .label(t("control_center.wifi_section_current"))
            .css_classes(["cc-section-label"])
            .xalign(0.0)
            .margin_start(4)
            .margin_top(4)
            .build();
        content_box.append(&active_header);

        let active_card = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .spacing(8)
            .build();

        let sig_icon = Image::builder()
            .icon_name(get_wifi_signal_icon(active.signal))
            .pixel_size(16)
            .build();

        let ssid_lbl = Label::builder()
            .label(&active.ssid)
            .css_classes(["cc-item-title"])
            .hexpand(true)
            .halign(Align::Start)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        let check_icon = Image::builder()
            .icon_name("object-select-symbolic")
            .css_classes(["cc-item-check"])
            .pixel_size(14)
            .build();

        active_card.append(&sig_icon);
        active_card.append(&ssid_lbl);
        active_card.append(&check_icon);
        let active_wrap =
            crate::ui::system_menu::wrap_tray_squircle_active_card(&active_card, 2, 8);
        content_box.append(&active_wrap);
    }

    // Cabecera de Otras Redes con botón de refresco
    let header_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-section-header-box"])
        .spacing(6)
        .build();

    let others_lbl = Label::builder()
        .label(t("control_center.wifi_section_others"))
        .css_classes(["cc-section-label"])
        .hexpand(true)
        .xalign(0.0)
        .margin_start(4)
        .build();

    let refresh_btn = Button::builder()
        .css_classes(["cc-refresh-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.wifi_refresh_tooltip"))
        .build();
    let ref_icon = Image::from_icon_name("view-refresh-symbolic");
    refresh_btn.set_child(Some(&ref_icon));

    let cb_ref = content_box.clone();
    let sw_ref = wifi_switch.clone();
    let upd_ref = is_upd_sw.clone();
    let mb_ref = m_btn.clone();
    let mi_ref = m_ico.clone();
    let ms_ref = m_sub.clone();
    let st_ref = stack.clone();
    let po_ref = popover.clone();
    refresh_btn.connect_clicked(move |_| {
        trigger_wifi_scan(
            &cb_ref, &sw_ref, &upd_ref, &mb_ref, &mi_ref, &ms_ref, &st_ref, &po_ref,
        );
    });

    header_box.append(&others_lbl);
    header_box.append(&refresh_btn);
    content_box.append(&header_box);

    let other_networks: Vec<&WifiApInfo> = networks.iter().filter(|n| !n.in_use).collect();
    if other_networks.is_empty() {
        let empty_lbl = Label::builder()
            .label(t("tray.wifi_no_other_networks"))
            .css_classes(["cc-empty-label"])
            .halign(Align::Center)
            .build();
        content_box.append(&empty_lbl);
    } else {
        for net in other_networks {
            let row_btn = Button::builder()
                .has_frame(false)
                .halign(Align::Fill)
                .hexpand(true)
                .build();

            let row_content = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::Fill)
                .valign(Align::Center)
                .hexpand(true)
                .spacing(8)
                .build();

            let sig_icon = Image::builder()
                .icon_name(get_wifi_signal_icon(net.signal))
                .pixel_size(16)
                .build();

            let ssid_lbl = Label::builder()
                .label(&net.ssid)
                .css_classes(["cc-item-title"])
                .hexpand(true)
                .halign(Align::Start)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();

            row_content.append(&sig_icon);
            row_content.append(&ssid_lbl);

            if net.is_encrypted {
                let lock_icon = Image::builder()
                    .icon_name("channel-secure-symbolic")
                    .css_classes(["cc-item-lock"])
                    .pixel_size(12)
                    .build();
                row_content.append(&lock_icon);
            }

            row_btn.set_child(Some(&row_content));
            crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, true, 2, 8);

            let target_ssid = net.ssid.clone();
            let cb_c = content_box.clone();
            let sw_c = wifi_switch.clone();
            let upd_c = is_upd_sw.clone();
            let mb_c = m_btn.clone();
            let mi_c = m_ico.clone();
            let ms_c = m_sub.clone();
            let st_c = stack.clone();
            let po_c = popover.clone();

            row_btn.connect_clicked(move |_| {
                info!("Conectando a red Wi-Fi: {}", target_ssid);
                let target = target_ssid.clone();
                let cb_inner = cb_c.clone();
                let sw_inner = sw_c.clone();
                let upd_inner = upd_c.clone();
                let mb_inner = mb_c.clone();
                let mi_inner = mi_c.clone();
                let ms_inner = ms_c.clone();
                let st_inner = st_c.clone();
                let po_inner = po_c.clone();

                glib::MainContext::default().spawn_local(async move {
                    let _ = NetworkService::connect_to_ssid(&target).await;
                    trigger_wifi_scan(
                        &cb_inner, &sw_inner, &upd_inner, &mb_inner, &mi_inner, &ms_inner,
                        &st_inner, &po_inner,
                    );
                });
            });

            content_box.append(&row_btn);
        }
    }
}

// ==========================================
// Subvista Bluetooth (BlueZ D-Bus)
// ==========================================

fn create_bt_subview(
    stack: &Stack,
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    main_bt_btn: &Button,
    main_bt_icon: &Image,
    main_bt_sub: &Label,
) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    // Header: Back btn + Title + Switch
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    let back_icon = Image::from_icon_name("go-previous-symbolic");
    back_btn.set_child(Some(&back_icon));

    back_btn.connect_clicked(move |_| {
        on_back();
    });

    let title_lbl = Label::builder()
        .label(t("tray.bluetooth"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let bt_switch = Switch::builder().valign(Align::Center).build();

    header.append(&back_btn);
    header.append(&title_lbl);
    header.append(&*bt_switch);
    view_box.append(&header);

    // Contenedor con Scroll ajustado al contenido para dispositivos
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(250)
        .propagate_natural_height(true)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    scrolled.set_child(Some(&content_box));
    view_box.append(&scrolled);

    // Footer: Separador y acceso a Configuración del Sistema
    let footer_sep = Separator::new(Orientation::Horizontal);
    let pref_btn = Button::builder()
        .css_classes(["cc-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    pref_btn.set_child(Some(
        &Label::builder()
            .label(t("control_center.bt_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&pref_btn, false, false, 4, 8);

    let pop_c = popover.clone();
    pref_btn.connect_clicked(move |_| {
        pop_c.set_visible(false);
        let settings_bin = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
        let mut command = Command::new(settings_bin);
        malus_de_common::config::set_cursor_environment(&mut command);
        if let Err(err) = command.args(["--panel", "bluetooth"]).spawn() {
            tracing::error!("No se pudieron abrir los ajustes de Bluetooth de Malus DE: {err}");
        }
    });

    view_box.append(&footer_sep);
    view_box.append(&pref_btn);

    // Switch connect state
    let is_updating_switch = Rc::new(RefCell::new(false));
    let is_upd_sw = is_updating_switch.clone();
    let m_btn = main_bt_btn.clone();
    let m_ico = main_bt_icon.clone();
    let m_sub = main_bt_sub.clone();
    let cb_for_sw = content_box.clone();
    let sw_for_sw = bt_switch.clone();
    let st_for_sw = stack.clone();
    let po_for_sw = popover.clone();

    bt_switch.connect_state_set(move |_sw, state| {
        if *is_upd_sw.borrow() {
            return glib::Propagation::Proceed;
        }
        info!("Switch Bluetooth cambiado a: {}", state);

        let mb_inner = m_btn.clone();
        let mi_inner = m_ico.clone();
        let ms_inner = m_sub.clone();
        let cb_inner = cb_for_sw.clone();
        let sw_inner = sw_for_sw.clone();
        let upd_inner = is_upd_sw.clone();
        let st_inner = st_for_sw.clone();
        let po_inner = po_for_sw.clone();

        glib::MainContext::default().spawn_local(async move {
            let _ = BluetoothService::set_powered(state).await;
            update_bluetooth_ui_async(&mb_inner, &mi_inner, &ms_inner).await;
            trigger_bt_scan(
                &cb_inner, &sw_inner, &upd_inner, &mb_inner, &mi_inner, &ms_inner, &st_inner,
                &po_inner,
            );
        });

        glib::Propagation::Proceed
    });

    // Activar búsqueda ligera y refresco automático mientras la subvista "bluetooth" esté visible
    let discovery_owned = Rc::new(std::cell::Cell::new(false));
    let bt_poll_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

    let cb_clone = content_box.clone();
    let sw_clone = bt_switch.clone();
    let is_upd_clone = is_updating_switch.clone();
    let mb_clone = main_bt_btn.clone();
    let mi_clone = main_bt_icon.clone();
    let ms_clone = main_bt_sub.clone();
    let st_clone = stack.clone();
    let po_clone = popover.clone();

    let refresh_closure: Rc<dyn Fn()> = Rc::new(move || {
        trigger_bt_scan(
            &cb_clone,
            &sw_clone,
            &is_upd_clone,
            &mb_clone,
            &mi_clone,
            &ms_clone,
            &st_clone,
            &po_clone,
        );
    });

    {
        let disc_nav = discovery_owned.clone();
        let timer_nav = bt_poll_timer.clone();
        let rf_nav = refresh_closure.clone();
        let pop_weak = popover.downgrade();
        let st_weak = stack.downgrade();
        stack.connect_visible_child_name_notify(move |st| {
            if st.visible_child_name().as_deref() == Some("bluetooth") {
                let disc_i = disc_nav.clone();
                let rf_i = rf_nav.clone();
                glib::MainContext::default().spawn_local(async move {
                    if BluetoothService::is_powered().await
                        && BluetoothService::set_discovering(true).await.is_ok()
                    {
                        disc_i.set(true);
                    }
                    rf_i();
                });

                if timer_nav.borrow().is_none() {
                    let pw = pop_weak.clone();
                    let sw = st_weak.clone();
                    let rf_t = rf_nav.clone();
                    let slot = timer_nav.clone();
                    let id = glib::timeout_add_local(std::time::Duration::from_secs(2), move || {
                        let visible = pw.upgrade().is_some_and(|p| p.is_visible())
                            && sw
                                .upgrade()
                                .and_then(|s| s.visible_child_name())
                                .as_deref()
                                == Some("bluetooth");
                        if visible {
                            rf_t();
                            glib::ControlFlow::Continue
                        } else {
                            let _ = slot.borrow_mut().take();
                            glib::ControlFlow::Break
                        }
                    });
                    *timer_nav.borrow_mut() = Some(id);
                }
            } else {
                if let Some(id) = timer_nav.borrow_mut().take() {
                    id.remove();
                }
                if disc_nav.replace(false) {
                    glib::MainContext::default().spawn_local(async {
                        let _ = BluetoothService::set_discovering(false).await;
                    });
                }
            }
        });

        let disc_hide = discovery_owned.clone();
        let timer_hide = bt_poll_timer.clone();
        popover.connect_hide(move |_| {
            if let Some(id) = timer_hide.borrow_mut().take() {
                id.remove();
            }
            if disc_hide.replace(false) {
                glib::MainContext::default().spawn_local(async {
                    let _ = BluetoothService::set_discovering(false).await;
                });
            }
        });
    }

    (view_box, refresh_closure)
}

fn trigger_bt_scan(
    content_box: &GtkBox,
    bt_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    m_btn: &Button,
    m_ico: &Image,
    m_sub: &Label,
    stack: &Stack,
    popover: &Window,
) {
    if content_box.first_child().is_none() {
        let loading_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .halign(Align::Center)
            .valign(Align::Center)
            .margin_top(30)
            .margin_bottom(30)
            .build();

        let spinner = Spinner::builder().spinning(true).build();
        let lbl = Label::builder()
            .label(t("control_center.bt_scanning"))
            .css_classes(["cc-empty-label"])
            .build();
        loading_box.append(&spinner);
        loading_box.append(&lbl);
        content_box.append(&loading_box);
    }

    let cb_clone = content_box.clone();
    let sw_clone = bt_switch.clone();
    let is_upd_clone = is_upd_sw.clone();
    let mb_clone = m_btn.clone();
    let mi_clone = m_ico.clone();
    let ms_clone = m_sub.clone();
    let st_clone = stack.clone();
    let po_clone = popover.clone();

    glib::MainContext::default().spawn_local(async move {
        let snap = BluetoothService::get_snapshot().await;
        let powered = snap.adapter.as_ref().is_some_and(|a| a.powered);
        let discovering = snap.adapter.as_ref().is_some_and(|a| a.discovering);

        *is_upd_clone.borrow_mut() = true;
        sw_clone.set_state(powered);
        *is_upd_clone.borrow_mut() = false;

        update_bluetooth_ui_async(&mb_clone, &mi_clone, &ms_clone).await;

        populate_bt_list(
            &cb_clone,
            powered,
            discovering,
            snap.my_devices,
            snap.nearby_devices,
            &sw_clone,
            &is_upd_clone,
            &mb_clone,
            &mi_clone,
            &ms_clone,
            &st_clone,
            &po_clone,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn populate_bt_list(
    content_box: &GtkBox,
    enabled: bool,
    discovering: bool,
    devices: Vec<BtDeviceInfo>,
    nearby_devices: Vec<BtDeviceInfo>,
    bt_switch: &Switch,
    is_upd_sw: &Rc<RefCell<bool>>,
    m_btn: &Button,
    m_ico: &Image,
    m_sub: &Label,
    stack: &Stack,
    popover: &Window,
) {
    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    if !enabled {
        let disabled_lbl = Label::builder()
            .label(t("control_center.bt_disabled"))
            .css_classes(["cc-empty-label"])
            .halign(Align::Center)
            .margin_top(40)
            .margin_bottom(40)
            .build();
        content_box.append(&disabled_lbl);
        return;
    }

    let header_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-section-header-box"])
        .spacing(6)
        .build();

    let dev_lbl = Label::builder()
        .label(t("control_center.bt_section_paired"))
        .css_classes(["cc-section-label"])
        .hexpand(true)
        .xalign(0.0)
        .margin_start(4)
        .build();

    let refresh_btn = Button::builder()
        .css_classes(["cc-refresh-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.bt_refresh_tooltip"))
        .build();
    let ref_icon = Image::from_icon_name("view-refresh-symbolic");
    refresh_btn.set_child(Some(&ref_icon));

    let cb_ref = content_box.clone();
    let sw_ref = bt_switch.clone();
    let upd_ref = is_upd_sw.clone();
    let mb_ref = m_btn.clone();
    let mi_ref = m_ico.clone();
    let ms_ref = m_sub.clone();
    let st_ref = stack.clone();
    let po_ref = popover.clone();
    refresh_btn.connect_clicked(move |_| {
        let cb_i = cb_ref.clone();
        let sw_i = sw_ref.clone();
        let upd_i = upd_ref.clone();
        let mb_i = mb_ref.clone();
        let mi_i = mi_ref.clone();
        let ms_i = ms_ref.clone();
        let st_i = st_ref.clone();
        let po_i = po_ref.clone();
        glib::MainContext::default().spawn_local(async move {
            let _ = BluetoothService::set_discovering(true).await;
            trigger_bt_scan(&cb_i, &sw_i, &upd_i, &mb_i, &mi_i, &ms_i, &st_i, &po_i);
        });
    });

    header_box.append(&dev_lbl);
    header_box.append(&refresh_btn);
    content_box.append(&header_box);

    let make_cc_bt_row = |dev: BtDeviceInfo, is_nearby: bool| -> Button {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .spacing(8)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(if dev.connected && !dev.has_audio_profile_issue {
                ["sound-menu-device-circle", "sound-menu-device-circle-active"].as_slice()
            } else {
                ["sound-menu-device-circle"].as_slice()
            })
            .build();
        let dev_icon = Image::builder()
            .icon_name(&dev.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_icon);

        let name_lbl = Label::builder()
            .label(&dev.name)
            .css_classes(["cc-item-title"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        row_content.append(&circle);
        row_content.append(&name_lbl);

        let status_lbl_opt: Option<Label> = if dev.has_audio_profile_issue {
            let lbl = Label::builder()
                .label(t("tray.bluetooth_no_audio"))
                .css_classes(["cc-item-subtitle"])
                .xalign(1.0)
                .halign(Align::End)
                .hexpand(false)
                .valign(Align::Center)
                .build();
            row_content.append(&lbl);
            Some(lbl)
        } else if dev.connected {
            if let Some(bat) = dev.battery {
                let bat_lbl = Label::builder()
                    .label(format!("{}%", bat))
                    .css_classes(["cc-item-subtitle"])
                    .xalign(1.0)
                    .halign(Align::End)
                    .hexpand(false)
                    .valign(Align::Center)
                    .build();
                row_content.append(&bat_lbl);
            }
            let check_icon = Image::builder()
                .icon_name("object-select-symbolic")
                .css_classes(["cc-item-check"])
                .pixel_size(14)
                .hexpand(false)
                .halign(Align::End)
                .build();
            row_content.append(&check_icon);
            None
        } else if is_nearby {
            let lbl = Label::builder()
                .label(t("tray.bluetooth_connect_short"))
                .css_classes(["cc-item-subtitle"])
                .xalign(1.0)
                .halign(Align::End)
                .hexpand(false)
                .valign(Align::Center)
                .build();
            row_content.append(&lbl);
            Some(lbl)
        } else {
            None
        };

        row_btn.set_child(Some(&row_content));
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let dev_c = dev.clone();
        let cb_c = content_box.clone();
        let sw_c = bt_switch.clone();
        let upd_c = is_upd_sw.clone();
        let mb_c = m_btn.clone();
        let mi_c = m_ico.clone();
        let ms_c = m_sub.clone();
        let st_c = stack.clone();
        let po_c = popover.clone();
        let btn_c = row_btn.clone();

        row_btn.connect_clicked(move |_| {
            btn_c.set_sensitive(false);
            if let Some(ref lbl) = status_lbl_opt {
                lbl.set_label(if is_nearby {
                    t("tray.bluetooth_pairing")
                } else {
                    t("tray.bluetooth_connecting")
                });
            }
            let d = dev_c.clone();
            let cb_inner = cb_c.clone();
            let sw_inner = sw_c.clone();
            let upd_inner = upd_c.clone();
            let mb_inner = mb_c.clone();
            let mi_inner = mi_c.clone();
            let ms_inner = ms_c.clone();
            let st_inner = st_c.clone();
            let po_inner = po_c.clone();

            glib::MainContext::default().spawn_local(async move {
                if is_nearby || !d.paired {
                    let _ = BluetoothService::pair_and_connect_device(
                        &d.path, &d.address, d.is_audio,
                    )
                    .await;
                } else if d.has_audio_profile_issue {
                    let _ = BluetoothService::reconnect_audio_device(&d.path, &d.address).await;
                } else if d.connected {
                    let _ = BluetoothService::disconnect_device(&d.path).await;
                } else {
                    let _ =
                        BluetoothService::connect_device(&d.path, &d.address, d.is_audio).await;
                }
                super::status_tray::refresh_volume_tray();
                trigger_bt_scan(
                    &cb_inner, &sw_inner, &upd_inner, &mb_inner, &mi_inner, &ms_inner,
                    &st_inner, &po_inner,
                );
            });
        });

        row_btn
    };

    if devices.is_empty() {
        let empty_lbl = Label::builder()
            .label(t("tray.bluetooth_no_devices"))
            .css_classes(["cc-empty-label"])
            .halign(Align::Center)
            .build();
        content_box.append(&empty_lbl);
    } else {
        for dev in devices {
            content_box.append(&make_cc_bt_row(dev, false));
        }
    }

    let visible_nearby: Vec<BtDeviceInfo> = nearby_devices
        .into_iter()
        .filter(|d| d.rssi.is_some() && !d.name.trim().is_empty() && d.name != d.address)
        .take(8)
        .collect();

    if !visible_nearby.is_empty() || discovering {
        content_box.append(
            &Separator::builder()
                .orientation(Orientation::Horizontal)
                .css_classes(["sound-menu-sep"])
                .margin_top(2)
                .build(),
        );
        content_box.append(
            &Label::builder()
                .label(t("control_center.bt_section_nearby"))
                .css_classes(["cc-section-label"])
                .xalign(0.0)
                .halign(Align::Start)
                .margin_start(4)
                .build(),
        );
        if visible_nearby.is_empty() {
            content_box.append(
                &Label::builder()
                    .label(t("tray.bluetooth_searching"))
                    .css_classes(["cc-empty-label"])
                    .halign(Align::Start)
                    .margin_start(4)
                    .build(),
            );
        } else {
            for dev in visible_nearby {
                content_box.append(&make_cc_bt_row(dev, true));
            }
        }
    }
}

// ==========================================
// Utilidades Asíncronas de UI
// ==========================================

fn get_wifi_signal_icon(signal: u8) -> &'static str {
    if signal >= 80 {
        "network-wireless-signal-excellent-symbolic"
    } else if signal >= 55 {
        "network-wireless-signal-good-symbolic"
    } else if signal >= 30 {
        "network-wireless-signal-ok-symbolic"
    } else if signal >= 10 {
        "network-wireless-signal-weak-symbolic"
    } else {
        "network-wireless-signal-none-symbolic"
    }
}

// ==========================================
// Subvista Sonido (Salidas PipeWire + Mezclador por Aplicación)
// ==========================================

fn create_sound_subview(
    stack: &Stack,
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    main_vol_scale: &Scale,
    main_vol_pct: &Label,
    main_vol_icon: &Image,
    main_vol_lock: &Rc<RefCell<bool>>,
) -> (GtkBox, Rc<dyn Fn()>) {
    let view_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview"])
        .spacing(8)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back"))
        .build();
    back_btn.set_child(Some(&Image::from_icon_name("go-previous-symbolic")));
    {
        back_btn.connect_clicked(move |_| {
            on_back();
        });
    }

    let title_lbl = Label::builder()
        .label(t("control_center.sound_title"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let refresh_btn = Button::builder()
        .css_classes(["cc-refresh-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.sound_refresh_tooltip"))
        .build();
    refresh_btn.set_child(Some(&Image::from_icon_name("view-refresh-symbolic")));

    header.append(&back_btn);
    header.append(&title_lbl);
    header.append(&refresh_btn);
    view_box.append(&header);

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .max_content_height(300)
        .propagate_natural_height(true)
        .vexpand(false)
        .build();

    let content_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .vexpand(false)
        .build();
    scrolled.set_child(Some(&content_box));
    view_box.append(&scrolled);

    let footer_sep = Separator::new(Orientation::Horizontal);
    let pref_btn = Button::builder()
        .css_classes(["cc-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .hexpand(true)
        .build();
    pref_btn.set_child(Some(
        &Label::builder()
            .label(t("tray.sound_settings"))
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .build(),
    ));
    crate::ui::system_menu::attach_tray_squircle_button(&pref_btn, false, false, 4, 8);
    {
        let pop_c = popover.clone();
        pref_btn.connect_clicked(move |_| {
            pop_c.set_visible(false);
            let settings_bin = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|dir| dir.join("malus-de-settings")))
                .filter(|p| p.exists())
                .unwrap_or_else(|| std::path::PathBuf::from("malus-de-settings"));
            let mut command = Command::new(settings_bin);
            malus_de_common::config::set_cursor_environment(&mut command);
            if let Err(err) = command.args(["--panel", "sound"]).spawn() {
                tracing::error!("No se pudieron abrir los ajustes de Sonido de Malus DE: {err}");
            }
        });
    }

    view_box.append(&footer_sep);
    view_box.append(&pref_btn);

    let cb = content_box.clone();
    let sc = main_vol_scale.clone();
    let pc = main_vol_pct.clone();
    let ic = main_vol_icon.clone();
    let lk = main_vol_lock.clone();
    let last_local_write = Rc::new(RefCell::new(
        std::time::Instant::now() - std::time::Duration::from_secs(5),
    ));
    let refresh_holder: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let refresh_fn: Rc<dyn Fn()> = {
        let lw = last_local_write.clone();
        let rf_h = refresh_holder.clone();
        Rc::new(move || {
            let cb_i = cb.clone();
            let sc_i = sc.clone();
            let pc_i = pc.clone();
            let ic_i = ic.clone();
            let lk_i = lk.clone();
            let lw_i = lw.clone();
            let rf_i = rf_h.clone();
            glib::MainContext::default().spawn_local(async move {
                let devices = AudioService::list_output_devices().await;
                let linked_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                let streams = AudioService::list_app_streams().await;
                populate_sound_subview_content(
                    &cb_i,
                    &devices,
                    &linked_bt,
                    &streams,
                    &sc_i,
                    &pc_i,
                    &ic_i,
                    &lk_i,
                    &lw_i,
                    &rf_i,
                );
            });
        })
    };
    *refresh_holder.borrow_mut() = Some(refresh_fn.clone());

    // Suscripción en tiempo real a PipeWire (`pactl subscribe`) solo mientras la subvista "sound" está abierta
    let sound_watcher: Rc<RefCell<Option<crate::services::audio::PactlWatcher>>> =
        Rc::new(RefCell::new(None));
    {
        let sw_c = sound_watcher.clone();
        let rf_c = refresh_fn.clone();
        let lw_c = last_local_write.clone();
        let pop_weak = popover.downgrade();
        let st_weak = stack.downgrade();
        let start_live_watcher = Rc::new(move || {
            if sw_c.borrow().is_some() {
                return;
            }
            let (tx, rx) = async_channel::bounded::<crate::services::audio::PactlEventKind>(32);
            let watcher = crate::services::audio::PactlWatcher::start(tx);
            *sw_c.borrow_mut() = Some(watcher);
            let rf_loop = rf_c.clone();
            let lw_loop = lw_c.clone();
            let pop_w = pop_weak.clone();
            let st_w = st_weak.clone();
            let pending_debounce = Rc::new(RefCell::new(false));
            glib::MainContext::default().spawn_local(async move {
                while let Ok(kind) = rx.recv().await {
                    let still_on_sound = pop_w
                        .upgrade()
                        .is_some_and(|p| p.is_visible())
                        && st_w
                            .upgrade()
                            .and_then(|s| s.visible_child_name())
                            .as_deref()
                            == Some("sound");
                    if !still_on_sound {
                        continue;
                    }
                    if matches!(kind, crate::services::audio::PactlEventKind::Change)
                        && std::time::Instant::now().duration_since(*lw_loop.borrow())
                            < std::time::Duration::from_millis(500)
                    {
                        continue;
                    }
                    if *pending_debounce.borrow() {
                        continue;
                    }
                    *pending_debounce.borrow_mut() = true;
                    let pd = pending_debounce.clone();
                    let rf_fire = rf_loop.clone();
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(180),
                        move || {
                            *pd.borrow_mut() = false;
                            rf_fire();
                        },
                    );
                }
            });
        });

        let sw_stop = sound_watcher.clone();
        let start_on_nav = start_live_watcher.clone();
        stack.connect_visible_child_name_notify(move |st| {
            if st.visible_child_name().as_deref() == Some("sound") {
                start_on_nav();
            } else {
                *sw_stop.borrow_mut() = None;
            }
        });

        let sw_close = sound_watcher.clone();
        popover.connect_hide(move |_| {
            *sw_close.borrow_mut() = None;
        });
    }

    {
        let rf = refresh_fn.clone();
        refresh_btn.connect_clicked(move |_| {
            rf();
        });
    }

    (view_box, refresh_fn)
}

#[allow(clippy::too_many_arguments)]
fn populate_sound_subview_content(
    content_box: &GtkBox,
    devices: &[crate::services::audio::AudioOutputDevice],
    linked_bt: &[BtDeviceInfo],
    streams: &[crate::services::audio::AppAudioStream],
    main_vol_scale: &Scale,
    main_vol_pct: &Label,
    main_vol_icon: &Image,
    main_vol_lock: &Rc<RefCell<bool>>,
    last_local_write: &Rc<RefCell<std::time::Instant>>,
    refresh_holder: &Rc<RefCell<Option<Rc<dyn Fn()>>>>,
) {
    while let Some(child) = content_box.first_child() {
        content_box.remove(&child);
    }

    // 1. Salidas de audio PipeWire
    content_box.append(
        &Label::builder()
            .label(t("control_center.sound_section_output"))
            .css_classes(["cc-section-label"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(4)
            .build(),
    );

    let outputs_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .vexpand(false)
        .build();

    for dev in devices {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .spacing(8)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(if dev.is_default {
                ["sound-menu-device-circle", "sound-menu-device-circle-active"].as_slice()
            } else {
                ["sound-menu-device-circle"].as_slice()
            })
            .build();
        let dev_icon = Image::builder()
            .icon_name(dev.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_icon);

        let name_lbl = Label::builder()
            .label(&dev.description)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        row_content.append(&circle);
        row_content.append(&name_lbl);
        if dev.is_default {
            let check = Image::builder()
                .icon_name("object-select-symbolic")
                .css_classes(["cc-item-check"])
                .pixel_size(13)
                .hexpand(false)
                .halign(Align::End)
                .build();
            row_content.append(&check);
        }
        row_btn.set_child(Some(&row_content));
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let sink_name = dev.name.clone();
        let cb = content_box.clone();
        let sc = main_vol_scale.clone();
        let pc = main_vol_pct.clone();
        let ic = main_vol_icon.clone();
        let lk = main_vol_lock.clone();
        let lw = last_local_write.clone();
        let rf_h = refresh_holder.clone();
        row_btn.connect_clicked(move |_| {
            let target = sink_name.clone();
            let cb_i = cb.clone();
            let sc_i = sc.clone();
            let pc_i = pc.clone();
            let ic_i = ic.clone();
            let lk_i = lk.clone();
            let lw_i = lw.clone();
            let rf_i = rf_h.clone();
            glib::MainContext::default().spawn_local(async move {
                AudioService::set_default_sink(target).await;
                let (vol, muted) = AudioService::get_volume().await;
                *lk_i.borrow_mut() = true;
                sc_i.set_value(if muted { 0.0 } else { vol });
                pc_i.set_label(&format!("{}%", if muted { 0 } else { vol.round() as i32 }));
                ic_i.set_icon_name(Some(if muted || vol < 1.0 {
                    "audio-volume-muted-symbolic"
                } else if vol < 40.0 {
                    "audio-volume-low-symbolic"
                } else if vol < 75.0 {
                    "audio-volume-medium-symbolic"
                } else {
                    "audio-volume-high-symbolic"
                }));
                *lk_i.borrow_mut() = false;
                super::status_tray::refresh_volume_tray();
                let updated_devs = AudioService::list_output_devices().await;
                let updated_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                let updated_streams = AudioService::list_app_streams().await;
                populate_sound_subview_content(
                    &cb_i,
                    &updated_devs,
                    &updated_bt,
                    &updated_streams,
                    &sc_i,
                    &pc_i,
                    &ic_i,
                    &lk_i,
                    &lw_i,
                    &rf_i,
                );
            });
        });

        outputs_box.append(&row_btn);
    }

    // Dispositivos Bluetooth de audio vinculados (desconectados o sin perfil A2DP activo)
    for bt in linked_bt {
        let row_btn = Button::builder()
            .css_classes(["sound-menu-device-row"])
            .has_frame(false)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let row_content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(false)
            .spacing(8)
            .build();

        let circle = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(24)
            .height_request(24)
            .halign(Align::Start)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(["sound-menu-device-circle"])
            .build();
        let dev_icon = Image::builder()
            .icon_name(&bt.icon_name)
            .pixel_size(13)
            .width_request(24)
            .height_request(24)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        circle.append(&dev_icon);

        let name_lbl = Label::builder()
            .label(&bt.name)
            .css_classes(["sound-menu-device-name"])
            .xalign(0.0)
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();

        let status_lbl = Label::builder()
            .label(if bt.has_audio_profile_issue {
                t("tray.sound_bt_activate_audio")
            } else {
                t("tray.sound_bt_connect")
            })
            .css_classes(["cc-item-subtitle"])
            .xalign(1.0)
            .halign(Align::End)
            .hexpand(false)
            .valign(Align::Center)
            .build();

        row_content.append(&circle);
        row_content.append(&name_lbl);
        row_content.append(&status_lbl);
        row_btn.set_child(Some(&row_content));
        crate::ui::system_menu::attach_tray_squircle_button(&row_btn, false, false, 2, 6);

        let bt_c = bt.clone();
        let cb = content_box.clone();
        let sc = main_vol_scale.clone();
        let pc = main_vol_pct.clone();
        let ic = main_vol_icon.clone();
        let lk = main_vol_lock.clone();
        let lw = last_local_write.clone();
        let rf_h = refresh_holder.clone();
        let st_c = status_lbl.clone();
        let btn_c = row_btn.clone();
        row_btn.connect_clicked(move |_| {
            btn_c.set_sensitive(false);
            st_c.set_label(t("tray.sound_bt_connecting"));
            let d = bt_c.clone();
            let cb_i = cb.clone();
            let sc_i = sc.clone();
            let pc_i = pc.clone();
            let ic_i = ic.clone();
            let lk_i = lk.clone();
            let lw_i = lw.clone();
            let rf_i = rf_h.clone();
            glib::MainContext::default().spawn_local(async move {
                if d.has_audio_profile_issue {
                    let _ = BluetoothService::reconnect_audio_device(&d.path, &d.address).await;
                } else {
                    let _ = BluetoothService::connect_device(&d.path, &d.address, true).await;
                }
                let (vol, muted) = AudioService::get_volume().await;
                *lk_i.borrow_mut() = true;
                sc_i.set_value(if muted { 0.0 } else { vol });
                pc_i.set_label(&format!("{}%", if muted { 0 } else { vol.round() as i32 }));
                ic_i.set_icon_name(Some(if muted || vol < 1.0 {
                    "audio-volume-muted-symbolic"
                } else if vol < 40.0 {
                    "audio-volume-low-symbolic"
                } else if vol < 75.0 {
                    "audio-volume-medium-symbolic"
                } else {
                    "audio-volume-high-symbolic"
                }));
                *lk_i.borrow_mut() = false;
                super::status_tray::refresh_volume_tray();
                let updated_devs = AudioService::list_output_devices().await;
                let updated_bt = BluetoothService::get_linked_audio_devices_without_sink().await;
                let updated_streams = AudioService::list_app_streams().await;
                populate_sound_subview_content(
                    &cb_i,
                    &updated_devs,
                    &updated_bt,
                    &updated_streams,
                    &sc_i,
                    &pc_i,
                    &ic_i,
                    &lk_i,
                    &lw_i,
                    &rf_i,
                );
            });
        });

        outputs_box.append(&row_btn);
    }
    content_box.append(&outputs_box);

    // 2. Mezclador de Audio por Aplicación (PipeWire sink-inputs: volumen, canales L/R y salida por app)
    content_box.append(
        &Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["sound-menu-sep"])
            .margin_top(2)
            .build(),
    );
    content_box.append(
        &Label::builder()
            .label(t("control_center.sound_section_mixer"))
            .css_classes(["cc-section-label"])
            .xalign(0.0)
            .halign(Align::Start)
            .margin_start(4)
            .build(),
    );

    if streams.is_empty() {
        content_box.append(
            &Label::builder()
                .label(t("control_center.sound_no_apps"))
                .css_classes(["sound-menu-section"])
                .xalign(0.0)
                .halign(Align::Start)
                .margin_start(6)
                .margin_top(2)
                .margin_bottom(2)
                .build(),
        );
    } else {
        let on_routed: Rc<dyn Fn()> = {
            let rf_h = refresh_holder.clone();
            Rc::new(move || {
                if let Some(rf) = rf_h.borrow().as_ref() {
                    rf();
                }
            })
        };
        for stream in streams {
            content_box.append(&build_per_app_mixer_row(
                stream,
                devices,
                last_local_write,
                on_routed.clone(),
            ));
        }
    }
}

pub(crate) fn build_per_app_mixer_row(
    stream: &crate::services::audio::AppAudioStream,
    devices: &[crate::services::audio::AudioOutputDevice],
    last_local_write: &Rc<RefCell<std::time::Instant>>,
    on_routed: Rc<dyn Fn()>,
) -> GtkBox {
    let container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(3)
        .css_classes(["sound-mixer-row"])
        .vexpand(false)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .halign(Align::Fill)
        .valign(Align::Center)
        .hexpand(true)
        .build();

    let app_icon = Image::builder()
        .icon_name(&stream.icon_name)
        .pixel_size(14)
        .hexpand(false)
        .vexpand(false)
        .build();

    let title_text = if let Some(ref media) = stream.media_name {
        if media.chars().count() <= 22 {
            format!("{} — {}", stream.app_name, media)
        } else {
            stream.app_name.clone()
        }
    } else {
        stream.app_name.clone()
    };
    let app_lbl = Label::builder()
        .label(&title_text)
        .css_classes(["sound-mixer-app-name"])
        .xalign(0.0)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    if let Some(ref media) = stream.media_name {
        app_lbl.set_tooltip_text(Some(&format!("{} — {}", stream.app_name, media)));
    }

    let pct_lbl = Label::builder()
        .label(if stream.muted {
            t("control_center.sound_muted").to_string()
        } else {
            format!("{}%", stream.volume_pct.round() as i32)
        })
        .css_classes(["sound-mixer-pct"])
        .xalign(1.0)
        .halign(Align::End)
        .hexpand(false)
        .build();

    header.append(&app_icon);
    header.append(&app_lbl);
    header.append(&pct_lbl);

    // Botón para desplegar canales individuales (Izquierdo / Derecho) estilo KDE
    let has_multi_channels = stream.channels.len() >= 2;
    let channels_unbalanced = has_multi_channels
        && (stream
            .channels
            .iter()
            .map(|(_, v)| *v)
            .fold(f64::NEG_INFINITY, f64::max)
            - stream
                .channels
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::INFINITY, f64::min))
            >= 2.0;

    let channels_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(2)
        .margin_start(18)
        .visible(channels_unbalanced)
        .css_classes(["sound-mixer-channels-box"])
        .build();

    if has_multi_channels {
        let ch_toggle = Button::builder()
            .css_classes(["sound-menu-vol-btn", "sound-mixer-sub-toggle"])
            .has_frame(false)
            .valign(Align::Center)
            .tooltip_text(t("control_center.sound_split_channels"))
            .build();
        let ch_ico = Image::builder()
            .icon_name(if channels_unbalanced {
                "pan-up-symbolic"
            } else {
                "pan-down-symbolic"
            })
            .pixel_size(12)
            .build();
        ch_toggle.set_child(Some(&ch_ico));
        let cb = channels_box.clone();
        let ico = ch_ico.clone();
        ch_toggle.connect_clicked(move |_| {
            let next = !cb.is_visible();
            cb.set_visible(next);
            ico.set_icon_name(Some(if next {
                "pan-up-symbolic"
            } else {
                "pan-down-symbolic"
            }));
        });
        header.append(&ch_toggle);
    }

    container.append(&header);

    let slider_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .valign(Align::Center)
        .build();

    let muted_state = Rc::new(RefCell::new(stream.muted));
    let mute_btn = Button::builder()
        .css_classes(["sound-menu-vol-btn", "sound-mixer-mute-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("control_center.sound_mute_app"))
        .build();
    let mute_icon = Image::builder()
        .icon_name(if stream.muted {
            "audio-volume-muted-symbolic"
        } else {
            "audio-volume-medium-symbolic"
        })
        .pixel_size(13)
        .build();
    mute_btn.set_child(Some(&mute_icon));

    let slider = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
    disable_scale_scroll(&slider);
    slider.set_value(stream.volume_pct.clamp(0.0, 100.0));
    slider.set_draw_value(false);
    slider.set_hexpand(true);
    slider.set_valign(Align::Center);
    slider.set_css_classes(&["sound-menu-scale"]);
    malus_de_ui::range::style(&slider);

    slider_row.append(&mute_btn);
    slider_row.append(&slider);
    container.append(&slider_row);

    let idx = stream.index;
    let syncing_sliders = Rc::new(RefCell::new(false));
    let channel_values: Rc<RefCell<Vec<f64>>> = Rc::new(RefCell::new(
        stream
            .channels
            .iter()
            .map(|(_, v)| v.clamp(0.0, 100.0))
            .collect(),
    ));
    let channel_widgets: Rc<RefCell<Vec<(Scale, Label)>>> = Rc::new(RefCell::new(Vec::new()));

    if has_multi_channels {
        for (ch_idx, (ch_name, ch_val)) in stream.channels.iter().enumerate() {
            let ch_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .valign(Align::Center)
                .build();
            let ch_lbl = Label::builder()
                .label(&crate::services::audio::format_channel_label(ch_name))
                .css_classes(["sound-mixer-ch-label"])
                .xalign(0.0)
                .width_request(58)
                .build();
            let ch_scale = Scale::with_range(Orientation::Horizontal, 0.0, 100.0, 1.0);
            disable_scale_scroll(&ch_scale);
            ch_scale.set_value(ch_val.clamp(0.0, 100.0));
            ch_scale.set_draw_value(false);
            ch_scale.set_hexpand(true);
            ch_scale.set_valign(Align::Center);
            ch_scale.set_css_classes(&["sound-menu-scale"]);
            malus_de_ui::range::style(&ch_scale);
            let ch_pct = Label::builder()
                .label(format!("{}%", ch_val.round() as i32))
                .css_classes(["sound-mixer-pct"])
                .xalign(1.0)
                .width_request(32)
                .build();

            ch_row.append(&ch_lbl);
            ch_row.append(&ch_scale);
            ch_row.append(&ch_pct);
            channels_box.append(&ch_row);

            channel_widgets
                .borrow_mut()
                .push((ch_scale.clone(), ch_pct.clone()));

            let vals_c = channel_values.clone();
            let sync_c = syncing_sliders.clone();
            let master_s = slider.clone();
            let master_pct = pct_lbl.clone();
            let master_ico = mute_icon.clone();
            let m_state = muted_state.clone();
            let lw = last_local_write.clone();
            let ch_pct_c = ch_pct.clone();
            ch_scale.connect_value_changed(move |s| {
                if *sync_c.borrow() {
                    return;
                }
                let val = s.value().clamp(0.0, 100.0);
                *lw.borrow_mut() = std::time::Instant::now();
                ch_pct_c.set_label(&format!("{}%", val.round() as i32));
                let updated = {
                    let mut guard = vals_c.borrow_mut();
                    if let Some(slot) = guard.get_mut(ch_idx) {
                        *slot = val;
                    }
                    guard.clone()
                };
                if *m_state.borrow() && val > 0.5 {
                    *m_state.borrow_mut() = false;
                    AudioService::set_app_stream_mute(idx, false);
                }
                let avg = if updated.is_empty() {
                    val
                } else {
                    updated.iter().sum::<f64>() / updated.len() as f64
                };
                *sync_c.borrow_mut() = true;
                master_s.set_value(avg.clamp(0.0, 100.0));
                *sync_c.borrow_mut() = false;
                master_pct.set_label(&format!("{}%", avg.round() as i32));
                master_ico.set_icon_name(Some(if avg < 1.0 {
                    "audio-volume-muted-symbolic"
                } else if avg < 40.0 {
                    "audio-volume-low-symbolic"
                } else {
                    "audio-volume-medium-symbolic"
                }));
                AudioService::set_app_stream_channel_volumes(idx, updated);
            });
        }
        container.append(&channels_box);
    }

    // Selector inline de salida por aplicación (cuando hay 2+ salidas conectadas reales)
    if devices.len() >= 2 {
        let current_sink_desc = stream
            .sink_index
            .and_then(|s_idx| devices.iter().find(|d| d.index == Some(s_idx)))
            .or_else(|| devices.iter().find(|d| d.is_default))
            .map(|d| d.description.as_str())
            .unwrap_or_else(|| t("control_center.sound_default_output"));

        let route_picker = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .margin_start(14)
            .visible(false)
            .build();

        let route_btn = Button::builder()
            .css_classes(["sound-mixer-route-btn"])
            .has_frame(false)
            .halign(Align::Start)
            .tooltip_text(t("control_center.sound_choose_output"))
            .build();
        let route_btn_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(5)
            .valign(Align::Center)
            .build();
        route_btn_box.append(
            &Image::builder()
                .icon_name("audio-speakers-symbolic")
                .pixel_size(11)
                .build(),
        );
        route_btn_box.append(
            &Label::builder()
                .label(current_sink_desc)
                .css_classes(["sound-mixer-route-label"])
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(24)
                .build(),
        );
        let route_chev = Image::builder()
            .icon_name("pan-down-symbolic")
            .pixel_size(10)
            .build();
        route_btn_box.append(&route_chev);
        route_btn.set_child(Some(&route_btn_box));

        {
            let rp = route_picker.clone();
            let rc = route_chev.clone();
            route_btn.connect_clicked(move |_| {
                let next = !rp.is_visible();
                rp.set_visible(next);
                rc.set_icon_name(Some(if next {
                    "pan-up-symbolic"
                } else {
                    "pan-down-symbolic"
                }));
            });
        }

        for dev in devices {
            let is_current = stream
                .sink_index
                .is_some_and(|s_idx| dev.index == Some(s_idx));
            let opt_btn = Button::builder()
                .css_classes(["sound-menu-device-row"])
                .has_frame(false)
                .halign(Align::Fill)
                .hexpand(true)
                .build();
            let opt_box = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .halign(Align::Fill)
                .valign(Align::Center)
                .hexpand(true)
                .build();
            let opt_ico = Image::builder()
                .icon_name(dev.icon_name)
                .pixel_size(12)
                .hexpand(false)
                .build();
            let opt_lbl = Label::builder()
                .label(&dev.description)
                .css_classes(["sound-mixer-ch-label"])
                .xalign(0.0)
                .halign(Align::Start)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .build();
            opt_box.append(&opt_ico);
            opt_box.append(&opt_lbl);
            if is_current {
                opt_box.append(
                    &Image::builder()
                        .icon_name("object-select-symbolic")
                        .css_classes(["cc-item-check"])
                        .pixel_size(11)
                        .hexpand(false)
                        .build(),
                );
            }
            opt_btn.set_child(Some(&opt_box));
            crate::ui::system_menu::attach_tray_squircle_button(&opt_btn, false, false, 2, 6);

            let target_sink = dev.name.clone();
            let on_r = on_routed.clone();
            let lw = last_local_write.clone();
            opt_btn.connect_clicked(move |_| {
                *lw.borrow_mut() = std::time::Instant::now();
                let sink_bg = target_sink.clone();
                let on_r_c = on_r.clone();
                glib::MainContext::default().spawn_local(async move {
                    AudioService::move_app_stream_to_sink(idx, sink_bg).await;
                    on_r_c();
                });
            });
            route_picker.append(&opt_btn);
        }

        container.append(&route_btn);
        container.append(&route_picker);
    }

    {
        let pct_c = pct_lbl.clone();
        let ico_c = mute_icon.clone();
        let m_state = muted_state.clone();
        let sync_c = syncing_sliders.clone();
        let vals_c = channel_values.clone();
        let ch_ws = channel_widgets.clone();
        let lw = last_local_write.clone();
        slider.connect_value_changed(move |s| {
            if *sync_c.borrow() {
                return;
            }
            let val = s.value().clamp(0.0, 100.0);
            *lw.borrow_mut() = std::time::Instant::now();
            if *m_state.borrow() && val > 0.5 {
                *m_state.borrow_mut() = false;
                AudioService::set_app_stream_mute(idx, false);
            }
            pct_c.set_label(&format!("{}%", val.round() as i32));
            ico_c.set_icon_name(Some(if val < 1.0 {
                "audio-volume-muted-symbolic"
            } else if val < 40.0 {
                "audio-volume-low-symbolic"
            } else {
                "audio-volume-medium-symbolic"
            }));
            *sync_c.borrow_mut() = true;
            for slot in vals_c.borrow_mut().iter_mut() {
                *slot = val;
            }
            for (ch_s, ch_p) in ch_ws.borrow().iter() {
                ch_s.set_value(val);
                ch_p.set_label(&format!("{}%", val.round() as i32));
            }
            *sync_c.borrow_mut() = false;
            AudioService::set_app_stream_volume(idx, val);
        });
    }

    {
        let pct_c = pct_lbl.clone();
        let ico_c = mute_icon.clone();
        let m_state = muted_state.clone();
        let s_c = slider.clone();
        let lw = last_local_write.clone();
        mute_btn.connect_clicked(move |_| {
            *lw.borrow_mut() = std::time::Instant::now();
            let next_muted = !*m_state.borrow();
            *m_state.borrow_mut() = next_muted;
            AudioService::set_app_stream_mute(idx, next_muted);
            ico_c.set_icon_name(Some(if next_muted {
                "audio-volume-muted-symbolic"
            } else {
                "audio-volume-medium-symbolic"
            }));
            pct_c.set_label(&if next_muted {
                t("control_center.sound_muted").to_string()
            } else {
                format!("{}%", s_c.value().round() as i32)
            });
        });
    }

    container
}

async fn update_wifi_ui_async(btn: &Button, icon: &Image, sub: &Label) {
    let enabled = NetworkService::is_wifi_enabled().await;
    if enabled {
        btn.add_css_class("cc-tile-active");
        if let Some(icon_box) = icon.parent() {
            icon_box.add_css_class("cc-icon-circle-active");
        }
        if let Some(ssid) = NetworkService::get_active_wifi_ssid().await {
            sub.set_label(&ssid);
        } else {
            sub.set_label(t("control_center.on"));
        }
    } else {
        btn.remove_css_class("cc-tile-active");
        if let Some(icon_box) = icon.parent() {
            icon_box.remove_css_class("cc-icon-circle-active");
        }
        sub.set_label(t("control_center.off"));
    }
}

async fn update_bluetooth_ui_async(btn: &Button, icon: &Image, sub: &Label) {
    let enabled = BluetoothService::is_powered().await;
    if enabled {
        btn.add_css_class("cc-tile-active");
        if let Some(icon_box) = icon.parent() {
            icon_box.add_css_class("cc-icon-circle-active");
        }
        if let Some(dev_name) = BluetoothService::get_active_device_name().await {
            sub.set_label(&dev_name);
        } else {
            sub.set_label(t("control_center.on"));
        }
    } else {
        btn.remove_css_class("cc-tile-active");
        if let Some(icon_box) = icon.parent() {
            icon_box.remove_css_class("cc-icon-circle-active");
        }
        sub.set_label(t("control_center.off"));
    }
}

pub fn apply_system_appearance_mode(to_dark: bool) {
    let target = if to_dark {
        "prefer-dark"
    } else {
        "prefer-light"
    };
    info!("🎨 Aplicando modo de apariencia de Malus DE: {}", target);

    match malus_de_common::ipc::IpcClient::prepare_theme_transition() {
        Ok(true) => info!("✨ Fotograma anterior guardado para la transición de tema"),
        Ok(false) => tracing::warn!(
            "No se preparó la transición de tema; se aplicará el cambio sin animación"
        ),
        Err(error) => tracing::warn!(
            "No se pudo preparar la transición de tema: {}; se aplicará el cambio sin animación",
            error
        ),
    }

    // 1. Sincronizar las preferencias aisladas de GSettings, GTK y CSS de Malus DE.
    malus_de_common::config::sync_system_appearance(to_dark);

    // 2. Actualizar AdwStyleManager y popovers en el proceso actual sin doble recálculo CSS.
    libadwaita::StyleManager::default().set_color_scheme(if to_dark {
        libadwaita::ColorScheme::ForceDark
    } else {
        libadwaita::ColorScheme::ForceLight
    });
    crate::ui::theme::update_all_popovers_theme(to_dark);
    sync_control_center_theme(to_dark);

    // 3. Notificar a otros módulos mediante IPC
    let _ = malus_de_common::ipc::IpcClient::send_command(
        malus_de_common::ipc::IpcMessage::ThemeChanged {
            theme_name: "macOS".to_string(),
            is_dark: to_dark,
        },
    );
}

async fn refresh_volume_ui_async(
    scale: &Scale,
    pct_lbl: &Label,
    icon: &Image,
    is_updating: &Rc<RefCell<bool>>,
) {
    let (vol_val, is_muted) = AudioService::get_volume().await;

    *is_updating.borrow_mut() = true;
    scale.set_value(vol_val);
    *is_updating.borrow_mut() = false;

    if is_muted {
        pct_lbl.set_label(t("control_center.sound_muted_full"));
        icon.set_icon_name(Some("audio-volume-muted-symbolic"));
    } else {
        pct_lbl.set_label(&format!("{}%", vol_val.round() as i32));
        if vol_val < 1.0 {
            icon.set_icon_name(Some("audio-volume-muted-symbolic"));
        } else if vol_val < 40.0 {
            icon.set_icon_name(Some("audio-volume-low-symbolic"));
        } else if vol_val < 75.0 {
            icon.set_icon_name(Some("audio-volume-medium-symbolic"));
        } else {
            icon.set_icon_name(Some("audio-volume-high-symbolic"));
        }
    }
}

async fn refresh_brightness_ui_async(
    scale: &Scale,
    pct_lbl: &Label,
    icon: &Image,
    is_updating: &Rc<RefCell<bool>>,
) {
    let b = BrightnessService::get_brightness().await;

    *is_updating.borrow_mut() = true;
    scale.set_value(b);
    *is_updating.borrow_mut() = false;

    pct_lbl.set_label(&format!("{}%", b.round() as i32));
    if b < 35.0 {
        icon.set_icon_name(Some("display-brightness-low-symbolic"));
    } else if b < 70.0 {
        icon.set_icon_name(Some("display-brightness-medium-symbolic"));
    } else {
        icon.set_icon_name(Some("display-brightness-symbolic"));
    }
}

#[allow(dead_code)]
async fn refresh_night_shift_ui_async(btn: &Button, lbl: &Label) {
    let enabled = BrightnessService::get_night_shift().await;
    if enabled {
        btn.add_css_class("cc-pill-btn-active");
        lbl.set_label(t("control_center.night_shift_active"));
    } else {
        btn.remove_css_class("cc-pill-btn-active");
        lbl.set_label(t("control_center.night_shift_inactive"));
    }
}

fn format_monitors_summary(cfg: &malus_de_common::config::DisplaysConfig) -> String {
    if cfg.outputs.is_empty() {
        return tf(
            "control_center.global_scale",
            &[("scale", &format!("{:.1}", cfg.master_scale * 100.0))],
        );
    }
    let mut sorted: Vec<_> = cfg.outputs.iter().collect();
    sorted.sort_by_key(|o| o.x);
    let parts: Vec<String> = sorted
        .iter()
        .map(|o| {
            let (lw, lh) = o.logical_size();
            let short_name = if let Some(diag) = o.effective_diagonal() {
                format!("{} {:.0}\"", o.connector, diag)
            } else if !o.name.is_empty() && o.name != o.connector {
                o.name.clone()
            } else {
                o.connector.clone()
            };
            format!(
                "{}{} ({}): {:.1}% · {}×{} @({}, {})",
                if o.primary { "★ " } else { "" },
                short_name,
                o.connector,
                o.scale * 100.0,
                lw,
                lh,
                o.x,
                o.y
            )
        })
        .collect();
    parts.join("  |  ")
}

// ==========================================
// Tarjeta de Teclado / Idioma (Español Latinoamericano 'latam')
// ==========================================

#[allow(dead_code)]
fn create_keyboard_card() -> (GtkBox, Rc<dyn Fn()>) {
    let card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-slider-card"])
        .spacing(6)
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();

    let icon_lbl = Label::builder()
        .label(t("control_center.kbd_card_title"))
        .css_classes(["cc-tile-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let input_cfg = malus_de_common::config::InputConfig::load();
    let active_lbl = Label::builder()
        .label(input_cfg.layout_display_name())
        .css_classes(["cc-tile-subtitle"])
        .build();

    header.append(&icon_lbl);
    header.append(&active_lbl);

    let pills_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .homogeneous(true)
        .build();

    let btn_latam = Button::builder()
        .css_classes(["cc-pill-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.kbd_latam_tooltip"))
        .build();
    btn_latam.set_child(Some(
        &Label::builder()
            .label(t("control_center.kbd_latam_label"))
            .css_classes(["cc-tile-subtitle"])
            .build(),
    ));

    let btn_es = Button::builder()
        .css_classes(["cc-pill-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.kbd_es_tooltip"))
        .build();
    btn_es.set_child(Some(
        &Label::builder()
            .label(t("control_center.kbd_es_label"))
            .css_classes(["cc-tile-subtitle"])
            .build(),
    ));

    let btn_us = Button::builder()
        .css_classes(["cc-pill-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.kbd_us_tooltip"))
        .build();
    btn_us.set_child(Some(
        &Label::builder()
            .label(t("control_center.kbd_us_label"))
            .css_classes(["cc-tile-subtitle"])
            .build(),
    ));

    pills_row.append(&btn_latam);
    pills_row.append(&btn_es);
    pills_row.append(&btn_us);

    card.append(&header);
    card.append(&pills_row);

    let b_latam = btn_latam.clone();
    let b_es = btn_es.clone();
    let b_us = btn_us.clone();
    let a_lbl = active_lbl.clone();

    let refresh: Rc<dyn Fn()> = Rc::new(move || {
        let cfg = malus_de_common::config::InputConfig::load();
        a_lbl.set_label(cfg.layout_display_name());
        b_latam.remove_css_class("cc-pill-btn-active");
        b_es.remove_css_class("cc-pill-btn-active");
        b_us.remove_css_class("cc-pill-btn-active");
        match cfg.keyboard_layout.as_str() {
            "latam" => b_latam.add_css_class("cc-pill-btn-active"),
            "es" => b_es.add_css_class("cc-pill-btn-active"),
            "us" => b_us.add_css_class("cc-pill-btn-active"),
            _ => b_latam.add_css_class("cc-pill-btn-active"),
        }
    });

    refresh();

    let apply_layout = |layout_code: &'static str, refresh_fn: Rc<dyn Fn()>| {
        move |_: &Button| {
            let mut cfg = malus_de_common::config::InputConfig::load();
            cfg.keyboard_layout = layout_code.to_string();
            cfg.keyboard_variant = String::new();
            let _ = cfg.save();
            let _ = malus_de_common::ipc::IpcClient::send_command(
                malus_de_common::ipc::IpcMessage::SetKeyboardLayout {
                    layout: layout_code.to_string(),
                    variant: String::new(),
                },
            );
            refresh_fn();
        }
    };

    btn_latam.connect_clicked(apply_layout("latam", refresh.clone()));
    btn_es.connect_clicked(apply_layout("es", refresh.clone()));
    btn_us.connect_clicked(apply_layout("us", refresh.clone()));

    (card, refresh)
}

// ==========================================
// Subvista 4: Disposición de Pantallas, Escalado Individual y Enlace 1:1 Pixel a Pixel
// ==========================================

#[allow(clippy::too_many_arguments)]
fn create_displays_subview(
    on_back: Rc<dyn Fn()>,
    popover: &Window,
    main_brightness_scale: &Scale,
    main_disp_pct: &Label,
    is_updating_brightness: &Rc<RefCell<bool>>,
    main_dark_btn: &Button,
    main_monitors_info: &Label,
    main_link_btn: &Button,
    main_link_lbl: &Label,
    main_master_slider: &Scale,
    main_master_val_lbl: &Label,
    is_updating_master_scale: &Rc<RefCell<bool>>,
) -> (GtkBox, Rc<dyn Fn()>) {
    let subview = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-subview", "cc-displays-subview"])
        .spacing(7)
        .build();

    // 1. Cabecera limpia estilo macOS Tahoe
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-subview-header"])
        .spacing(6)
        .build();

    let back_btn = Button::builder()
        .css_classes(["cc-back-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.back_to_cc"))
        .build();
    back_btn.set_child(Some(&Image::from_icon_name("go-previous-symbolic")));
    {
        back_btn.connect_clicked(move |_| {
            on_back();
        });
    }

    let title_lbl = Label::builder()
        .label(t("control_center.display_title"))
        .css_classes(["cc-subview-title"])
        .hexpand(true)
        .xalign(0.0)
        .build();

    let count_lbl = Label::builder()
        .label(t("control_center.displays_count_one"))
        .css_classes(["cc-display-value"])
        .valign(Align::Center)
        .build();

    header.append(&back_btn);
    header.append(&title_lbl);
    header.append(&count_lbl);
    subview.append(&header);

    // 2. Contenido desplazable acotado al ancho exacto del Centro de Control (con desvanecidos alfa en las orillas)
    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .overlay_scrolling(true)
        .max_content_height(430)
        .propagate_natural_height(true)
        .build();

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(7)
        .build();

    // --- BLOQUE 1: BRILLO ESTILO APPLE ---
    let bright_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-display-section"])
        .spacing(6)
        .build();

    let bright_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    bright_hdr.append(
        &Label::builder()
            .label(t("control_center.brightness_label"))
            .css_classes(["cc-display-label"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    let sub_bright_pct = Label::builder()
        .label("80%")
        .css_classes(["cc-display-value"])
        .build();
    bright_hdr.append(&sub_bright_pct);

    let bright_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .build();
    bright_row.append(
        &Image::builder()
            .icon_name("display-brightness-low-symbolic")
            .pixel_size(14)
            .css_classes(["cc-glass-slider-icon"])
            .build(),
    );
    let sub_bright_scale = Scale::with_range(Orientation::Horizontal, 5.0, 100.0, 1.0);
    disable_scale_scroll(&sub_bright_scale);
    sub_bright_scale.set_draw_value(false);
    sub_bright_scale.set_hexpand(true);
    sub_bright_scale.add_css_class("cc-tahoe-slider");
    bright_row.append(&sub_bright_scale);
    bright_row.append(
        &Image::builder()
            .icon_name("display-brightness-high-symbolic")
            .pixel_size(16)
            .css_classes(["cc-glass-slider-icon"])
            .build(),
    );

    bright_section.append(&bright_hdr);
    bright_section.append(&bright_row);
    content.append(&wrap_subview_squircle_card(&bright_section, 20.0, false));

    // --- BLOQUE 2: MODOS RÁPIDOS ESTILO MACOS (Modo oscuro · Night Shift · TrueSize 1:1) ---
    let make_quick_tile = |icon_name: &str, caption: &str, tooltip: &str| -> (Button, Label) {
        let btn = Button::builder()
            .css_classes(["cc-display-quick-tile"])
            .has_frame(false)
            .tooltip_text(tooltip)
            .build();
        let vbox = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(5)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        let circle = GtkBox::builder()
            .css_classes(["cc-display-quick-circle"])
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        circle.append(
            &Image::builder()
                .icon_name(icon_name)
                .pixel_size(15)
                .halign(Align::Center)
                .valign(Align::Center)
                .hexpand(true)
                .vexpand(true)
                .build(),
        );
        let lbl = Label::builder()
            .label(caption)
            .css_classes(["cc-display-quick-caption"])
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        vbox.append(&circle);
        vbox.append(&lbl);
        btn.set_child(Some(&vbox));
        apply_subview_squircle_button(&btn, 20.0, 7, 4, 6, 4, false);
        (btn, lbl)
    };

    let quick_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .homogeneous(true)
        .build();

    let (dark_tile_btn, _) = make_quick_tile(
        "dark-mode-symbolic",
        t("control_center.dark_mode_short"),
        t("control_center.dark_mode_quick_tooltip"),
    );
    let (night_tile_btn, _) = make_quick_tile(
        "night-light-symbolic",
        t("control_center.night_shift_short"),
        t("control_center.night_shift_tooltip"),
    );
    let (truesize_tile_btn, _) = make_quick_tile(
        "view-dual-symbolic",
        t("control_center.truesize_short"),
        t("control_center.truesize_tooltip"),
    );
    quick_row.append(&dark_tile_btn);
    quick_row.append(&night_tile_btn);
    quick_row.append(&truesize_tile_btn);
    content.append(&quick_row);

    // --- BLOQUE 3: DISPOSICIÓN DE PANTALLAS (solo si hay ≥2 monitores) ---
    let arrange_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-display-section"])
        .spacing(8)
        .build();

    let arrange_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    arrange_hdr.append(
        &Label::builder()
            .label(t("control_center.section_arrangement"))
            .css_classes(["cc-section-label"])
            .hexpand(true)
            .xalign(0.0)
            .valign(Align::Center)
            .build(),
    );
    let swap_order_btn = Button::builder()
        .css_classes(["cc-display-inline-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.swap_displays_tooltip"))
        .build();
    {
        let r = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .build();
        r.append(
            &Image::builder()
                .icon_name("object-flip-horizontal-symbolic")
                .pixel_size(12)
                .build(),
        );
        r.append(&Label::new(Some(t("control_center.swap_displays"))));
        swap_order_btn.set_child(Some(&r));
    }
    arrange_hdr.append(&swap_order_btn);
    arrange_section.append(&arrange_hdr);

    let make_monitor_chip = || -> (Button, Label, Label, Label) {
        let btn = Button::builder()
            .css_classes(["cc-display-chip"])
            .has_frame(false)
            .tooltip_text(t("control_center.monitor_chip_tooltip"))
            .build();
        let vbox = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .halign(Align::Fill)
            .build();
        let top = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(5)
            .build();
        top.append(
            &Image::builder()
                .icon_name("video-display-symbolic")
                .pixel_size(14)
                .css_classes(["cc-glass-slider-icon"])
                .build(),
        );
        let name_lbl = Label::builder()
            .css_classes(["cc-display-label"])
            .hexpand(true)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        top.append(&name_lbl);
        let res_lbl = Label::builder()
            .css_classes(["cc-display-value"])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let badge_lbl = Label::builder()
            .css_classes(["cc-display-chip-badge"])
            .xalign(0.0)
            .build();
        vbox.append(&top);
        vbox.append(&res_lbl);
        vbox.append(&badge_lbl);
        btn.set_child(Some(&vbox));
        apply_subview_squircle_button(&btn, 16.0, 8, 9, 8, 9, true);
        (btn, name_lbl, res_lbl, badge_lbl)
    };

    let chips_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .homogeneous(true)
        .build();
    let (left_chip_btn, left_chip_name, left_chip_res, left_chip_badge) = make_monitor_chip();
    let (right_chip_btn, right_chip_name, right_chip_res, right_chip_badge) = make_monitor_chip();
    chips_row.append(&left_chip_btn);
    chips_row.append(&right_chip_btn);
    arrange_section.append(&chips_row);

    // Control segmentado de alineación vertical (Arriba · Centro · Abajo · Escritorio)
    let align_seg = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-segmented-group"])
        .spacing(2)
        .homogeneous(true)
        .build();
    let align_top_btn = Button::builder()
        .label(t("control_center.align_top"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.align_top_tooltip"))
        .build();
    let align_center_btn = Button::builder()
        .label(t("control_center.align_center"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.align_center_tooltip"))
        .build();
    let align_bottom_btn = Button::builder()
        .label(t("control_center.align_bottom"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.align_bottom_tooltip"))
        .build();
    let align_desk_btn = Button::builder()
        .label(t("control_center.align_desk"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.align_desk_tooltip"))
        .build();
    align_seg.append(&align_top_btn);
    align_seg.append(&align_center_btn);
    align_seg.append(&align_bottom_btn);
    align_seg.append(&align_desk_btn);
    arrange_section.append(&wrap_subview_squircle_card(&align_seg, 12.0, true));

    // Ajuste fino vertical compacto
    let fine_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    let offset_lbl = Label::builder()
        .label(&tf("control_center.vertical_offset", &[("offset", "0")]))
        .css_classes(["cc-display-value"])
        .hexpand(true)
        .xalign(0.0)
        .build();
    let nudge_up_btn = Button::builder()
        .label("−50")
        .css_classes(["cc-display-inline-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.nudge_up_tooltip"))
        .build();
    let nudge_down_btn = Button::builder()
        .label("+50")
        .css_classes(["cc-display-inline-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.nudge_down_tooltip"))
        .build();
    fine_row.append(&offset_lbl);
    fine_row.append(&nudge_up_btn);
    fine_row.append(&nudge_down_btn);
    arrange_section.append(&fine_row);
    content.append(&wrap_subview_squircle_card(&arrange_section, 20.0, false));

    // --- BLOQUE 4: ESCALADO DE PANTALLAS ---
    let scale_section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["cc-display-section"])
        .spacing(8)
        .build();

    let scale_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    scale_hdr.append(
        &Label::builder()
            .label(t("control_center.section_scaling"))
            .css_classes(["cc-section-label"])
            .hexpand(true)
            .xalign(0.0)
            .build(),
    );
    let link_status_lbl = Label::builder()
        .label(t("control_center.truesize_short"))
        .css_classes(["cc-display-chip-badge"])
        .build();
    scale_hdr.append(&link_status_lbl);
    scale_section.append(&scale_hdr);

    // Selector segmentado de presets enlazados (visible en multi-monitor)
    let linked_presets_seg = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-segmented-group"])
        .spacing(2)
        .homogeneous(true)
        .build();
    let link_p1_btn = Button::builder()
        .label(t("control_center.preset_optimal"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.preset_optimal_tooltip"))
        .build();
    let link_p2_btn = Button::builder()
        .label(t("control_center.preset_more_space"))
        .css_classes(["cc-segmented-btn"])
        .has_frame(false)
        .tooltip_text(t("control_center.preset_more_space_tooltip"))
        .build();
    linked_presets_seg.append(&link_p1_btn);
    linked_presets_seg.append(&link_p2_btn);
    scale_section.append(&wrap_subview_squircle_card(&linked_presets_seg, 12.0, true));

    // Monitor 1
    let mon0_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .build();
    let mon0_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    let mon0_title = Label::builder()
        .label(t("control_center.display_1"))
        .css_classes(["cc-display-label"])
        .hexpand(true)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    let mon0_val_lbl = Label::builder()
        .label("171% · 2246×1263")
        .css_classes(["cc-display-value"])
        .build();
    mon0_hdr.append(&mon0_title);
    mon0_hdr.append(&mon0_val_lbl);

    let mon0_slider = Scale::with_range(Orientation::Horizontal, 100.0, 250.0, 5.0);
    disable_scale_scroll(&mon0_slider);
    mon0_slider.set_draw_value(false);
    mon0_slider.add_css_class("cc-tahoe-slider");

    let mon0_presets = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-segmented-group"])
        .spacing(2)
        .homogeneous(true)
        .build();
    let preset_scales_m0: [(&str, f64); 5] = [
        ("100%", 1.0),
        ("125%", 1.25),
        ("152%", 1.525),
        ("171%", 1.71),
        ("200%", 2.0),
    ];
    let mut mon0_preset_btns: Vec<(Button, f64)> = Vec::new();
    for &(pct_label, val) in &preset_scales_m0 {
        let p_btn = Button::builder()
            .css_classes(["cc-segmented-btn"])
            .label(pct_label)
            .has_frame(false)
            .build();
        mon0_presets.append(&p_btn);
        mon0_preset_btns.push((p_btn, val));
    }
    mon0_box.append(&mon0_hdr);
    mon0_box.append(&mon0_slider);
    mon0_box.append(&wrap_subview_squircle_card(&mon0_presets, 12.0, true));
    scale_section.append(&mon0_box);

    // Separador + Monitor 2
    let mon1_sep = Separator::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-display-sep"])
        .build();
    scale_section.append(&mon1_sep);

    let mon1_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .build();
    let mon1_hdr = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .build();
    let mon1_title = Label::builder()
        .label(t("control_center.display_2"))
        .css_classes(["cc-display-label"])
        .hexpand(true)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    let mon1_val_lbl = Label::builder()
        .label("150% · 2560×1440")
        .css_classes(["cc-display-value"])
        .build();
    mon1_hdr.append(&mon1_title);
    mon1_hdr.append(&mon1_val_lbl);

    let mon1_slider = Scale::with_range(Orientation::Horizontal, 100.0, 250.0, 5.0);
    disable_scale_scroll(&mon1_slider);
    mon1_slider.set_draw_value(false);
    mon1_slider.add_css_class("cc-tahoe-slider");

    let mon1_presets = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["cc-segmented-group"])
        .spacing(2)
        .homogeneous(true)
        .build();
    let preset_scales_m1: [(&str, f64); 5] = [
        ("100%", 1.0),
        ("125%", 1.25),
        ("133%", 1.333333),
        ("150%", 1.5),
        ("200%", 2.0),
    ];
    let mut mon1_preset_btns: Vec<(Button, f64)> = Vec::new();
    for &(pct_label, val) in &preset_scales_m1 {
        let p_btn = Button::builder()
            .css_classes(["cc-segmented-btn"])
            .label(pct_label)
            .has_frame(false)
            .build();
        mon1_presets.append(&p_btn);
        mon1_preset_btns.push((p_btn, val));
    }
    mon1_box.append(&mon1_hdr);
    mon1_box.append(&mon1_slider);
    mon1_box.append(&wrap_subview_squircle_card(&mon1_presets, 12.0, true));
    scale_section.append(&mon1_box);

    content.append(&wrap_subview_squircle_card(&scale_section, 20.0, false));
    scrolled.set_child(Some(&content));
    let scrolled_faded = wrap_scrolled_with_edge_fade(&scrolled, 26.0);
    subview.append(&scrolled_faded);

    // 3. Pie estilo macOS: acceso directo a Ajustes > Pantallas
    subview.append(
        &Separator::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["cc-display-sep"])
            .build(),
    );
    let open_settings_btn = Button::builder()
        .label(t("tray.display_settings"))
        .css_classes(["cc-footer-btn"])
        .has_frame(false)
        .halign(Align::Fill)
        .valign(Align::Center)
        .vexpand(false)
        .build();
    {
        let pop_c = popover.clone();
        open_settings_btn.connect_clicked(move |_| {
            pop_c.set_visible(false);
            let mut cmd = Command::new("malus-de-settings");
            cmd.args(["--panel", "displays"]);
            malus_de_common::config::set_cursor_environment(&mut cmd);
            let _ = cmd.spawn();
        });
    }
    subview.append(&open_settings_btn);

    // Estado interno
    let is_syncing = Rc::new(RefCell::new(false));
    let night_shift_active = Rc::new(Cell::new(false));
    let left_output_idx = Rc::new(Cell::new(0usize));
    let right_output_idx = Rc::new(Cell::new(1usize));

    let refresh_ui: Rc<dyn Fn()> = {
        let count_c = count_lbl.clone();
        let sb_scale = sub_bright_scale.clone();
        let sb_pct = sub_bright_pct.clone();
        let dark_btn_c = dark_tile_btn.clone();
        let night_btn_c = night_tile_btn.clone();
        let night_flag_c = night_shift_active.clone();
        let ts_btn_c = truesize_tile_btn.clone();
        let arr_sec = arrange_section.clone();
        let l_chip = left_chip_btn.clone();
        let l_name = left_chip_name.clone();
        let l_res = left_chip_res.clone();
        let l_badge = left_chip_badge.clone();
        let r_chip = right_chip_btn.clone();
        let r_name = right_chip_name.clone();
        let r_res = right_chip_res.clone();
        let r_badge = right_chip_badge.clone();
        let l_idx_cell = left_output_idx.clone();
        let r_idx_cell = right_output_idx.clone();
        let off_lbl = offset_lbl.clone();
        let a_top = align_top_btn.clone();
        let a_ctr = align_center_btn.clone();
        let a_bot = align_bottom_btn.clone();
        let a_dsk = align_desk_btn.clone();
        let lk_status = link_status_lbl.clone();
        let lk_seg = linked_presets_seg.clone();
        let l_p1 = link_p1_btn.clone();
        let l_p2 = link_p2_btn.clone();
        let m0_t = mon0_title.clone();
        let m0_v = mon0_val_lbl.clone();
        let m0_s = mon0_slider.clone();
        let m0_btns = mon0_preset_btns.clone();
        let m1_sep_c = mon1_sep.clone();
        let m1_box_c = mon1_box.clone();
        let m1_t = mon1_title.clone();
        let m1_v = mon1_val_lbl.clone();
        let m1_s = mon1_slider.clone();
        let m1_btns = mon1_preset_btns.clone();
        let main_info_c = main_monitors_info.clone();
        let main_l_btn_c = main_link_btn.clone();
        let main_l_lbl_c = main_link_lbl.clone();
        let main_ms_sld_c = main_master_slider.clone();
        let main_ms_val_c = main_master_val_lbl.clone();
        let is_upd_ms_c = is_updating_master_scale.clone();
        let sync_lock = is_syncing.clone();

        Rc::new(move || {
            let cfg = malus_de_common::config::DisplaysConfig::load();
            *sync_lock.borrow_mut() = true;

            let n_outs = cfg.outputs.len().max(1);
            let has_multi = cfg.outputs.len() > 1;
            count_c.set_label(&if n_outs == 1 {
                t("control_center.displays_count_one").to_string()
            } else {
                tf(
                    "control_center.displays_count_many",
                    &[("count", &n_outs.to_string())],
                )
            });

            // Brillo actual
            let b_val = cfg.brightness.clamp(5.0, 100.0);
            sb_scale.set_value(b_val);
            sb_pct.set_label(&format!("{}%", b_val.round() as i32));

            // Estado visual de Modo Oscuro
            if malus_de_common::config::is_dark_mode_active() {
                dark_btn_c.add_css_class("cc-quick-active");
            } else {
                dark_btn_c.remove_css_class("cc-quick-active");
            }

            // Estado visual de Night Shift (consulta asíncrona sin bloquear UI)
            {
                let nb = night_btn_c.clone();
                let nf = night_flag_c.clone();
                glib::MainContext::default().spawn_local(async move {
                    let enabled = BrightnessService::get_night_shift().await;
                    nf.set(enabled);
                    if enabled {
                        nb.add_css_class("cc-quick-warm");
                    } else {
                        nb.remove_css_class("cc-quick-warm");
                    }
                });
            }

            ts_btn_c.set_visible(has_multi);
            arr_sec.set_visible(has_multi);
            lk_seg.set_visible(has_multi);
            m1_sep_c.set_visible(has_multi);
            m1_box_c.set_visible(has_multi);

            // Disposición visual izquierda / derecha
            let mut sorted: Vec<_> = cfg.outputs.iter().enumerate().collect();
            sorted.sort_by_key(|(_, o)| o.x);

            if let Some(&(idx0, left_o)) = sorted.first() {
                l_idx_cell.set(idx0);
                let (lw, lh) = left_o.logical_size();
                let display_name = if left_o.name.trim().is_empty() {
                    left_o.connector.clone()
                } else {
                    left_o.name.clone()
                };
                l_name.set_label(&display_name);
                l_res.set_label(&format!("{}×{} · {:.0}%", lw, lh, left_o.scale * 100.0));
                if left_o.primary {
                    l_chip.add_css_class("cc-display-chip-primary");
                    l_badge.set_label(t("control_center.badge_primary_left"));
                } else {
                    l_chip.remove_css_class("cc-display-chip-primary");
                    l_badge.set_label(t("control_center.badge_left"));
                }
            }

            if let Some(&(idx1, right_o)) = sorted.get(1) {
                r_idx_cell.set(idx1);
                let (rw, rh) = right_o.logical_size();
                let display_name = if right_o.name.trim().is_empty() {
                    right_o.connector.clone()
                } else {
                    right_o.name.clone()
                };
                r_name.set_label(&display_name);
                r_res.set_label(&format!("{}×{} · {:.0}%", rw, rh, right_o.scale * 100.0));
                if right_o.primary {
                    r_chip.add_css_class("cc-display-chip-primary");
                    r_badge.set_label(t("control_center.badge_primary_right"));
                } else {
                    r_chip.remove_css_class("cc-display-chip-primary");
                    r_badge.set_label(t("control_center.badge_right"));
                }

                // Desplazamiento vertical y resaltado de alineación activa
                let dy = right_o.y - sorted.first().map(|(_, o)| o.y).unwrap_or(0);
                off_lbl.set_label(&tf(
                    "control_center.vertical_offset",
                    &[("offset", &format!("{dy:+}"))],
                ));
                let (_, lh) = sorted.first().map(|(_, o)| o.logical_size()).unwrap_or((0, 0));
                let diff_h = lh - rh;
                for b in [&a_top, &a_ctr, &a_bot, &a_dsk] {
                    b.remove_css_class("cc-segmented-btn-active");
                }
                if dy == 0 {
                    a_top.add_css_class("cc-segmented-btn-active");
                } else if (dy - diff_h / 2).abs() <= 4 {
                    a_ctr.add_css_class("cc-segmented-btn-active");
                } else if (dy - diff_h).abs() <= 4 {
                    a_bot.add_css_class("cc-segmented-btn-active");
                } else if (dy - 519).abs() <= 8 {
                    a_dsk.add_css_class("cc-segmented-btn-active");
                }
            }

            // Estado TrueSize 1:1
            if cfg.linked_physical_1to1 {
                ts_btn_c.add_css_class("cc-quick-active");
                lk_status.set_label(t("control_center.truesize_short"));
                lk_status.set_visible(has_multi);
                main_l_btn_c.add_css_class("cc-pill-btn-active");
                main_l_lbl_c.set_label(t("control_center.truesize_short"));
            } else {
                ts_btn_c.remove_css_class("cc-quick-active");
                lk_status.set_label(t("control_center.truesize_independent"));
                lk_status.set_visible(has_multi);
                main_l_btn_c.remove_css_class("cc-pill-btn-active");
                main_l_lbl_c.set_label(t("control_center.truesize_free_label"));
            }

            let curr_preset = cfg.current_linked_preset();
            if curr_preset == Some(1) {
                l_p1.add_css_class("cc-segmented-btn-active");
                l_p2.remove_css_class("cc-segmented-btn-active");
            } else if curr_preset == Some(2) {
                l_p2.add_css_class("cc-segmented-btn-active");
                l_p1.remove_css_class("cc-segmented-btn-active");
            } else {
                l_p1.remove_css_class("cc-segmented-btn-active");
                l_p2.remove_css_class("cc-segmented-btn-active");
            }

            // Monitor 1
            if let Some(o0) = cfg.outputs.first() {
                let (w0, h0) = o0.logical_size();
                let name = if o0.name.trim().is_empty() {
                    o0.connector.clone()
                } else {
                    o0.name.clone()
                };
                m0_t.set_label(&name);
                m0_v.set_label(&format!("{:.0}% · {}×{}", o0.scale * 100.0, w0, h0));
                m0_s.set_value((o0.scale * 100.0).clamp(100.0, 250.0));
                for (btn, target) in &m0_btns {
                    if (o0.scale - *target).abs() < 0.02 {
                        btn.add_css_class("cc-segmented-btn-active");
                    } else {
                        btn.remove_css_class("cc-segmented-btn-active");
                    }
                }
            }

            // Monitor 2
            if let Some(o1) = cfg.outputs.get(1) {
                let (w1, h1) = o1.logical_size();
                let name = if o1.name.trim().is_empty() {
                    o1.connector.clone()
                } else {
                    o1.name.clone()
                };
                m1_t.set_label(&name);
                m1_v.set_label(&format!("{:.0}% · {}×{}", o1.scale * 100.0, w1, h1));
                m1_s.set_value((o1.scale * 100.0).clamp(100.0, 250.0));
                for (btn, target) in &m1_btns {
                    if (o1.scale - *target).abs() < 0.02 {
                        btn.add_css_class("cc-segmented-btn-active");
                    } else {
                        btn.remove_css_class("cc-segmented-btn-active");
                    }
                }
            }

            // Sincronizar tarjeta principal
            *is_upd_ms_c.borrow_mut() = true;
            main_ms_sld_c.set_value((cfg.master_scale * 100.0).clamp(100.0, 250.0));
            *is_upd_ms_c.borrow_mut() = false;
            main_ms_val_c.set_label(&format!("{:.1}%", cfg.master_scale * 100.0));
            main_info_c.set_label(&format_monitors_summary(&cfg));

            *sync_lock.borrow_mut() = false;
        })
    };

    refresh_ui();

    // Sincronizar brillo desde la subvista hacia el sistema y el slider principal
    {
        let sync_b = is_syncing.clone();
        let main_b_lock = is_updating_brightness.clone();
        let main_b_scale = main_brightness_scale.clone();
        let main_b_lbl = main_disp_pct.clone();
        let sub_b_lbl = sub_bright_pct;
        sub_bright_scale.connect_value_changed(move |sc| {
            if *sync_b.borrow() {
                return;
            }
            let val = sc.value().clamp(5.0, 100.0);
            let txt = format!("{}%", val.round() as i32);
            sub_b_lbl.set_label(&txt);
            *main_b_lock.borrow_mut() = true;
            main_b_scale.set_value(val);
            main_b_lbl.set_label(&txt);
            *main_b_lock.borrow_mut() = false;
            BrightnessService::set_brightness(val);
        });
    }

    // Modo oscuro rápido
    {
        let main_dark_c = main_dark_btn.clone();
        let rf_c = refresh_ui.clone();
        dark_tile_btn.connect_clicked(move |_| {
            main_dark_c.emit_clicked();
            let rf_later = rf_c.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                rf_later();
            });
        });
    }

    // Night Shift rápido
    {
        let nf = night_shift_active;
        let nb = night_tile_btn.clone();
        night_tile_btn.connect_clicked(move |_| {
            let next = !nf.get();
            nf.set(next);
            BrightnessService::set_night_shift(next);
            if next {
                nb.add_css_class("cc-quick-warm");
            } else {
                nb.remove_css_class("cc-quick-warm");
            }
        });
    }

    let ref_map = refresh_ui.clone();
    subview.connect_map(move |_| {
        ref_map();
    });
    if let Some(display) = gtk4::gdk::Display::default() {
        let ref_mon = refresh_ui.clone();
        display.monitors().connect_items_changed(move |_, _, _, _| {
            let ref_later = ref_mon.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                ref_later();
            });
        });
    }
    if let Ok(home) = std::env::var("HOME") {
        let toml_path = std::path::PathBuf::from(home).join(".config/malus-de/monitors.toml");
        if let Ok(file_mon) = gtk4::gio::File::for_path(toml_path).monitor_file(
            gtk4::gio::FileMonitorFlags::NONE,
            gtk4::gio::Cancellable::NONE,
        ) {
            let ref_file = refresh_ui.clone();
            file_mon.connect_changed(move |_, _, _, ev| {
                if matches!(
                    ev,
                    gtk4::gio::FileMonitorEvent::Changed
                        | gtk4::gio::FileMonitorEvent::Created
                        | gtk4::gio::FileMonitorEvent::ChangesDoneHint
                ) {
                    ref_file();
                }
            });
            Box::leak(Box::new(file_mon));
        }
    }

    let apply_and_notify = |cfg: malus_de_common::config::DisplaysConfig, ref_fn: &Rc<dyn Fn()>| {
        let _ = cfg.save();
        let _ = malus_de_common::ipc::IpcClient::send_command(
            malus_de_common::ipc::IpcMessage::ReloadDisplaysConfig,
        );
        ref_fn();
    };

    // Clic en tarjeta de monitor izquierdo o derecho -> marcar como principal
    {
        let ref_c = refresh_ui.clone();
        let idx_c = left_output_idx;
        left_chip_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            let target = idx_c.get();
            if target < cfg.outputs.len() {
                cfg.set_primary_output(target);
                apply_and_notify(cfg, &ref_c);
            }
        });
    }
    {
        let ref_c = refresh_ui.clone();
        let idx_c = right_output_idx;
        right_chip_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            let target = idx_c.get();
            if target < cfg.outputs.len() {
                cfg.set_primary_output(target);
                apply_and_notify(cfg, &ref_c);
            }
        });
    }

    // Invertir orden izquierda <-> derecha
    {
        let ref_swap = refresh_ui.clone();
        swap_order_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.swap_horizontal_order();
            apply_and_notify(cfg, &ref_swap);
        });
    }

    // Alineación vertical
    for (btn, mode) in [
        (&align_top_btn, "top"),
        (&align_center_btn, "center"),
        (&align_bottom_btn, "bottom"),
        (&align_desk_btn, "desk"),
    ] {
        let ref_align = refresh_ui.clone();
        let mode_str = mode.to_string();
        btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.set_vertical_alignment(&mode_str);
            apply_and_notify(cfg, &ref_align);
        });
    }

    // Ajuste fino vertical (-50 / +50 px)
    {
        let ref_up = refresh_ui.clone();
        nudge_up_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            let target_idx = if cfg.outputs.len() > 1 { 1 } else { 0 };
            cfg.adjust_vertical_offset(target_idx, -50);
            apply_and_notify(cfg, &ref_up);
        });
    }
    {
        let ref_down = refresh_ui.clone();
        nudge_down_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            let target_idx = if cfg.outputs.len() > 1 { 1 } else { 0 };
            cfg.adjust_vertical_offset(target_idx, 50);
            apply_and_notify(cfg, &ref_down);
        });
    }

    // TrueSize 1:1 toggle
    {
        let ref_link = refresh_ui.clone();
        truesize_tile_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.linked_physical_1to1 = !cfg.linked_physical_1to1;
            if cfg.linked_physical_1to1 {
                if cfg.current_linked_preset().is_none() {
                    cfg.apply_linked_preset(1);
                } else {
                    cfg.apply_1to1_link();
                }
            } else {
                cfg.recalculate_layout();
            }
            apply_and_notify(cfg, &ref_link);
        });
    }

    // Presets enlazados 1 y 2
    {
        let ref_lp1 = refresh_ui.clone();
        link_p1_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.apply_linked_preset(1);
            apply_and_notify(cfg, &ref_lp1);
        });
    }
    {
        let ref_lp2 = refresh_ui.clone();
        link_p2_btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.apply_linked_preset(2);
            apply_and_notify(cfg, &ref_lp2);
        });
    }

    // Monitor 1 slider & presets
    {
        let sync_m0 = is_syncing.clone();
        let ref_m0 = refresh_ui.clone();
        mon0_slider.connect_value_changed(move |sld| {
            if *sync_m0.borrow() {
                return;
            }
            let pct = (sld.value() / 2.5).round() * 2.5;
            let new_scale = (pct / 100.0).clamp(0.5, 3.0);
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.set_output_scale_independent(0, new_scale);
            apply_and_notify(cfg, &ref_m0);
        });
    }
    for (btn, target_scale) in mon0_preset_btns {
        let ref_p0 = refresh_ui.clone();
        btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.set_output_scale_independent(0, target_scale);
            apply_and_notify(cfg, &ref_p0);
        });
    }

    // Monitor 2 slider & presets
    {
        let sync_m1 = is_syncing.clone();
        let ref_m1 = refresh_ui.clone();
        mon1_slider.connect_value_changed(move |sld| {
            if *sync_m1.borrow() {
                return;
            }
            let pct = (sld.value() / 2.5).round() * 2.5;
            let new_scale = (pct / 100.0).clamp(0.5, 3.0);
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.set_output_scale_independent(1, new_scale);
            apply_and_notify(cfg, &ref_m1);
        });
    }
    for (btn, target_scale) in mon1_preset_btns {
        let ref_p1 = refresh_ui.clone();
        btn.connect_clicked(move |_| {
            let mut cfg = malus_de_common::config::DisplaysConfig::load();
            cfg.set_output_scale_independent(1, target_scale);
            apply_and_notify(cfg, &ref_p1);
        });
    }

    (subview, refresh_ui)
}

fn clip_glass_region_to_window(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    win_w: i32,
    win_h: i32,
    radius: f32,
    is_capsule: bool,
) -> Option<GlassRegion> {
    let mut x0 = x.round() as i32;
    let mut y0 = y.round() as i32;
    let mut x1 = (x + w).round() as i32;
    let mut y1 = (y + h).round() as i32;

    if win_w > 0 && win_h > 0 {
        x0 = x0.clamp(0, win_w);
        y0 = y0.clamp(0, win_h);
        x1 = x1.clamp(0, win_w);
        y1 = y1.clamp(0, win_h);
    }

    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw < 8 || rh < 8 {
        return None;
    }

    let r = if is_capsule {
        (rh as f32 * 0.5).min(rw as f32 * 0.5)
    } else {
        radius
    };

    Some(GlassRegion {
        x: x0,
        y: y0,
        width: rw,
        height: rh,
        radius: r,
        is_capsule,
        exponent: None,
    })
}

fn glass_regions_equal(a: &[GlassRegion], b: &[GlassRegion]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(lhs, rhs)| {
            lhs.x == rhs.x
                && lhs.y == rhs.y
                && lhs.width == rhs.width
                && lhs.height == rhs.height
                && (lhs.radius - rhs.radius).abs() < 0.05
                && lhs.is_capsule == rhs.is_capsule
        })
}

#[derive(Debug, Clone, Copy)]
struct TileSlideAnim {
    start_dx: f64,
    start_dy: f64,
    started_at: std::time::Instant,
    duration: std::time::Duration,
}

/// Calcula el desplazamiento `(dx, dy)` actual de una animación FLIP (cubic ease-out)
/// o devuelve `None` cuando la transición ya concluyó.
fn tile_slide_anim_offset(anim: &TileSlideAnim, now: std::time::Instant) -> Option<(f64, f64)> {
    let total = anim.duration.as_secs_f64();
    if total <= 0.0 {
        return None;
    }
    let t = (now.saturating_duration_since(anim.started_at).as_secs_f64() / total).clamp(0.0, 1.0);
    if t >= 1.0 {
        return None;
    }
    let ease = 1.0 - (1.0 - t).powi(3);
    let rem = 1.0 - ease;
    Some((anim.start_dx * rem, anim.start_dy * rem))
}

fn build_tile_anims_css(
    anims: &HashMap<ControlWidgetKind, TileSlideAnim>,
    now: std::time::Instant,
) -> String {
    let mut css = String::new();
    for (&kind, anim) in anims {
        if let Some((dx, dy)) = tile_slide_anim_offset(anim, now) {
            use std::fmt::Write as _;
            let _ = writeln!(
                css,
                ".cc-tile-anim-{} {{ transform: translate({:.2}px, {:.2}px); }}",
                kind.id(),
                dx,
                dy
            );
        }
    }
    css
}

/// Calcula el tamaño en píxeles `(width, height)` del hueco destino de un control según su `col_span × row_span`.
fn drag_target_span_size(col_span: u8, row_span: u8, cell: i32, spacing: i32) -> (i32, i32) {
    let cs = col_span.max(1) as i32;
    let rs = row_span.max(1) as i32;
    let w = cs * cell + (cs - 1) * spacing;
    let h = rs * cell + (rs - 1) * spacing;
    (w, h)
}

/// Convierte coordenadas locales `(x, y)` dentro del `Grid` del Centro de Control
/// en la celda `(col, row)` correspondiente, acotada al tamaño actual de la rejilla.
fn grid_cell_from_point(x: f64, y: f64, cell: i32, spacing: i32, total_rows: u8) -> (u8, u8) {
    let stride = (cell.max(1) + spacing.max(0)) as f64;
    let max_col = ControlCenterConfig::GRID_COLS.saturating_sub(1) as i32;
    let max_row = total_rows.saturating_sub(1) as i32;
    let col = (x.max(0.0) / stride).floor() as i32;
    let row = (y.max(0.0) / stride).floor() as i32;
    (col.clamp(0, max_col) as u8, row.clamp(0, max_row) as u8)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct MorphRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl MorphRect {
    fn lerp(self, dst: Self, t: f64) -> Self {
        Self {
            x: self.x + (dst.x - self.x) * t,
            y: self.y + (dst.y - self.y) * t,
            w: self.w + (dst.w - self.w) * t,
            h: self.h + (dst.h - self.h) * t,
        }
    }

    fn center(self) -> (f64, f64) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

fn morph_ease_out_cubic(t: f64) -> f64 {
    let u = t.clamp(0.0, 1.0);
    1.0 - (1.0 - u).powi(3)
}

/// Mapea un rectángulo medido en una ventana anclada al borde superior derecho (`old_win_w`)
/// al sistema de coordenadas de un lienzo común (`canvas_w`) sin desplazar su posición en pantalla.
fn morph_shift_for_right_anchor(rect: MorphRect, old_win_w: f64, canvas_w: f64) -> MorphRect {
    MorphRect {
        x: rect.x + (canvas_w - old_win_w),
        ..rect
    }
}

#[derive(Debug, Clone, Copy)]
struct MorphVisualFrame {
    rect: MorphRect,
    radius: f64,
    exponent: f64,
    is_capsule_blur: bool,
    backdrop_alpha: f64,
    backdrop_scale: f64,
    widget_alpha: f64,
    subview_alpha: f64,
    subview_dx: f64,
    subview_dy: f64,
    subview_scale: f64,
}

/// Calcula la geometría y opacidades del fotograma `t ∈ [0.0, 1.0]` durante la animación *morph*
/// de expansión (`opening = true`) o contracción inversa (`opening = false`) entre un widget y su subvista.
fn compute_morph_frame(
    src_rect: MorphRect,
    dst_rect: MorphRect,
    src_radius: f64,
    dst_radius: f64,
    src_is_circle: bool,
    t: f64,
    opening: bool,
) -> MorphVisualFrame {
    let u = t.clamp(0.0, 1.0);
    let ease = morph_ease_out_cubic(u);
    let p = if opening { ease } else { 1.0 - ease };
    let rect = src_rect.lerp(dst_rect, p);
    let eff_src_r = if src_is_circle {
        (src_rect.w * 0.5).min(src_rect.h * 0.5)
    } else {
        src_radius.min(src_rect.w * 0.5).min(src_rect.h * 0.5)
    };
    let radius = eff_src_r + (dst_radius - eff_src_r) * p;
    let src_exp = if src_is_circle { 2.0 } else { 4.2 };
    let exponent = src_exp + (4.2 - src_exp) * p;
    let is_capsule_blur = src_is_circle && p < 0.25;

    let (backdrop_alpha, backdrop_scale, widget_alpha, subview_alpha) = if opening {
        let bd = (1.0 - (u / 0.42).min(1.0)).powi(2);
        let bd_sc = 1.0 - 0.04 * (u / 0.45).min(1.0);
        let wa = (1.0 - (u / 0.34).min(1.0)).powi(2);
        let sa = ((u - 0.20) / 0.72).clamp(0.0, 1.0);
        (bd, bd_sc, wa, sa)
    } else {
        let bd = ((u - 0.28) / 0.72).clamp(0.0, 1.0);
        let bd_sc = 0.96 + 0.04 * bd;
        let wa = ((u - 0.46) / 0.54).clamp(0.0, 1.0);
        let sa = (1.0 - (u / 0.36).min(1.0)).powi(2);
        (bd, bd_sc, wa, sa)
    };

    let (cur_cx, cur_cy) = rect.center();
    let (dst_cx, dst_cy) = dst_rect.center();
    let subview_dx = (cur_cx - dst_cx) * 0.35;
    let subview_dy = (cur_cy - dst_cy) * 0.35;
    let subview_scale = 0.92 + 0.08 * p;

    MorphVisualFrame {
        rect,
        radius,
        exponent,
        is_capsule_blur,
        backdrop_alpha,
        backdrop_scale,
        widget_alpha,
        subview_alpha,
        subview_dx,
        subview_dy,
        subview_scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morph_right_anchor_compensation_preserves_screen_position() {
        // Ventana principal (308 px) expandida a lienzo común (334 px) anclada al borde derecho
        let src = MorphRect {
            x: 8.0,
            y: 380.0,
            w: 292.0,
            h: 64.0,
        };
        let shifted = morph_shift_for_right_anchor(src, 308.0, 334.0);
        assert!((shifted.x - 34.0).abs() < 0.01);
        assert!((shifted.y - 380.0).abs() < 0.01);
        // Distancia al borde derecho idéntica en ambos anchos (308 - 300 == 334 - 326 == 8 px)
        assert!(((308.0 - (src.x + src.w)) - (334.0 - (shifted.x + shifted.w))).abs() < 0.01);
    }

    #[test]
    fn morph_frame_interpolates_circle_to_squircle_open_and_close_smoothly() {
        let src = MorphRect {
            x: 262.0,
            y: 152.0,
            w: 64.0,
            h: 64.0,
        };
        let dst = MorphRect {
            x: 8.0,
            y: 0.0,
            w: 318.0,
            h: 360.0,
        };

        let open_start = compute_morph_frame(src, dst, 44.0, 32.0, true, 0.0, true);
        assert_eq!(open_start.rect, src);
        assert!((open_start.exponent - 2.0).abs() < 0.001);
        assert!(open_start.is_capsule_blur);
        assert!((open_start.widget_alpha - 1.0).abs() < 0.001);
        assert!((open_start.subview_alpha - 0.0).abs() < 0.001);

        let open_end = compute_morph_frame(src, dst, 44.0, 32.0, true, 1.0, true);
        assert_eq!(open_end.rect, dst);
        assert!((open_end.exponent - 4.2).abs() < 0.001);
        assert!(!open_end.is_capsule_blur);
        assert!((open_end.widget_alpha - 0.0).abs() < 0.001);
        assert!((open_end.subview_alpha - 1.0).abs() < 0.001);
        assert!((open_end.subview_dx).abs() < 0.001);
        assert!((open_end.subview_dy).abs() < 0.001);

        let close_start = compute_morph_frame(src, dst, 44.0, 32.0, true, 0.0, false);
        assert_eq!(close_start.rect, dst);
        assert!((close_start.subview_alpha - 1.0).abs() < 0.001);
        assert!((close_start.widget_alpha - 0.0).abs() < 0.001);

        let close_end = compute_morph_frame(src, dst, 44.0, 32.0, true, 1.0, false);
        assert_eq!(close_end.rect, src);
        assert!((close_end.exponent - 2.0).abs() < 0.001);
        assert!((close_end.widget_alpha - 1.0).abs() < 0.001);
        assert!((close_end.backdrop_alpha - 1.0).abs() < 0.001);
    }

    #[test]
    fn drag_target_span_size_matches_single_double_quad_and_full_footprints() {
        assert_eq!(drag_target_span_size(1, 1, 64, 12), (64, 64));
        assert_eq!(drag_target_span_size(2, 1, 64, 12), (140, 64));
        assert_eq!(drag_target_span_size(2, 2, 64, 12), (140, 140));
        assert_eq!(drag_target_span_size(4, 1, 64, 12), (292, 64));
    }

    #[test]
    fn tile_slide_anim_eases_out_smoothly_and_finishes() {
        let start = std::time::Instant::now();
        let anim = TileSlideAnim {
            start_dx: 76.0,
            start_dy: -76.0,
            started_at: start,
            duration: std::time::Duration::from_millis(220),
        };
        let (dx0, dy0) = tile_slide_anim_offset(&anim, start).expect("activo en t=0");
        assert!((dx0 - 76.0).abs() < 0.01);
        assert!((dy0 + 76.0).abs() < 0.01);

        let mid = start + std::time::Duration::from_millis(110);
        let (dxm, dym) = tile_slide_anim_offset(&anim, mid).expect("activo en t=0.5");
        assert!(dxm > 0.0 && dxm < 20.0, "ease-out cúbico debe estar cerca del destino: {dxm}");
        assert!(dym < 0.0 && dym > -20.0);

        let end = start + std::time::Duration::from_millis(220);
        assert!(tile_slide_anim_offset(&anim, end).is_none());
    }

    #[test]
    fn grid_cell_from_point_maps_coordinates_and_clamps_bounds() {
        // cell = 64, spacing = 12 -> stride = 76
        assert_eq!(grid_cell_from_point(10.0, 10.0, 64, 12, 8), (0, 0));
        assert_eq!(grid_cell_from_point(80.0, 10.0, 64, 12, 8), (1, 0));
        assert_eq!(grid_cell_from_point(160.0, 80.0, 64, 12, 8), (2, 1));
        assert_eq!(grid_cell_from_point(240.0, 470.0, 64, 12, 8), (3, 6));
        // Bordes negativos y fuera de rango se acotan con seguridad
        assert_eq!(grid_cell_from_point(-20.0, -5.0, 64, 12, 8), (0, 0));
        assert_eq!(grid_cell_from_point(999.0, 999.0, 64, 12, 8), (3, 7));
    }

    #[test]
    fn clips_sliding_glass_regions_to_window_and_deduplicates_cleanly() {
        // Región parcialmente deslizada fuera del borde izquierdo durante SlideLeftRight
        let clipped = clip_glass_region_to_window(-40.0, 12.0, 150.0, 70.0, 340, 480, 26.0, false)
            .expect("debe recortar la porción visible");
        assert_eq!(clipped.x, 0);
        assert_eq!(clipped.y, 12);
        assert_eq!(clipped.width, 110);
        assert_eq!(clipped.height, 70);

        // Región completamente fuera de la ventana -> descartada
        assert!(clip_glass_region_to_window(-200.0, 12.0, 150.0, 70.0, 340, 480, 26.0, false).is_none());

        // Deduplicación exacta
        let a = vec![clipped.clone()];
        let b = vec![clipped];
        assert!(glass_regions_equal(&a, &b));
    }
}

#[cfg(test)]
mod cc_reveal_tests {
    use super::*;

    #[test]
    fn open_reveals_backdrop_then_content_then_lens() {
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 80.0);
        assert!(r.backdrop > 0.9 && r.content == 0.0 && r.glass > 0.1 && r.lens < 0.2 && !done);
        let (r, _) = cc_reveal_at(true, CcReveal::HIDDEN, 220.0);
        assert!(r.glass > 0.5 && r.content < 0.3);
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 400.0);
        assert!(done && r == CcReveal::SHOWN);
    }

    #[test]
    fn close_hides_content_before_lens() {
        let (r, _) = cc_reveal_at(false, CcReveal::SHOWN, 50.0);
        assert!(r.content < 0.2 && r.lens > 0.5 && r.glass > 0.5);
        let (r, done) = cc_reveal_at(false, CcReveal::SHOWN, 260.0);
        assert!(done && r == CcReveal::HIDDEN);
    }

    #[test]
    fn reversing_mid_close_resumes_from_current_state() {
        let (mid, _) = cc_reveal_at(false, CcReveal::SHOWN, 50.0);
        let (r, _) = cc_reveal_at(true, mid, 0.0);
        assert_eq!(r, mid);
        let (r, done) = cc_reveal_at(true, mid, 450.0);
        assert!(done && r == CcReveal::SHOWN);
    }
}

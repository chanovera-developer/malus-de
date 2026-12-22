use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropTarget, EventControllerKey, GestureClick, Grid, Image, Label,
    Orientation, Overlay, Scale, Stack, StackTransitionType, ToggleButton, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{ControlCenterConfig, ControlWidgetKind};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{GlassRegion, IpcClient, IpcMessage};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::info;

use crate::services::audio::{AudioService, MprisService};
use crate::services::bluetooth::BluetoothService;
use crate::services::brightness::BrightnessService;
use crate::services::network::NetworkService;
use crate::ui::cc_canvas::{
    spring, CcCanvas, MorphFrame, MorphRect, MorphValues, PanelParts, CC_CANVAS_WIDTH,
    MORPH_TOTAL_MS,
};
use crate::ui::cc_dnd::{
    active_drag_payload, apply_glass_fill_button, attach_drag_source_with_preview, glass_anim,
    set_glass_notify, unpin_widget_from_tray, DragPayload, GlassShape,
};
use crate::ui::cc_glyphs::Glyph;
use crate::ui::cc_subviews::{self as subviews, focus_icon, Subview};
use crate::ui::cc_tiles::{
    display_tile, media_tile, recording_pill, sound_tile, ButtonTile, CircleTile, ConnTile, SoundTile,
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
    /// Reenvía ya las regiones de cristal, si cambiaron.
    send_glass: Rc<dyn Fn()>,
    rebuild_grid: Rc<dyn Fn()>,
    refresh_all: Rc<dyn Fn()>,
    set_tiling_state: Rc<dyn Fn(bool)>,
    sync_theme_fn: Rc<dyn Fn(bool)>,
    set_edit_mode_fn: Rc<dyn Fn(bool)>,
    /// Hay un submenú abierto (o abriéndose).
    subview_open: Rc<Cell<bool>>,
    /// Vuelve del submenú a la rejilla.
    close_subview: Rc<dyn Fn()>,
    /// Botón «Editar controles»: aparece un poco después que el resto.
    edit_btn: Button,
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
    /// Presencia del telón según el morph (`0` con un submenú abierto).
    static CC_MORPH_VEIL: Cell<f64> = const { Cell::new(1.0) };
    /// Aparición del botón «Editar controles» respecto al resto de tarjetas al abrir.
    static CC_EDIT_REVEAL: Cell<f64> = const { Cell::new(1.0) };
    /// Fin del Enfoque con duración.
    static CC_FOCUS_CHANGED: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    static CC_FOCUS_TIMER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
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

/// Con un submenú abierto, vuelve a la rejilla y devuelve `true`; si no, no hace nada.
pub fn return_from_submenu() -> bool {
    let close = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|rt| rt.is_open && rt.subview_open.get())
            .map(|rt| rt.close_subview.clone())
    });
    let Some(close) = close else {
        return false;
    };
    close();
    true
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
pub(super) const CC_CELL_SIZE: i32 = 64;
/// Separación uniforme entre columnas y filas del Centro de Control.
const CC_GRID_SPACING: i32 = 12;
/// Ancho de los módulos de 2 columnas (`2 × 64 + 12 = 140 px`).
pub(super) const CC_PILL_WIDTH: i32 = CC_CELL_SIZE * 2 + CC_GRID_SPACING;
/// Ancho total de los módulos de 4 columnas y la cuadrícula (`4 × 64 + 3 × 12 = 292 px`).
pub(super) const CC_FULL_WIDTH: i32 = CC_CELL_SIZE * 4 + CC_GRID_SPACING * 3;

/// Separación del Centro de Control por debajo de la barra de menús: la de los paneles, que
/// empiezan 4 pt más arriba que la rejilla y sobresalen de ella 10 pt a la izquierda y 6 a la
/// derecha.
const CC_TOP_MARGIN: i32 = 6;
const CC_GRID_TOP: i32 = 4;
const CC_GRID_LEFT: i32 = 10;
const CC_GRID_RIGHT: i32 = CC_CANVAS_WIDTH - CC_GRID_LEFT - CC_FULL_WIDTH;
/// Aire bajo «Editar controles».
const CC_GRID_BOTTOM: i32 = 4;
/// Separación de los paneles respecto al borde derecho de la pantalla.
const CC_RIGHT_MARGIN: i32 = 8;
/// Lo que crece una tarjeta por cada lado mientras se pulsa.
const CC_PRESS_GROW: f64 = 1.5;

// Aparición, medida en macOS: el telón entra casi de golpe, el cristal 20 ms después con un muelle
// de respuesta 0,25 s, el contenido otros 20 ms más tarde y «Editar controles» el último. Nada se
// mueve ni cambia de tamaño. Cerrar es prácticamente instantáneo.
const CC_REVEAL_OMEGA: f64 = 25.0;
/// Ventaja con la que arranca el telón: en el primer fotograma ya va por el 70 %.
const CC_OPEN_BACKDROP_LEAD_MS: f64 = 98.0;
const CC_OPEN_GLASS_DELAY_MS: f64 = 20.0;
const CC_OPEN_CONTENT_DELAY_MS: f64 = 40.0;
const CC_OPEN_EDIT_DELAY_MS: f64 = 55.0;
const CC_OPEN_EDIT_OMEGA: f64 = 21.5;
const CC_OPEN_TOTAL_MS: f64 = 420.0;
const CC_CLOSE_MS: f64 = 45.0;

/// Capas animadas del Centro de Control (0 = oculto, 1 = visible).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CcReveal {
    /// Telón desenfocado (compositor).
    backdrop: f64,
    /// Texto e iconos (opacidad de la ventana GTK).
    content: f64,
    /// Opacidad del cristal de las tarjetas (compositor).
    glass: f64,
    /// Botón «Editar controles», cristal y texto.
    edit: f64,
}

impl CcReveal {
    const HIDDEN: Self = Self { backdrop: 0.0, content: 0.0, glass: 0.0, edit: 0.0 };
    const SHOWN: Self = Self { backdrop: 1.0, content: 1.0, glass: 1.0, edit: 1.0 };

    fn lerp(self, to: Self, t: Self) -> Self {
        let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
        Self {
            backdrop: mix(self.backdrop, to.backdrop, t.backdrop),
            content: mix(self.content, to.content, t.content),
            glass: mix(self.glass, to.glass, t.glass),
            edit: mix(self.edit, to.edit, t.edit),
        }
    }
}

/// Estado de las capas a `elapsed_ms` del inicio, partiendo de `from`, y si terminó.
fn cc_reveal_at(is_open: bool, from: CcReveal, elapsed_ms: f64) -> (CcReveal, bool) {
    if is_open {
        if elapsed_ms >= CC_OPEN_TOTAL_MS {
            return (CcReveal::SHOWN, true);
        }
        let at = |delay: f64| spring(elapsed_ms - delay, CC_REVEAL_OMEGA);
        let t = CcReveal {
            backdrop: at(-CC_OPEN_BACKDROP_LEAD_MS),
            content: at(CC_OPEN_CONTENT_DELAY_MS),
            glass: at(CC_OPEN_GLASS_DELAY_MS),
            edit: spring(elapsed_ms - CC_OPEN_EDIT_DELAY_MS, CC_OPEN_EDIT_OMEGA),
        };
        (from.lerp(CcReveal::SHOWN, t), false)
    } else {
        let t = (elapsed_ms / CC_CLOSE_MS).clamp(0.0, 1.0);
        let t = CcReveal { backdrop: t, content: t, glass: t, edit: t };
        (from.lerp(CcReveal::HIDDEN, t), elapsed_ms >= CC_CLOSE_MS)
    }
}

/// Inicia (o invierte) la animación hacia abierto/cerrado desde la opacidad actual.
fn start_cc_reveal(rt: &mut ControlCenterRuntime, open: bool) {
    rt.is_open = open;
    rt.anim_from = rt.reveal;
    rt.anim_start = Some(Instant::now());
}

fn send_cc_reveal(reveal: CcReveal) {
    let _ = IpcClient::send_command(IpcMessage::SetControlCenterReveal {
        backdrop: (reveal.backdrop * CC_MORPH_VEIL.with(Cell::get)) as f32,
        tiles: reveal.glass as f32,
        lens: 1.0,
    });
}

/// Aplica las capas a la ventana, a «Editar controles» y al compositor.
fn apply_cc_reveal(window: &Window, edit_btn: &Button, reveal: CcReveal) {
    let ratio = |of: f64| if of > 0.01 { (reveal.edit / of).clamp(0.0, 1.0) } else { 0.0 };
    window.set_opacity(reveal.content);
    edit_btn.set_opacity(ratio(reveal.content));
    CC_EDIT_REVEAL.with(|c| c.set(ratio(reveal.glass)));
    send_cc_reveal(reveal);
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
        let mut frame_apply: Option<(Window, Button, Rc<dyn Fn()>, CcReveal)> = None;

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
            frame_apply = Some((
                rt.window.clone(),
                rt.edit_btn.clone(),
                rt.send_glass.clone(),
                rt.reveal,
            ));
        });

        if let Some((win, edit_btn, send_glass, reveal)) = frame_apply {
            apply_cc_reveal(&win, &edit_btn, reveal);
            send_glass();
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
    let plan: Option<(Window, Button, bool, Rc<dyn Fn()>, Rc<dyn Fn()>)> = CC_RUNTIME.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let rt = borrow.as_mut()?;
        let needs_present = !rt.window.is_visible();
        if needs_present {
            rt.reveal = CcReveal::HIDDEN;
        }
        start_cc_reveal(rt, true);
        Some((
            rt.window.clone(),
            rt.edit_btn.clone(),
            needs_present,
            rt.refresh_all.clone(),
            rt.sync_glass.clone(),
        ))
    });
    if let Some((window, edit_btn, needs_present, refresh_all, sync_glass)) = plan {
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
            CC_MORPH_VEIL.with(|c| c.set(1.0));
            apply_cc_reveal(&window, &edit_btn, CcReveal::HIDDEN);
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

    // Los paneles de submenú. La página «main» está vacía: la rejilla vive en el lienzo, que decide
    // qué se ve; la pila solo dice qué panel toca (varios servicios siguen su nombre).
    let stack = Stack::builder()
        .transition_type(StackTransitionType::None)
        .vhomogeneous(false)
        .hhomogeneous(false)
        .build();

    let edit_mode = Rc::new(Cell::new(false));
    let is_dragging = Rc::new(Cell::new(false));
    let cell_coords: Rc<RefCell<HashMap<ControlWidgetKind, (u8, u8)>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let glass_targets: Rc<RefCell<Vec<(gtk4::Widget, GlassShape)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let editor_handle: Rc<RefCell<Option<ControlCenterEditorHandle>>> =
        Rc::new(RefCell::new(None));

    // ==========================================
    // Tarjetas
    // ==========================================
    let wifi_tile =
        ConnTile::new(Glyph::Wifi(3), t("tray.wifi"), t("control_center.searching"));
    let bt_tile = ConnTile::new(Glyph::Bluetooth, t("tray.bluetooth"), t("control_center.on"));
    let airdrop_tile = ConnTile::new(
        Glyph::AirDrop,
        t("tray.airdrop_title"),
        t("control_center.everyone"),
    );
    let (media_surface, refresh_media) = create_now_playing_tile();
    let stage_tile =
        CircleTile::new(Glyph::StageManager, t("control_center.stage_manager_tooltip"));
    let mirror_tile =
        CircleTile::new(Glyph::Mirror, t("control_center.screen_mirroring_tooltip"));
    let dark_tile = CircleTile::new(Glyph::DarkMode, t("control_center.dark_mode_tooltip"));
    let desktop_tile = CircleTile::new(Glyph::Desktop, t("control_center.desktop_finder_tooltip"));
    let focus_tile = ButtonTile::new(
        Glyph::Moon,
        t("control_center.focus_title"),
        t("control_center.off"),
    );
    focus_tile.button.set_tooltip_text(Some(t("control_center.focus_tooltip")));
    let clipboard_tile = ButtonTile::new(Glyph::Clipboard, t("config_ui.widget_clipboard"), "");
    let display_card =
        display_tile(malus_de_common::config::DisplaysConfig::load().brightness);
    let sound_card = sound_tile();
    let brightness_scale = display_card.scale.clone();
    let volume_scale = sound_card.tile.scale.clone();
    let is_updating_volume = Rc::new(RefCell::new(false));
    let is_updating_brightness = Rc::new(RefCell::new(false));

    // ==========================================
    // Rejilla de 4 columnas y botón «Editar controles»
    // ==========================================
    let main_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .margin_top(CC_GRID_TOP)
        .margin_start(CC_GRID_LEFT)
        .margin_end(CC_GRID_RIGHT)
        .margin_bottom(CC_GRID_BOTTOM)
        .build();

    let grid = Grid::builder()
        .column_homogeneous(true)
        .column_spacing(CC_GRID_SPACING)
        .row_spacing(CC_GRID_SPACING)
        .width_request(CC_FULL_WIDTH)
        .halign(Align::Center)
        .build();

    let edit_controls_btn = Button::builder()
        .css_classes(["cct-plain"])
        .halign(Align::Center)
        .width_request(110)
        .height_request(24)
        .has_frame(false)
        .focus_on_click(false)
        .child(
            &Label::builder()
                .label(t("control_center.edit_controls"))
                .css_classes(["cct-edit"])
                .margin_top(1)
                .margin_start(10)
                .margin_end(10)
                .build(),
        )
        .build();
    apply_glass_fill_button(&edit_controls_btn, GlassShape::CAPSULE);

    let recording = recording_pill();
    main_box.append(&recording);
    main_box.append(&grid);
    edit_controls_btn.set_margin_top(16);
    main_box.append(&edit_controls_btn);
    stack.add_named(&GtkBox::new(Orientation::Vertical, 0), Some("main"));

    // ==========================================
    // Paneles de submenú
    // ==========================================
    let update_focus_ui: Rc<dyn Fn()> = {
        let tile = focus_tile.clone();
        Rc::new(move || {
            let cfg = malus_de_common::config::FocusConfig::load();
            let active = cfg.active_mode_now().map(|m| (m.id.clone(), m.icon.clone()));
            let active = active.or_else(|| {
                is_focus_active().then(|| ("do-not-disturb".to_string(), String::new()))
            });
            let title = match active.as_ref().map(|(id, _)| id.as_str()) {
                None => t("control_center.focus_title"),
                Some("do-not-disturb") => t("control_center.focus_dnd_multiline"),
                Some(id) => cfg.mode_by_id(id).map_or("", |m| m.display_name()),
            };
            tile.set_title(title);
            let (id, icon) = active.clone().unwrap_or(("do-not-disturb".into(), String::new()));
            tile.set_icon(&focus_icon(&id, &icon, 1.0), active.is_some(), true);
            tile.sub.set_label(t(if active.is_some() {
                "control_center.on"
            } else {
                "control_center.off"
            }));
        })
    };
    let refresh_volume: Rc<dyn Fn()> = {
        let (card, lock) = (sound_card.clone(), is_updating_volume.clone());
        Rc::new(move || {
            let (card, lock) = (card.clone(), lock.clone());
            glib::MainContext::default()
                .spawn_local(async move { refresh_volume_ui_async(&card, &lock).await });
        })
    };
    let wifi_view = subviews::wifi(&cc_window, {
        let tile = wifi_tile.clone();
        Rc::new(move || {
            let tile = tile.clone();
            glib::MainContext::default()
                .spawn_local(async move { update_wifi_ui_async(&tile).await });
        })
    });
    let bt_view = subviews::bluetooth(&stack, &cc_window, {
        let tile = bt_tile.clone();
        Rc::new(move || {
            let tile = tile.clone();
            glib::MainContext::default()
                .spawn_local(async move { update_bluetooth_ui_async(&tile).await });
        })
    });
    let airdrop_view = subviews::airdrop(&cc_window, {
        let tile = airdrop_tile.clone();
        Rc::new(move |mode: &str| update_airdrop_ui_mode(&tile, mode))
    });
    let display_view = subviews::display(&cc_window, &brightness_scale, &dark_tile.button);
    let mirror_view = subviews::mirror(&cc_window);
    let sound_view =
        subviews::sound(&stack, &cc_window, &volume_scale, refresh_volume.clone());
    let focus_view = subviews::focus(&cc_window, update_focus_ui.clone());
    let clipboard_view = subviews::clipboard(&cc_window);

    let mut parts: HashMap<&'static str, PanelParts> = HashMap::new();
    let mut refreshers: HashMap<&'static str, Rc<dyn Fn()>> = HashMap::new();
    for (name, Subview { panel, refresh }) in [
        ("wifi", wifi_view),
        ("bluetooth", bt_view),
        ("airdrop", airdrop_view),
        ("display", display_view),
        ("mirror", mirror_view),
        ("sound", sound_view),
        ("focus", focus_view),
        ("clipboard", clipboard_view),
    ] {
        parts.insert(name, panel.parts());
        refreshers.insert(name, refresh);
        let card =
            crate::ui::cc_dnd::wrap_glass_container(&panel.root, GlassShape::PANEL);
        stack.add_named(&card, Some(name));
    }
    let parts = Rc::new(parts);
    let refreshers = Rc::new(refreshers);

    let canvas = CcCanvas::new(&main_box, &stack);
    cc_window.set_child(Some(&canvas));

    // ==========================================
    // Regiones de cristal para el compositor
    // ==========================================
    /// Morph en curso o submenú abierto.
    struct Morph {
        page: &'static str,
        opening: bool,
        /// `None` = en reposo, con el panel abierto.
        start: Option<Instant>,
        from: MorphValues,
        values: MorphValues,
        source: gtk4::Widget,
        source_shape: GlassShape,
    }
    let morph: Rc<RefCell<Option<Morph>>> = Rc::new(RefCell::new(None));
    let subview_open = Rc::new(Cell::new(false));
    let last_sent_glass: Rc<RefCell<Option<Vec<GlassRegion>>>> = Rc::new(RefCell::new(None));

    let bounds_in_canvas: Rc<dyn Fn(&gtk4::Widget) -> Option<MorphRect>> = {
        let canvas = canvas.clone();
        Rc::new(move |w| {
            w.compute_bounds(&canvas).map(|b| MorphRect {
                x: b.x() as f64,
                y: b.y() as f64,
                w: b.width() as f64,
                h: b.height() as f64,
            })
        })
    };
    // Rectángulo y forma del cristal del morph.
    let morph_glass: Rc<dyn Fn(&Morph) -> Option<(MorphRect, GlassShape)>> = {
        let (canvas, bounds) = (canvas.clone(), bounds_in_canvas.clone());
        Rc::new(move |m: &Morph| {
            let panel = MorphRect {
                x: 0.0,
                y: 0.0,
                w: CC_CANVAS_WIDTH as f64,
                h: canvas.panel_height(),
            };
            let src = bounds(&m.source)?;
            let p = m.values.progress;
            let mix = |a: f64, b: f64| a + (b - a) * p;
            let shape = GlassShape {
                radius: mix(m.source_shape.radius_for(src.w, src.h), GlassShape::PANEL.radius),
                exponent: mix(m.source_shape.exponent, GlassShape::PANEL.exponent),
            };
            Some((src.lerp(panel, p), shape))
        })
    };

    let send_glass_now: Rc<dyn Fn()> = {
        let win_c = cc_window.clone();
        let targets_c = glass_targets.clone();
        let last_sent_c = last_sent_glass.clone();
        let (morph, bounds, morph_glass) =
            (morph.clone(), bounds_in_canvas.clone(), morph_glass.clone());
        let edit_w: gtk4::Widget = edit_controls_btn.clone().upcast();
        let recording_w = (recording.clone().upcast::<gtk4::Widget>(), GlassShape::CAPSULE);
        Rc::new(move || {
            let mut regions = Vec::new();
            if win_c.is_visible() {
                let morph = morph.borrow();
                let resting_panel = morph.as_ref().is_some_and(|m| m.start.is_none());
                if !resting_panel {
                    let (tiles, edit) = morph
                        .as_ref()
                        .map_or((1.0, 1.0), |m| (m.values.glass, m.values.edit));
                    let recording = Some(&recording_w).filter(|(w, _)| w.is_visible());
                    for (w, shape) in targets_c.borrow().iter().chain(recording) {
                        let Some(rect) = bounds(w) else {
                            continue;
                        };
                        let is_source = morph.as_ref().is_some_and(|m| m.source == *w);
                        let alpha = if is_source {
                            0.0
                        } else if *w == edit_w {
                            edit * CC_EDIT_REVEAL.with(Cell::get)
                        } else {
                            tiles
                        };
                        regions.extend(glass_region(w, rect, *shape, alpha, 0.0));
                    }
                }
                if let Some(m) = morph.as_ref() {
                    if let Some((rect, shape)) = morph_glass(m) {
                        let p = m.values.progress.max(0.001);
                        regions.extend(glass_region(&m.source, rect, shape, 1.0, p));
                    }
                }
            }
            let unchanged = last_sent_c.borrow().as_ref() == Some(&regions);
            if unchanged {
                return;
            }
            *last_sent_c.borrow_mut() = Some(regions.clone());
            let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions { regions });
        })
    };
    set_glass_notify(send_glass_now.clone());
    canvas.connect_panel_resized(send_glass_now.clone());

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

    recording.connect_clicked(|_| crate::ui::recording_indicator::stop_recording());
    {
        let sync = sync_glass.clone();
        crate::ui::recording_indicator::on_recording_changed(Rc::new(move |on| {
            recording.set_visible(on);
            sync();
        }));
    }

    // ==========================================
    // Morph entre una tarjeta y su panel
    // ==========================================
    let cancel_morph: Rc<dyn Fn()> = {
        let (morph, canvas, open) = (morph.clone(), canvas.clone(), subview_open.clone());
        let stack = stack.clone();
        Rc::new(move || {
            *morph.borrow_mut() = None;
            open.set(false);
            CC_MORPH_VEIL.with(|c| c.set(1.0));
            canvas.show(false, None);
            stack.set_visible_child_name("main");
        })
    };

    // Dibuja el fotograma actual y, si ha terminado, deja la vista final. `true` = sigue.
    let step_morph: Rc<dyn Fn() -> bool> = {
        let (morph, canvas, stack) = (morph.clone(), canvas.clone(), stack.clone());
        let (bounds, morph_glass) = (bounds_in_canvas.clone(), morph_glass.clone());
        let (send, parts) = (send_glass_now.clone(), parts.clone());
        let edit_btn = edit_controls_btn.clone();
        Rc::new(move || {
            let (running, finished_closing) = {
                let mut slot = morph.borrow_mut();
                let Some(m) = slot.as_mut() else {
                    return false;
                };
                let Some(start) = m.start else {
                    return false;
                };
                let ms = start.elapsed().as_secs_f64() * 1000.0;
                m.values = MorphValues::at(m.opening, m.from, ms);
                let done = ms >= MORPH_TOTAL_MS;
                if done {
                    m.start = None;
                }
                CC_MORPH_VEIL.with(|c| c.set(m.values.veil));
                if !done {
                    let edit_top = bounds(edit_btn.upcast_ref())
                        .filter(|_| edit_btn.is_visible())
                        .map_or(f64::MAX, |b| b.y - 4.0);
                    if let (Some((rect, shape)), Some(source), Some(parts)) =
                        (morph_glass(m), bounds(&m.source), parts.get(m.page))
                    {
                        canvas.show(
                            m.opening,
                            Some(MorphFrame {
                                values: m.values,
                                rect,
                                radius: shape.radius,
                                source,
                                edit_top,
                                parts: parts.clone(),
                            }),
                        );
                    }
                } else if m.opening {
                    canvas.show(true, None);
                } else {
                    *slot = None;
                }
                (!done, done && slot.is_none())
            };
            if finished_closing {
                canvas.show(false, None);
                stack.set_visible_child_name("main");
            }
            send();
            let reveal = CC_RUNTIME.with(|c| c.borrow().as_ref().map(|rt| rt.reveal));
            if let Some(reveal) = reveal {
                send_cc_reveal(reveal);
            }
            running
        })
    };
    let run_morph: Rc<dyn Fn()> = {
        let (canvas, step) = (canvas.clone(), step_morph.clone());
        let ticking = Rc::new(Cell::new(false));
        Rc::new(move || {
            step();
            if ticking.replace(true) {
                return;
            }
            let (step, ticking) = (step.clone(), ticking.clone());
            canvas.add_tick_callback(move |_, _| {
                if step() {
                    glib::ControlFlow::Continue
                } else {
                    ticking.set(false);
                    glib::ControlFlow::Break
                }
            });
        })
    };

    let origins: Rc<HashMap<&'static str, (gtk4::Widget, GlassShape)>> = Rc::new(HashMap::from([
        ("wifi", (wifi_tile.surface.clone().upcast(), GlassShape::CAPSULE)),
        ("bluetooth", (bt_tile.surface.clone().upcast(), GlassShape::CAPSULE)),
        ("airdrop", (airdrop_tile.surface.clone().upcast(), GlassShape::CAPSULE)),
        ("mirror", (mirror_tile.button.clone().upcast(), GlassShape::CAPSULE)),
        ("focus", (focus_tile.button.clone().upcast(), GlassShape::CAPSULE)),
        ("clipboard", (clipboard_tile.button.clone().upcast(), GlassShape::CAPSULE)),
        ("display", (display_card.surface.clone().upcast(), GlassShape::SLIDER)),
        ("sound", (sound_card.tile.surface.clone().upcast(), GlassShape::SLIDER)),
    ]));

    // Abre el panel `page` desde su tarjeta (nada en modo edición).
    let open_subview: Rc<dyn Fn(&'static str)> = {
        let (morph, stack, open) = (morph.clone(), stack.clone(), subview_open.clone());
        let (run, edit_mode) = (run_morph.clone(), edit_mode.clone());
        let refreshers = refreshers.clone();
        Rc::new(move |page| {
            if edit_mode.get() || open.get() {
                return;
            }
            let Some((source, source_shape)) = origins.get(page).cloned() else {
                return;
            };
            if let Some(refresh) = refreshers.get(page) {
                refresh();
            }
            let from = morph.borrow().as_ref().map_or(MorphValues::GRID, |m| m.values);
            open.set(true);
            stack.set_visible_child_name(page);
            *morph.borrow_mut() = Some(Morph {
                page,
                opening: true,
                start: Some(Instant::now()),
                from,
                values: from,
                source,
                source_shape,
            });
            run();
        })
    };

    let close_subview: Rc<dyn Fn()> = {
        let (morph, open, run) = (morph.clone(), subview_open.clone(), run_morph.clone());
        Rc::new(move || {
            if !open.replace(false) {
                return;
            }
            if let Some(m) = morph.borrow_mut().as_mut() {
                m.opening = false;
                m.from = m.values;
                m.start = Some(Instant::now());
            }
            run();
        })
    };

    // ==========================================
    // Envolver cada tarjeta con Overlay (badge "−" en edición + DnD)
    // ==========================================
    struct TileEntry {
        overlay: Overlay,
        glass_widget: gtk4::Widget,
        remove_btn: Button,
        shape: GlassShape,
    }

    let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let mut tile_map: HashMap<ControlWidgetKind, TileEntry> = HashMap::new();

    // (tarjeta, widget del cristal, de dónde se arrastra, forma)
    let whole = |w: gtk4::Widget, shape: GlassShape| (w.clone(), w, shape);
    let all_specs: Vec<(ControlWidgetKind, (gtk4::Widget, gtk4::Widget, GlassShape))> = vec![
        (ControlWidgetKind::Wifi, whole(wifi_tile.surface.clone().upcast(), GlassShape::CAPSULE)),
        (
            ControlWidgetKind::Bluetooth,
            whole(bt_tile.surface.clone().upcast(), GlassShape::CAPSULE),
        ),
        (
            ControlWidgetKind::AirDrop,
            whole(airdrop_tile.surface.clone().upcast(), GlassShape::CAPSULE),
        ),
        (ControlWidgetKind::NowPlaying, whole(media_surface.upcast(), GlassShape::MEDIA)),
        (
            ControlWidgetKind::StageManager,
            whole(stage_tile.button.clone().upcast(), GlassShape::CAPSULE),
        ),
        (
            ControlWidgetKind::ScreenMirroring,
            whole(mirror_tile.button.clone().upcast(), GlassShape::CAPSULE),
        ),
        (
            ControlWidgetKind::DarkMode,
            whole(dark_tile.button.clone().upcast(), GlassShape::CAPSULE),
        ),
        (
            ControlWidgetKind::DesktopFinder,
            whole(desktop_tile.button.clone().upcast(), GlassShape::CAPSULE),
        ),
        (ControlWidgetKind::Focus, whole(focus_tile.button.clone().upcast(), GlassShape::CAPSULE)),
        (
            ControlWidgetKind::Clipboard,
            whole(clipboard_tile.button.clone().upcast(), GlassShape::CAPSULE),
        ),
        (
            ControlWidgetKind::Display,
            (
                display_card.surface.clone().upcast(),
                display_card.header.clone().upcast(),
                GlassShape::SLIDER,
            ),
        ),
        (
            ControlWidgetKind::Sound,
            (
                sound_card.tile.surface.clone().upcast(),
                sound_card.tile.header.clone().upcast(),
                GlassShape::SLIDER,
            ),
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

    for (kind, (glass_widget, drag_handle, shape)) in all_specs {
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
                shape,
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
                        targets_c.borrow_mut().push((tile.glass_widget.clone(), tile.shape));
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
                targets_c
                    .borrow_mut()
                    .push((edit_btn_c.clone().upcast::<gtk4::Widget>(), GlassShape::CAPSULE));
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
        let app_c = app.cloned();
        let cancel_m = cancel_morph.clone();
        let edit_mode_self: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::new(RefCell::new(None));
        let self_holder = edit_mode_self.clone();
        let f: Rc<dyn Fn(bool)> = Rc::new(move |active: bool| {
            edit_c.set(active);
            crate::ui::cc_dnd::set_cc_editing(active);
            if !active {
                // Al salir del modo edición, compactar únicamente filas horizontales
                // completamente vacías, preservando la posición exacta del resto de controles.
                let mut cc_cfg = ControlCenterConfig::load();
                if cc_cfg.compact_empty_rows() {
                    let _ = cc_cfg.save();
                }
            }
            cancel_m();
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
    // Conexiones de interactividad de las tarjetas
    // ==========================================
    let on_click = |btn: &Button, f: Rc<dyn Fn()>| {
        let em = edit_mode.clone();
        btn.connect_clicked(move |_| {
            if !em.get() {
                f();
            }
        });
    };
    let opens = |page: &'static str| -> Rc<dyn Fn()> {
        let open = open_subview.clone();
        Rc::new(move || open(page))
    };

    // Wi-Fi y Bluetooth: el círculo enciende y apaga; el resto abre el panel.
    on_click(&wifi_tile.power, {
        let tile = wifi_tile.clone();
        Rc::new(move || {
            let tile = tile.clone();
            glib::MainContext::default().spawn_local(async move {
                let current = NetworkService::is_wifi_enabled().await;
                let _ = NetworkService::set_wifi_enabled(!current).await;
                update_wifi_ui_async(&tile).await;
            });
        })
    });
    on_click(&bt_tile.power, {
        let tile = bt_tile.clone();
        Rc::new(move || {
            let tile = tile.clone();
            glib::MainContext::default().spawn_local(async move {
                let current = BluetoothService::is_powered().await;
                let _ = BluetoothService::set_powered(!current).await;
                update_bluetooth_ui_async(&tile).await;
            });
        })
    });
    on_click(&wifi_tile.nav, opens("wifi"));
    on_click(&bt_tile.nav, opens("bluetooth"));
    on_click(&airdrop_tile.power, opens("airdrop"));
    on_click(&airdrop_tile.nav, opens("airdrop"));
    on_click(&mirror_tile.button, opens("mirror"));
    on_click(&focus_tile.button, opens("focus"));
    on_click(&clipboard_tile.button, opens("clipboard"));
    on_click(&sound_card.output, opens("sound"));

    // El título de Pantalla y Sonido abre su panel (y también es de donde se arrastra).
    for (header, page) in
        [(&display_card.header, "display"), (&sound_card.tile.header, "sound")]
    {
        let click = GestureClick::new();
        let open = opens(page);
        click.connect_released(move |_, _, _, _| open());
        header.add_controller(click);
    }

    // Organizador visual / Auto-Tiling
    let tiling_on = Rc::new(Cell::new(false));
    let set_tiling_state: Rc<dyn Fn(bool)> = {
        let (tile, on) = (stage_tile.clone(), tiling_on.clone());
        Rc::new(move |enabled: bool| {
            on.set(enabled);
            tile.set_active(enabled);
        })
    };
    on_click(&stage_tile.button, {
        let set = set_tiling_state.clone();
        Rc::new(move || {
            set(!tiling_on.get());
            let _ = IpcClient::send_command(IpcMessage::ToggleAutoTiling);
        })
    });

    // Modo oscuro
    let sync_theme_fn: Rc<dyn Fn(bool)> = {
        let (win, tile) = (cc_window.clone(), dark_tile.clone());
        Rc::new(move |is_dark: bool| {
            if is_dark {
                win.remove_css_class("light-mode");
            } else {
                win.add_css_class("light-mode");
            }
            tile.set_active(is_dark);
        })
    };
    on_click(&dark_tile.button, {
        let sync = sync_theme_fn.clone();
        Rc::new(move || {
            let target_dark = !malus_de_common::config::is_dark_mode_active();
            apply_system_appearance_mode(target_dark);
            sync(target_dark);
            crate::ui::status_tray::refresh_tray_visibility();
        })
    });

    // Escritorio y Finder (clic: Mostrar escritorio; clic derecho: Branches)
    on_click(&desktop_tile.button, {
        let toggle = toggle_btn.clone();
        Rc::new(move || {
            toggle.set_active(false);
            let _ = IpcClient::send_command(IpcMessage::ToggleShowDesktop);
        })
    });
    {
        let rclick = GestureClick::new();
        rclick.set_button(3);
        let (em, toggle) = (edit_mode.clone(), toggle_btn.clone());
        rclick.connect_pressed(move |_, _, _, _| {
            if em.get() {
                return;
            }
            toggle.set_active(false);
            let mut cmd = Command::new("malus-de-branches");
            malus_de_common::config::set_cursor_environment(&mut cmd);
            let _ = cmd.spawn();
        });
        desktop_tile.button.add_controller(rclick);
    }

    // Portapapeles: el subtítulo es lo último copiado.
    {
        let refresh = {
            let sub = clipboard_tile.sub.clone();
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
                clipboard_tile.button.connect_destroy(move |_| {
                    let _ = &monitor;
                });
            }
        }
    }

    // Enfoque: el clic derecho alterna rápido No molestar.
    {
        let (uf, em) = (update_focus_ui.clone(), edit_mode.clone());
        let rclick = GestureClick::new();
        rclick.set_button(3);
        rclick.connect_released(move |_, _, _, _| {
            if em.get() {
                return;
            }
            let next = (!is_focus_active()).then_some("do-not-disturb");
            set_focus_mode_active(next, None);
            uf();
            crate::ui::status_tray::refresh_tray_visibility();
        });
        focus_tile.button.add_controller(rclick);
    }
    CC_FOCUS_CHANGED.with(|c| *c.borrow_mut() = Some(update_focus_ui.clone()));
    arm_focus_expiry();

    // Pantalla (barra de brillo)
    {
        let lock = is_updating_brightness.clone();
        brightness_scale.connect_value_changed(move |scale| {
            if !*lock.borrow() {
                BrightnessService::set_brightness(scale.value());
            }
        });
    }

    // Sonido (barra de volumen + silenciar)
    on_click(&sound_card.mute, {
        let (card, lock) = (sound_card.clone(), is_updating_volume.clone());
        Rc::new(move || {
            AudioService::toggle_mute();
            let (card, lock) = (card.clone(), lock.clone());
            glib::MainContext::default().spawn_local(async move {
                refresh_volume_ui_async(&card, &lock).await;
                crate::ui::status_tray::refresh_volume_tray();
            });
        })
    });
    {
        let (card, lock) = (sound_card.clone(), is_updating_volume.clone());
        let last_feedback = Cell::new(Instant::now() - Duration::from_secs(1));
        volume_scale.connect_value_changed(move |scale| {
            if *lock.borrow() {
                return;
            }
            let val = scale.value();
            card.show_volume(val, false);
            AudioService::set_volume(val);
            if last_feedback.get().elapsed() >= Duration::from_millis(180) {
                last_feedback.set(Instant::now());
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
        let open_k = subview_open.clone();
        let close_k = close_subview.clone();
        let em_k = edit_mode.clone();
        let set_ed_k = set_edit_mode.clone();
        let tgl_k = toggle_btn.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if open_k.get() {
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

    // Al ocultarse: todo a su sitio y sin cristal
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
        let cancel_r = cancel_morph.clone();
        let rb_r = rebuild_grid.clone();
        let sync_t = sync_theme_fn.clone();
        let uf_r = update_focus_ui.clone();
        let rm_r = refresh_media.clone();
        let rv_r = refresh_volume.clone();
        let (wifi, bt, airdrop) = (wifi_tile, bt_tile, airdrop_tile);
        let (bright, bright_lock) = (brightness_scale.clone(), is_updating_brightness.clone());
        // Las listas que tardan en llegar se piden ya, para que su panel se abra lleno.
        let warm: Vec<Rc<dyn Fn()>> = ["wifi", "bluetooth", "airdrop", "sound"]
            .iter()
            .filter_map(|page| refreshers.get(page).cloned())
            .collect();

        Rc::new(move || {
            cancel_r();
            rb_r();
            sync_t(malus_de_common::config::is_dark_mode_active());
            uf_r();
            rm_r();
            rv_r();
            for refresh in &warm {
                refresh();
            }
            let (wifi, bt, airdrop) = (wifi.clone(), bt.clone(), airdrop.clone());
            let (bright, bright_lock) = (bright.clone(), bright_lock.clone());
            glib::MainContext::default().spawn_local(async move {
                update_wifi_ui_async(&wifi).await;
                update_bluetooth_ui_async(&bt).await;
                let mode = crate::ui::link_panel::get_link_mode_dbus().await;
                update_airdrop_ui_mode(&airdrop, &mode);
                let level = BrightnessService::get_brightness().await;
                *bright_lock.borrow_mut() = true;
                bright.set_value(level);
                *bright_lock.borrow_mut() = false;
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
            send_glass: send_glass_now,
            rebuild_grid,
            refresh_all,
            set_tiling_state,
            sync_theme_fn,
            set_edit_mode_fn: set_edit_mode,
            subview_open,
            close_subview,
            edit_btn: edit_controls_btn,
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

pub(super) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Activa un perfil de Enfoque (o ninguno), opcionalmente hasta una hora dada (segundos Unix).
pub(super) fn set_focus_mode_active(mode_id: Option<&str>, until: Option<i64>) {
    let mut focus_cfg = malus_de_common::config::FocusConfig::load();
    focus_cfg.active_focus_id = mode_id.map(str::to_string);
    focus_cfg.active_until = until.filter(|_| mode_id.is_some());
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
    arm_focus_expiry();
}

/// Programa el final del Enfoque con duración, si lo hay.
fn arm_focus_expiry() {
    if let Some(id) = CC_FOCUS_TIMER.with(|c| c.borrow_mut().take()) {
        id.remove();
    }
    let cfg = malus_de_common::config::FocusConfig::load();
    let (Some(_), Some(until)) = (&cfg.active_focus_id, cfg.active_until) else {
        return;
    };
    let wait = (until - unix_now()).clamp(1, i64::from(u32::MAX)) as u32;
    let id = glib::timeout_add_seconds_local_once(wait, || {
        CC_FOCUS_TIMER.with(|c| c.borrow_mut().take());
        let cfg = malus_de_common::config::FocusConfig::load();
        // Puede haberse cambiado o alargado desde otro sitio mientras tanto.
        match cfg.active_until {
            Some(until) if until > unix_now() => arm_focus_expiry(),
            Some(_) => {
                set_focus_mode_active(None, None);
                if let Some(f) = CC_FOCUS_CHANGED.with(|c| c.borrow().clone()) {
                    f();
                }
                crate::ui::status_tray::refresh_tray_visibility();
            }
            None => {}
        }
    });
    CC_FOCUS_TIMER.with(|c| *c.borrow_mut() = Some(id));
}

/// Tarjeta 2×2 de reproducción (MPRIS D-Bus).
fn create_now_playing_tile() -> (Overlay, Rc<dyn Fn()>) {
    let tile = media_tile();
    let current_bus = Rc::new(RefCell::new(String::new()));
    // Portada mostrada ahora (URL + título: algunos reproductores reutilizan la misma URL).
    let shown_art: Rc<RefCell<Option<(String, String)>>> = Rc::new(RefCell::new(None));
    let art_gen = Rc::new(Cell::new(0u64));
    let set_art: Rc<dyn Fn(Option<(String, String)>)> = {
        let (pic, shown, gen) = (tile.art.clone(), shown_art, art_gen);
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
                return;
            };
            let (pic, gen) = (pic.clone(), gen.clone());
            glib::MainContext::default().spawn_local(async move {
                let bytes = gtk4::gio::spawn_blocking(move || load_safe_mpris_art_bytes(&url))
                    .await
                    .ok()
                    .flatten();
                let texture = bytes
                    .as_deref()
                    .and_then(|data| square_cover_texture(data, 80));
                if gen.get() != my_gen {
                    return;
                }
                pic.set_paintable(texture.as_ref());
                pic.set_visible(texture.is_some());
            });
        })
    };

    let refresh: Rc<dyn Fn()> = {
        let (title, artist) = (tile.title.clone(), tile.artist.clone());
        let (play_glyph, bus) = (tile.play_glyph.clone(), current_bus.clone());
        let buttons = [tile.prev.clone(), tile.play.clone(), tile.next.clone()];
        Rc::new(move || {
            let (title, artist) = (title.clone(), artist.clone());
            let (play_glyph, bus) = (play_glyph.clone(), bus.clone());
            let (set_art, buttons) = (set_art.clone(), buttons.clone());
            glib::MainContext::default().spawn_local(async move {
                let media = MprisService::get_current_media().await;
                // Sin reproductor, los controles quedan apagados.
                for b in &buttons {
                    if media.is_some() {
                        b.add_css_class("cct-live");
                    } else {
                        b.remove_css_class("cct-live");
                    }
                }
                let Some(media) = media else {
                    bus.borrow_mut().clear();
                    set_art(None);
                    title.set_label(t("control_center.not_playing"));
                    artist.set_visible(false);
                    play_glyph.set(Glyph::Play);
                    return;
                };
                *bus.borrow_mut() = media.player_bus.clone();
                set_art(media.art_url.clone().map(|u| (u, media.title.clone())));
                title.set_label(&media.title);
                artist.set_label(&media.artist);
                artist.set_visible(!media.artist.trim().is_empty());
                play_glyph.set(if media.is_playing { Glyph::Pause } else { Glyph::Play });
            });
        })
    };

    for (btn, action) in [(&tile.prev, 0u8), (&tile.play, 1), (&tile.next, 2)] {
        let (bus, refresh) = (current_bus.clone(), refresh.clone());
        btn.connect_clicked(move |_| {
            let bus = bus.borrow().clone();
            if bus.is_empty() {
                return;
            }
            let refresh = refresh.clone();
            glib::MainContext::default().spawn_local(async move {
                let _ = match action {
                    0 => MprisService::previous(&bus).await,
                    1 => MprisService::play_pause(&bus).await,
                    _ => MprisService::next(&bus).await,
                };
                glib::timeout_future(Duration::from_millis(150)).await;
                refresh();
            });
        });
    }

    refresh();
    // Seguir al reproductor en vivo: al empezar a sonar algo (o pausarlo, o cambiar de canción)
    // la tarjeta se actualiza sin tener que volver a abrir el Centro de Control.
    let (surface_w, rf) = (tile.surface.downgrade(), refresh.clone());
    MprisService::watch_changes(move || {
        if surface_w.upgrade().is_some() {
            rf();
        }
    });
    (tile.surface, refresh)
}

/// Límite máximo de bytes para portadas MPRIS (`mpris:artUrl`, ADR 0024 M10).
const MAX_MPRIS_ART_BYTES: usize = 8 * 1024 * 1024;
const MAX_MPRIS_URL_LEN: usize = 2048;

#[derive(Debug, PartialEq, Eq)]
enum SafeArtSource {
    LocalFile(std::path::PathBuf),
    Https(String),
}

/// Comprueba si un host literal apunta a direcciones privadas, loopback o enlace local (SSRF).
fn is_blocked_art_host(host: &str) -> bool {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if trimmed.is_empty()
        || trimmed == "localhost"
        || trimmed.ends_with(".localhost")
        || trimmed.ends_with(".local")
        || trimmed.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || v4.is_multicast()
                    || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
            }
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || ((v6.segments()[0] & 0xfe00) == 0xfc00)
                    || ((v6.segments()[0] & 0xffc0) == 0xfe80)
                    || v6
                        .to_ipv4_mapped()
                        .is_some_and(|v4| is_blocked_art_host(&v4.to_string()))
            }
        };
    }
    false
}

/// Clasifica y valida `mpris:artUrl`: solo permite archivos locales regulares (excluyendo
/// `/dev`, `/proc`, `/sys`) o URLs `https://` públicas sin esquemas GVFS (`smb://`, `sftp://`,
/// `http://`, etc.) (ADR 0024, M10).
fn classify_mpris_art_url(url: &str) -> Option<SafeArtSource> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_MPRIS_URL_LEN
        || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return None;
    }
    if trimmed.starts_with("file:///") || trimmed.starts_with("file://localhost/") {
        let path = gtk4::gio::File::for_uri(trimmed).path()?;
        let real = std::fs::canonicalize(&path).ok()?;
        if real.starts_with("/dev") || real.starts_with("/proc") || real.starts_with("/sys") {
            return None;
        }
        return Some(SafeArtSource::LocalFile(real));
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') || authority.contains(char::is_whitespace)
        {
            return None;
        }
        let host = if authority.starts_with('[') {
            authority
                .split_once(']')
                .map(|(h, _)| &h[1..])
                .unwrap_or("")
        } else {
            authority.split(':').next().unwrap_or("")
        };
        if is_blocked_art_host(host) {
            return None;
        }
        return Some(SafeArtSource::Https(trimmed.to_string()));
    }
    None
}

fn load_safe_mpris_art_bytes(url: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    match classify_mpris_art_url(url)? {
        SafeArtSource::LocalFile(path) => {
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_MPRIS_ART_BYTES as u64 {
                return None;
            }
            let file = std::fs::File::open(&path).ok()?;
            let mut bytes = Vec::with_capacity((meta.len() as usize).min(64 * 1024));
            file.take((MAX_MPRIS_ART_BYTES as u64) + 1)
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() <= MAX_MPRIS_ART_BYTES).then_some(bytes)
        }
        SafeArtSource::Https(https_url) => {
            let mut child = Command::new("curl")
                .args([
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--max-time",
                    "5",
                    "--connect-timeout",
                    "3",
                    "--max-filesize",
                    "8388608",
                    "--location",
                    "--max-redirs",
                    "3",
                    "--silent",
                    "--fail",
                    "--",
                ])
                .arg(&https_url)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            let mut bytes = Vec::new();
            let read_ok = stdout
                .take((MAX_MPRIS_ART_BYTES as u64) + 1)
                .read_to_end(&mut bytes)
                .is_ok();
            if !read_ok || bytes.len() > MAX_MPRIS_ART_BYTES {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            let status = child.wait().ok()?;
            status.success().then_some(bytes)
        }
    }
}

/// Recorta la imagen al cuadrado central y la escala a `side`×`side` píxeles (el doble del
/// cuadro de la portada, para que se vea nítida con escala 2×). Solo decodifica formatos
/// rasterizados seguros y acotados (nunca SVG/XML; ADR 0024, M8 y M10).
fn square_cover_texture(bytes: &[u8], side: i32) -> Option<gdk::Texture> {
    use gtk4::gdk_pixbuf::InterpType;
    use malus_de_common::sandbox::{decode_untrusted_image_bytes, ThumbnailFit};

    let (pixbuf, _, _) =
        decode_untrusted_image_bytes(bytes, side, ThumbnailFit::CoverShortSide)?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let crop = w.min(h);
    if crop <= 0 {
        return None;
    }
    let square = pixbuf.new_subpixbuf((w - crop) / 2, (h - crop) / 2, crop, crop);
    let scaled = if crop > side {
        square.scale_simple(side, side, InterpType::Bilinear)?
    } else {
        square
    };
    #[allow(deprecated)]
    let texture = gdk::Texture::for_pixbuf(&scaled);
    Some(texture)
}

#[cfg(test)]
mod mpris_art_security_tests {
    use super::{classify_mpris_art_url, SafeArtSource};

    #[test]
    fn mpris_art_url_blocks_gvfs_http_devices_and_private_hosts() {
        assert_eq!(classify_mpris_art_url("smb://server/share/cover.jpg"), None);
        assert_eq!(classify_mpris_art_url("sftp://host/cover.png"), None);
        assert_eq!(classify_mpris_art_url("http://example.com/cover.jpg"), None);
        assert_eq!(classify_mpris_art_url("file:///dev/zero"), None);
        assert_eq!(classify_mpris_art_url("file:///proc/self/environ"), None);
        assert_eq!(classify_mpris_art_url("https://127.0.0.1/secret.png"), None);
        assert_eq!(
            classify_mpris_art_url("https://169.254.169.254/latest/meta-data/"),
            None
        );
        assert_eq!(classify_mpris_art_url("https://localhost/cover.jpg"), None);
        assert_eq!(
            classify_mpris_art_url("https://[::1]/cover.jpg"),
            None
        );
        assert_eq!(
            classify_mpris_art_url("https://i.scdn.co/image/ab67616d0000b273"),
            Some(SafeArtSource::Https(
                "https://i.scdn.co/image/ab67616d0000b273".to_string()
            ))
        );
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

async fn update_wifi_ui_async(tile: &ConnTile) {
    let enabled = NetworkService::is_wifi_enabled().await;
    let ssid = if enabled { NetworkService::get_active_wifi_ssid().await } else { None };
    tile.set_state(enabled, ssid.as_deref().unwrap_or_else(|| on_off(enabled)));
}

async fn update_bluetooth_ui_async(tile: &ConnTile) {
    let enabled = BluetoothService::is_powered().await;
    let device = if enabled { BluetoothService::get_active_device_name().await } else { None };
    tile.set_state(enabled, device.as_deref().unwrap_or_else(|| on_off(enabled)));
}

fn update_airdrop_ui_mode(tile: &ConnTile, mode: &str) {
    let label = match mode {
        "everyone" => t("control_center.everyone"),
        "contacts" => t("control_center.contacts_only"),
        _ => t("control_center.off"),
    };
    tile.set_state(matches!(mode, "everyone" | "contacts"), label);
}

fn on_off(on: bool) -> &'static str {
    t(if on { "control_center.on" } else { "control_center.off" })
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

async fn refresh_volume_ui_async(card: &SoundTile, is_updating: &Rc<RefCell<bool>>) {
    let (volume, muted) = AudioService::get_volume().await;
    *is_updating.borrow_mut() = true;
    card.tile.scale.set_value(volume);
    *is_updating.borrow_mut() = false;
    card.show_volume(volume, muted);
}

/// Región de cristal de `w`, con su iluminación actual. `panel` = cuánto tiene de submenú.
fn glass_region(
    w: &gtk4::Widget,
    rect: MorphRect,
    shape: GlassShape,
    alpha: f64,
    panel: f64,
) -> Option<GlassRegion> {
    if rect.w < 8.0 || rect.h < 8.0 {
        return None;
    }
    // La luz del ratón es de la tarjeta: se va conforme el cristal se convierte en panel.
    let light = 1.0 - panel;
    let (hover, press, fill, grows) = glass_anim(w).map_or((0.0, 0.0, 0.0, false), |a| {
        (a.hover() * light, a.press() * light, a.fill() * light, a.grows())
    });
    let grow = if grows { CC_PRESS_GROW * press } else { 0.0 };
    let (x0, y0) = ((rect.x - grow).round(), (rect.y - grow).round());
    let x1 = (rect.x + rect.w + grow).round();
    let y1 = (rect.y + rect.h + grow).round();
    Some(GlassRegion {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as i32,
        height: (y1 - y0) as i32,
        radius: shape.radius_for(x1 - x0, y1 - y0) as f32,
        is_capsule: shape.is_capsule(),
        exponent: Some(shape.exponent as f32),
        fade: (1.0 - alpha).clamp(0.0, 1.0) as f32,
        panel: panel as f32,
        hover: hover as f32,
        press: press as f32,
        fill: fill as f32,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}

#[cfg(test)]
mod cc_reveal_tests {
    use super::*;

    #[test]
    fn open_reveals_backdrop_then_glass_then_content() {
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 0.0);
        assert!(r.backdrop > 0.6 && r.glass == 0.0 && r.content == 0.0 && !done);
        let (r, _) = cc_reveal_at(true, CcReveal::HIDDEN, 100.0);
        assert!(r.backdrop > r.glass && r.glass > r.content && r.content > r.edit && r.edit > 0.0);
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 420.0);
        assert!(done && r == CcReveal::SHOWN);
    }

    #[test]
    fn close_hides_everything_almost_at_once() {
        let (r, done) = cc_reveal_at(false, CcReveal::SHOWN, 20.0);
        assert!(!done && r.content < 0.6 && r.content == r.backdrop && r.content == r.glass);
        let (r, done) = cc_reveal_at(false, CcReveal::SHOWN, 45.0);
        assert!(done && r == CcReveal::HIDDEN);
    }

    #[test]
    fn reversing_mid_close_never_goes_back() {
        let (mid, _) = cc_reveal_at(false, CcReveal::SHOWN, 20.0);
        let (r, _) = cc_reveal_at(true, mid, 0.0);
        assert!(r.content == mid.content && r.glass == mid.glass && r.backdrop >= mid.backdrop);
        let (r, done) = cc_reveal_at(true, mid, 450.0);
        assert!(done && r == CcReveal::SHOWN);
    }
}

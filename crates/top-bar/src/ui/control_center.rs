use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropTarget, EventControllerKey, GestureClick, Image, Label,
    Orientation, Overlay, Scale, Stack, StackTransitionType, ToggleButton, Window,
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use malus_de_common::config::{ControlCenterConfig, ControlWidgetKind};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{GlassMaterial, GlassRegion, IpcClient, IpcMessage};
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
use crate::ui::{cc_control_panels as control_panels, cc_controls};
use crate::ui::cc_dnd::{
    active_drag_hotspot, active_drag_payload, apply_glass_fill_button, attach_drag_source_with_preview, glass_anim,
    on_glass_change, unpin_widget_from_tray, DragPayload, GlassShape,
};
use crate::ui::cc_glyphs::Glyph;
use crate::ui::cc_grid::{nearest_cell, CcGrid};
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
    refresh_stage: Rc<dyn Fn()>,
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
        crate::ui::cc_dnd::notify_glass();
    }
}

/// Al editar, lo de dentro de una tarjeta no responde: solo se arrastra.
fn set_tile_editing(surface: &gtk4::Widget, editing: bool) {
    if editing {
        surface.add_css_class("cc-tile-editing");
    } else {
        surface.remove_css_class("cc-tile-editing");
    }
    if let Some(content) = surface.downcast_ref::<Overlay>().and_then(|o| o.last_child()) {
        content.set_can_target(!editing);
    }
}

/// Abre el Centro de Control en «Editar controles», desde Ajustes.
pub fn edit_control_center() {
    let handles = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|rt| (rt.toggle_btn.clone(), rt.set_edit_mode_fn.clone(), rt.edit_mode.get()))
    });
    let Some((toggle, set_edit_mode, editing)) = handles else {
        return;
    };
    if editing {
        return;
    }
    toggle.set_active(true);
    // Que se vea llegar antes de empezar a cambiarlo, y lejos del refresco de la apertura, que
    // cancela los submenús.
    glib::timeout_add_local_once(Duration::from_millis(280), move || set_edit_mode(true));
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

/// Sale de «Editar controles» y cierra el Centro de Control: se ha activado otra ventana.
pub fn end_control_center_editing() {
    let toggle = CC_RUNTIME.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|rt| rt.edit_mode.get() && !rt.is_dragging.get())
            .map(|rt| rt.toggle_btn.clone())
    });
    if let Some(toggle) = toggle {
        toggle.set_active(false);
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

/// Pone el botón Organizador visual del Centro de Control según la configuración.
pub fn refresh_stage_manager_state() {
    let refresh = CC_RUNTIME.with(|cell| cell.borrow().as_ref().map(|rt| rt.refresh_stage.clone()));
    if let Some(refresh) = refresh {
        refresh();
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
pub(super) const CC_GRID_SPACING: i32 = 12;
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
/// Lo que hay que quedarse sobre una celda para que las demás tarjetas se aparten.
const CC_DRAG_DWELL: Duration = Duration::from_millis(270);

// Aparición y salida, medidas en macOS fotograma a fotograma. Al abrir, el telón está entero desde el
// primero; 25 ms después entra el contenido con un muelle de respuesta 0,25 s, seguido del cristal y,
// el último, de «Editar controles». Todo se posa desde un 0,7 % más grande, con el centro a media
// pantalla. Al cerrar, el telón se quita de golpe y lo demás se va con el mismo muelle, creciendo.
const CC_REVEAL_OMEGA: f64 = 25.0;
const CC_OPEN_DELAY_MS: f64 = 25.0;
const CC_OPEN_EDIT_DELAY_MS: f64 = 67.0;
const CC_OPEN_TOTAL_MS: f64 = 420.0;
const CC_CLOSE_TOTAL_MS: f64 = 300.0;
/// El cristal va algo por detrás del contenido: su opacidad es la de este elevada a esto.
const CC_GLASS_LAG: f64 = 1.5;
/// Cuánto más grande se ve todo cuando es invisible.
const CC_REVEAL_GROW: f64 = 0.007;

/// Capas animadas del Centro de Control (0 = oculto, 1 = visible).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CcReveal {
    /// Telón desenfocado (compositor).
    backdrop: f64,
    /// Texto e iconos (opacidad de la ventana GTK). De él salen también el cristal y el tamaño.
    content: f64,
    /// Botón «Editar controles», cristal y texto.
    edit: f64,
}

impl CcReveal {
    const HIDDEN: Self = Self { backdrop: 0.0, content: 0.0, edit: 0.0 };
    const SHOWN: Self = Self { backdrop: 1.0, content: 1.0, edit: 1.0 };

    /// Opacidad del cristal de las tarjetas (compositor).
    fn glass(self) -> f64 {
        self.content.powf(CC_GLASS_LAG)
    }

    /// Escala con la que el compositor dibuja las tarjetas y lo que llevan dentro.
    fn zoom(self) -> f64 {
        1.0 + CC_REVEAL_GROW * (1.0 - self.content)
    }
}

/// Estado de las capas a `elapsed_ms` del inicio, partiendo de `from`, y si terminó.
fn cc_reveal_at(is_open: bool, from: CcReveal, elapsed_ms: f64) -> (CcReveal, bool) {
    let (to, total) = if is_open {
        (CcReveal::SHOWN, CC_OPEN_TOTAL_MS)
    } else {
        (CcReveal::HIDDEN, CC_CLOSE_TOTAL_MS)
    };
    if elapsed_ms >= total {
        return (to, true);
    }
    let (delay, edit_delay) = if is_open { (CC_OPEN_DELAY_MS, CC_OPEN_EDIT_DELAY_MS) } else { (0.0, 0.0) };
    let mix = |a: f64, b: f64, delay: f64| a + (b - a) * spring(elapsed_ms - delay, CC_REVEAL_OMEGA);
    let now = CcReveal {
        backdrop: to.backdrop,
        content: mix(from.content, to.content, delay),
        edit: mix(from.edit, to.edit, edit_delay),
    };
    (now, false)
}

/// Inicia (o invierte) la animación hacia abierto/cerrado desde la opacidad actual.
fn start_cc_reveal(rt: &mut ControlCenterRuntime, open: bool) {
    rt.is_open = open;
    rt.anim_from = rt.reveal;
    rt.anim_start = Some(Instant::now());
}

/// Aplica las capas a la ventana, a «Editar controles» y al compositor.
fn apply_cc_reveal(window: &Window, edit_btn: &Button, reveal: CcReveal) {
    let ratio = |of: f64| if of > 0.01 { (reveal.edit / of).clamp(0.0, 1.0) } else { 0.0 };
    window.set_opacity(reveal.content);
    edit_btn.set_opacity(ratio(reveal.content));
    CC_EDIT_REVEAL.with(|c| c.set(ratio(reveal.glass())));
    let zoom = if window.settings().is_gtk_enable_animations() { reveal.zoom() } else { 1.0 };
    let _ = IpcClient::send_command(IpcMessage::SetControlCenterReveal {
        backdrop: reveal.backdrop as f32,
        tiles: reveal.glass() as f32,
        lens: 1.0,
        zoom: zoom as f32,
    });
}

/// Mientras se va, el Centro de Control no recibe el ratón: lo que se pulse es ya de lo de debajo.
fn set_cc_receives_input(window: &Window, on: bool) {
    let Some(surface) = window.surface() else { return };
    // De sobra para cualquier alto: la ventana cambia de tamaño con la rejilla y los paneles.
    let side = if on { 1 << 14 } else { 0 };
    let area = gtk4::cairo::RectangleInt::new(0, 0, side, side);
    surface.set_input_region(&gtk4::cairo::Region::create_rectangle(&area));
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
            apply_cc_reveal(&window, &edit_btn, CcReveal::HIDDEN);
            window.present();
        }
        set_cc_receives_input(&window, true);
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
        set_cc_receives_input(&rt.window, false);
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
            editing: 0.0,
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
        CircleTile::new(
        Glyph::StageManager,
        t("config_ui.widget_stage_manager"),
        t("control_center.stage_manager_tooltip"),
    );
    let mirror_tile =
        CircleTile::new(
        Glyph::Mirror,
        t("config_ui.widget_screen_mirroring"),
        t("control_center.screen_mirroring_tooltip"),
    );
    let dark_tile = CircleTile::new(
        Glyph::DarkMode,
        t("config_ui.widget_dark_mode"),
        t("control_center.dark_mode_tooltip"),
    );
    let desktop_tile = CircleTile::new(
        Glyph::Desktop,
        t("config_ui.widget_desktop_finder"),
        t("control_center.desktop_finder_tooltip"),
    );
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
    let grid = CcGrid::new(&edit_controls_btn);
    main_box.append(&grid);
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
        ("power", control_panels::power(&cc_window)),
        ("battery", control_panels::battery(&cc_window)),
        ("timer", control_panels::timer()),
        ("stopwatch", control_panels::stopwatch()),
        ("alarm", control_panels::alarm()),
        ("open_app", control_panels::open_app(&cc_window)),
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
    let last_sent_glass: Rc<RefCell<Option<(Vec<GlassRegion>, f32)>>> = Rc::new(RefCell::new(None));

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
        let grid = grid.clone();
        let last_sent_c = last_sent_glass.clone();
        let (morph, bounds, morph_glass) =
            (morph.clone(), bounds_in_canvas.clone(), morph_glass.clone());
        let edit_w: gtk4::Widget = edit_controls_btn.clone().upcast();
        let recording_w = recording.clone().upcast::<gtk4::Widget>();
        // Lo que ocupaba la rejilla la última vez que se vio.
        let grid_area = Cell::new(None);
        Rc::new(move || {
            let mut regions = Vec::new();
            let mut editing = 0.0;
            if win_c.is_visible() {
                let morph = morph.borrow();
                let resting_panel = morph.as_ref().is_some_and(|m| m.start.is_none());
                if !resting_panel {
                    let (tiles, edit) = morph
                        .as_ref()
                        .map_or((1.0, 1.0), |m| (m.values.glass, m.values.edit));
                    editing = grid.edit_progress() as f32;
                    if let Some(at) = bounds(grid.upcast_ref()) {
                        for g in grid.glass() {
                            let is_source =
                                morph.as_ref().is_some_and(|m| Some(&m.source) == g.widget.as_ref());
                            let alpha = if is_source { 0.0 } else { tiles * g.alpha };
                            let rect =
                                MorphRect { x: g.rect.x + at.x, y: g.rect.y + at.y, ..g.rect };
                            regions.extend(
                                glass_region(g.widget.as_ref(), rect, g.shape, alpha, 0.0)
                                    .map(|r| GlassRegion { material: g.material, ..r }),
                            );
                        }
                    }
                    let edit = edit
                        * CC_EDIT_REVEAL.with(Cell::get)
                        * (1.0 - grid.edit_progress());
                    let recording = Some((&recording_w, tiles)).filter(|(w, _)| w.is_visible());
                    for (w, alpha) in [(&edit_w, edit)].into_iter().chain(recording) {
                        regions.extend(bounds(w).and_then(|rect| {
                            glass_region(Some(w), rect, GlassShape::CAPSULE, alpha, 0.0)
                        }));
                    }
                    grid_area.set(veil_area(&regions));
                } else {
                    // El telón sigue donde estaba, aunque el panel mida otra cosa.
                    regions.extend(grid_area.get());
                }
                if let Some(m) = morph.as_ref() {
                    if let Some((rect, shape)) = morph_glass(m) {
                        let p = m.values.progress.max(0.001);
                        regions.extend(glass_region(Some(&m.source), rect, shape, 1.0, p));
                    }
                }
            }
            let state = Some((regions, editing));
            if *last_sent_c.borrow() == state {
                return;
            }
            *last_sent_c.borrow_mut() = state.clone();
            let regions = state.map_or_else(Vec::new, |(regions, _)| regions);
            let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions {
                regions,
                editing,
            });
        })
    };
    on_glass_change(send_glass_now.clone());
    canvas.connect_panel_resized(send_glass_now.clone());
    grid.connect_layout(send_glass_now.clone());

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

    // Los controles de la galería añaden el suyo al crear su tarjeta.
    let origins: Rc<RefCell<HashMap<&'static str, gtk4::Widget>>> = Rc::new(RefCell::new(HashMap::from([
        ("wifi", wifi_tile.surface.clone().upcast()),
        ("bluetooth", bt_tile.surface.clone().upcast()),
        ("airdrop", airdrop_tile.surface.clone().upcast()),
        ("mirror", mirror_tile.button.clone().upcast()),
        ("focus", focus_tile.button.clone().upcast()),
        ("clipboard", clipboard_tile.button.clone().upcast()),
        ("display", display_card.surface.clone().upcast()),
        ("sound", sound_card.tile.surface.clone().upcast()),
    ])));

    // Abre el panel `page` desde su tarjeta (nada en modo edición).
    let open_subview: Rc<dyn Fn(&'static str)> = {
        let (morph, stack, open) = (morph.clone(), stack.clone(), subview_open.clone());
        let (run, edit_mode) = (run_morph.clone(), edit_mode.clone());
        let (refreshers, origins) = (refreshers.clone(), origins.clone());
        Rc::new(move |page| {
            if edit_mode.get() || open.get() {
                return;
            }
            let Some(source) = origins.borrow().get(page).cloned() else {
                return;
            };
            let source_shape = glass_anim(&source).map_or(GlassShape::CAPSULE, |a| a.shape());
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
    // Tarjetas en la rejilla: quitar, arrastrar y cambiar de tamaño
    // ==========================================
    let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    // Crea las tarjetas de una disposición que aún no existan: son muchas y casi nunca se usan todas.
    let mount_slot: Rc<RefCell<Option<Rc<dyn Fn(&ControlCenterConfig)>>>> = Rc::default();
    let apply_layout: Rc<dyn Fn(&ControlCenterConfig, Option<ControlWidgetKind>)> = {
        let (grid, edit) = (grid.clone(), edit_mode.clone());
        let (sync, mount) = (sync_glass.clone(), mount_slot.clone());
        Rc::new(move |cfg, dragging| {
            let mount = mount.borrow().clone();
            if let Some(mount) = mount {
                mount(cfg);
            }
            grid.set_layout(cfg, edit.get(), dragging);
            sync();
        })
    };

    /// Arrastre en curso sobre la rejilla.
    #[derive(Default)]
    struct DragPreview {
        /// Disposición al empezar: cada destino se calcula desde ella, así que al alejarse todo
        /// vuelve a su sitio.
        original: Option<ControlCenterConfig>,
        /// Celda bajo la esquina de lo que se arrastra.
        target: Option<(u8, u8)>,
        /// Celda a la que ya se ha hecho sitio.
        applied: Option<(u8, u8)>,
        dwell: Option<glib::SourceId>,
        committed: bool,
    }
    impl DragPreview {
        fn stop_dwell(&mut self) {
            if let Some(id) = self.dwell.take() {
                id.remove();
            }
        }
    }
    let preview: Rc<RefCell<DragPreview>> = Rc::default();

    let drag_begin: Rc<dyn Fn(ControlWidgetKind)> = {
        let (flag, preview, apply) =
            (is_dragging.clone(), preview.clone(), apply_layout.clone());
        Rc::new(move |kind| {
            flag.set(true);
            let original = ControlCenterConfig::load();
            let at = original.widgets.iter().find(|w| w.kind == kind).map(|w| (w.col, w.row));
            apply(&original, Some(kind));
            let mut p = preview.borrow_mut();
            p.stop_dwell();
            *p = DragPreview {
                original: Some(original),
                target: at,
                applied: at,
                ..Default::default()
            };
            crate::ui::status_tray::set_tray_drag_highlight(true);
        })
    };
    let drag_end: Rc<dyn Fn()> = {
        let (flag, preview, rebuild) =
            (is_dragging.clone(), preview.clone(), rebuild_slot.clone());
        Rc::new(move || {
            flag.set(false);
            crate::ui::status_tray::set_tray_drag_highlight(false);
            preview.borrow_mut().stop_dwell();
            if !preview.take().committed {
                if let Some(ref f) = *rebuild.borrow() {
                    f();
                }
            }
        })
    };

    // (tarjeta, de dónde se arrastra fuera del modo edición, qué hacer al cambiar de tamaño)
    type OnSpan = Rc<dyn Fn((u8, u8))>;
    let conn = |t: &ConnTile| -> (gtk4::Widget, gtk4::Widget, OnSpan) {
        let (w, body) = (t.surface.clone().upcast::<gtk4::Widget>(), t.body.clone());
        (w.clone(), w, Rc::new(move |s| body.set_span(s)))
    };
    let button = |t: &ButtonTile| -> (gtk4::Widget, gtk4::Widget, OnSpan) {
        let (w, tile) = (t.button.clone().upcast::<gtk4::Widget>(), t.clone());
        (w.clone(), w, Rc::new(move |s| tile.set_span(s)))
    };
    let toggle = |t: &CircleTile| -> (gtk4::Widget, gtk4::Widget, OnSpan) {
        let (w, tile) = (t.button.clone().upcast::<gtk4::Widget>(), t.clone());
        (w.clone(), w, Rc::new(move |s| tile.set_span(s)))
    };
    let media: gtk4::Widget = media_surface.upcast();
    let (display_span, sound_span) = (display_card.clone(), sound_card.clone());
    let all_tiles: Vec<(ControlWidgetKind, (gtk4::Widget, gtk4::Widget, OnSpan))> = vec![
        (ControlWidgetKind::Wifi, conn(&wifi_tile)),
        (ControlWidgetKind::Bluetooth, conn(&bt_tile)),
        (ControlWidgetKind::AirDrop, conn(&airdrop_tile)),
        (ControlWidgetKind::NowPlaying, (media.clone(), media, Rc::new(|_| {}))),
        (ControlWidgetKind::StageManager, toggle(&stage_tile)),
        (ControlWidgetKind::ScreenMirroring, toggle(&mirror_tile)),
        (ControlWidgetKind::DarkMode, toggle(&dark_tile)),
        (ControlWidgetKind::DesktopFinder, toggle(&desktop_tile)),
        (ControlWidgetKind::Focus, button(&focus_tile)),
        (ControlWidgetKind::Clipboard, button(&clipboard_tile)),
        (
            ControlWidgetKind::Display,
            (
                display_card.surface.clone().upcast(),
                display_card.header.clone().upcast(),
                Rc::new(move |s| display_span.set_span(s)),
            ),
        ),
        (
            ControlWidgetKind::Sound,
            (
                sound_card.tile.surface.clone().upcast(),
                sound_card.tile.header.clone().upcast(),
                Rc::new(move |s| sound_span.set_span(s)),
            ),
        ),
    ];
    let tile_surfaces: Rc<RefCell<Vec<gtk4::Widget>>> = Rc::default();

    let mount_tile: Rc<dyn Fn(ControlWidgetKind, (gtk4::Widget, gtk4::Widget, OnSpan))> = {
        let (grid, surfaces) = (grid.clone(), tile_surfaces.clone());
        let (rebuild_slot, editor_handle) = (rebuild_slot.clone(), editor_handle.clone());
        let (drag_begin, drag_end) = (drag_begin.clone(), drag_end.clone());
        let edit_mode = edit_mode.clone();
        Rc::new(move |kind, (surface, drag_from, on_span)| {
            let (rebuild, editor) = (rebuild_slot.clone(), editor_handle.clone());
            // Quitar deja su hueco: la rejilla no se compacta hasta salir de la edición.
            grid.add_tile(kind, &surface, on_span, move || {
                let mut cfg = ControlCenterConfig::load();
                if cfg.remove_widget_preserve_layout(kind) {
                    let _ = cfg.save();
                    if let Some(ref f) = *rebuild.borrow() {
                        f();
                    }
                    if let Some(ref ed) = *editor.borrow() {
                        ed.refresh();
                    }
                }
            });
            let attach = |from: &gtk4::Widget, only_editing: bool| {
                let (begin, edit) = (drag_begin.clone(), edit_mode.clone());
                attach_drag_source_with_preview(
                    from,
                    &surface,
                    DragPayload::FromControlCenter(kind),
                    only_editing.then(|| -> Rc<dyn Fn() -> bool> { Rc::new(move || edit.get()) }),
                    Some(Rc::new(move || begin(kind))),
                    Some(drag_end.clone()),
                );
            };
            attach(&drag_from, false);
            // Las de barra se arrastran por el título; al editar, desde cualquier parte.
            if drag_from != surface {
                attach(&surface, true);
            }
            set_tile_editing(&surface, edit_mode.get());
            surfaces.borrow_mut().push(surface);
        })
    };
    let own_kinds: Vec<ControlWidgetKind> = all_tiles.iter().map(|(kind, _)| *kind).collect();
    for (kind, parts) in all_tiles {
        mount_tile(kind, parts);
    }
    {
        let mounted = RefCell::new(own_kinds);
        let (edit, toggle) = (edit_mode.clone(), toggle_btn.clone());
        let (open, origins) = (open_subview.clone(), origins.clone());
        *mount_slot.borrow_mut() = Some(Rc::new(move |cfg: &ControlCenterConfig| {
            for kind in cfg.widgets.iter().map(|w| w.kind) {
                if mounted.borrow().contains(&kind) {
                    continue;
                }
                mounted.borrow_mut().push(kind);
                let press: Rc<dyn Fn()> = {
                    let (edit, toggle, open) = (edit.clone(), toggle.clone(), open.clone());
                    Rc::new(move || {
                        if edit.get() || cc_controls::unavailable_reason(kind).is_some() {
                            return;
                        }
                        match cc_controls::panel(kind) {
                            Some(page) if cc_controls::opens_panel(kind) => open(page),
                            _ if cc_controls::closes_panel(kind) => {
                                toggle.set_active(false);
                                glib::timeout_add_local_once(cc_controls::AFTER_CLOSE, move || {
                                    cc_controls::run(kind);
                                });
                            }
                            _ => cc_controls::run(kind),
                        }
                    })
                };
                let menu: Rc<dyn Fn()> = {
                    let open = open.clone();
                    Rc::new(move || {
                        if let Some(page) = cc_controls::panel(kind) {
                            open(page);
                        }
                    })
                };
                let tile = cc_controls::build_tile(kind, press, menu);
                if let Some(page) = cc_controls::panel(kind) {
                    origins.borrow_mut().insert(page, tile.surface.clone());
                }
                if let Some(reason) = cc_controls::unavailable_reason(kind) {
                    tile.surface.set_tooltip_text(Some(reason));
                }
                mount_tile(kind, (tile.surface, tile.drag_from, tile.on_span));
            }
        }));
    }

    // Tirar de la esquina de una tarjeta: salta entre los tamaños que admite.
    {
        let original: Rc<RefCell<Option<ControlCenterConfig>>> = Rc::default();
        let (apply, editor) = (apply_layout.clone(), editor_handle.clone());
        grid.connect_resize(Rc::new(move |kind, size, done| {
            let mut cfg =
                original.borrow_mut().get_or_insert_with(ControlCenterConfig::load).clone();
            let changed = cfg.resize_widget(kind, size);
            if !done {
                apply(&cfg, None);
                return;
            }
            original.take();
            if changed {
                let _ = cfg.save();
                if let Some(ref ed) = *editor.borrow() {
                    ed.refresh();
                }
            }
        }));
    }

    // Función de reconstrucción de la rejilla (carga la configuración guardada y la coloca)
    let rebuild_grid: Rc<dyn Fn()> = {
        let edit_c = edit_mode.clone();
        let apply_c = apply_layout.clone();
        Rc::new(move || {
            let mb_cfg = malus_de_common::config::MenuBarConfig::load();
            let mut cfg = ControlCenterConfig::load();
            let synced = if edit_c.get() {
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

    // Destino único sobre la rejilla: lo arrastrado cae en la celda más cercana a su esquina, y las
    // demás tarjetas se apartan cuando se queda un momento sobre ella.
    {
        let grid_drop = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let cell_under: Rc<dyn Fn(f64, f64) -> (u8, u8)> = {
            let grid = grid.clone();
            Rc::new(move |x, y| {
                let (hx, hy) = active_drag_hotspot();
                nearest_cell(x - hx, y - hy, grid.rows())
            })
        };
        // Disposición con `kind` en `cell`, a partir de la de antes de arrastrar.
        let arranged = |p: &DragPreview, kind: ControlWidgetKind, cell: Option<(u8, u8)>| {
            let mut cfg = p.original.clone().unwrap_or_else(ControlCenterConfig::load);
            let home = cfg.widgets.iter().find(|w| w.kind == kind).map(|w| (w.col, w.row));
            if let Some((col, row)) = cell.filter(|_| cell != home) {
                cfg.place_widget_at(kind, col, row);
            }
            cfg
        };

        let hover: Rc<dyn Fn(f64, f64) -> gdk::DragAction> = {
            let (preview, apply, cell_under) =
                (preview.clone(), apply_layout.clone(), cell_under.clone());
            Rc::new(move |x, y| {
                let Some(payload) = active_drag_payload() else {
                    return gdk::DragAction::MOVE;
                };
                let cell = Some(cell_under(x, y));
                let mut p = preview.borrow_mut();
                if p.target == cell {
                    return gdk::DragAction::MOVE;
                }
                p.target = cell;
                p.stop_dwell();
                if p.applied != cell {
                    let (preview, apply) = (preview.clone(), apply.clone());
                    p.dwell = Some(glib::timeout_add_local_once(CC_DRAG_DWELL, move || {
                        let cfg = {
                            let mut p = preview.borrow_mut();
                            p.dwell = None;
                            p.applied = p.target;
                            arranged(&p, payload.kind(), p.target)
                        };
                        apply(&cfg, Some(payload.kind()));
                    }));
                }
                gdk::DragAction::MOVE
            })
        };
        let (enter, dragging, fresh) = (hover.clone(), is_dragging.clone(), preview.clone());
        grid_drop.connect_enter(move |_, x, y| {
            // Lo que llega de la barra de menús no pasa por `drag_begin`.
            if !dragging.get() {
                fresh.borrow_mut().stop_dwell();
                fresh.take();
            }
            enter(x, y)
        });
        let over = grid.clone();
        grid_drop.connect_motion(move |_, x, y| {
            over.set_drag_position(Some((x, y)));
            hover(x, y)
        });
        {
            let (preview, apply) = (preview.clone(), apply_layout.clone());
            let over = grid.clone();
            grid_drop.connect_leave(move |_| {
                over.set_drag_position(None);
                let original = {
                    let mut p = preview.borrow_mut();
                    if p.committed {
                        return;
                    }
                    p.stop_dwell();
                    p.target = None;
                    p.applied = None;
                    p.original.clone()
                };
                // Fuera de la rejilla, todo vuelve a como estaba.
                let kind = active_drag_payload().map(|p| p.kind());
                apply(&original.unwrap_or_else(ControlCenterConfig::load), kind);
            });
        }
        {
            let (preview, rebuild, editor) =
                (preview.clone(), rebuild_slot.clone(), editor_handle.clone());
            let over = grid.clone();
            grid_drop.connect_drop(move |_, value, x, y| {
                let payload = value
                    .get::<String>()
                    .ok()
                    .and_then(|raw| DragPayload::decode(&raw))
                    .or_else(active_drag_payload);
                let Some(payload) = payload else {
                    return false;
                };
                let kind = payload.kind();
                let cell = cell_under(x, y);
                over.set_drag_position(Some((x, y)));
                let cfg = {
                    let mut p = preview.borrow_mut();
                    p.committed = true;
                    p.stop_dwell();
                    arranged(&p, kind, Some(cell))
                };
                if matches!(payload, DragPayload::FromTray(_)) {
                    unpin_widget_from_tray(kind);
                }
                let _ = cfg.save();
                if let Some(ref f) = *rebuild.borrow() {
                    f();
                }
                if let Some(ref ed) = *editor.borrow() {
                    ed.refresh();
                }
                info!("🎛 [ControlCenter] Soltado {:?} en {:?}", kind, cell);
                true
            });
        }
        grid.add_controller(grid_drop);
    }

    // Respaldo si se suelta en el margen, fuera de la rejilla
    {
        let root_drop = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let (preview, rebuild, editor) =
            (preview.clone(), rebuild_slot.clone(), editor_handle.clone());
        root_drop.connect_drop(move |_, value, _, _| {
            let Some(payload) =
                value.get::<String>().ok().and_then(|raw| DragPayload::decode(&raw))
            else {
                return false;
            };
            preview.borrow_mut().committed = true;
            if let DragPayload::FromTray(kind) = payload {
                unpin_widget_from_tray(kind);
            }
            let mut cfg = ControlCenterConfig::load();
            if cfg.add_widget(payload.kind()) {
                let _ = cfg.save();
            }
            if let Some(ref f) = *rebuild.borrow() {
                f();
            }
            if let Some(ref ed) = *editor.borrow() {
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
            // Al editar, lo de dentro de las tarjetas no responde: solo se arrastran.
            for surface in tile_surfaces.borrow().iter() {
                set_tile_editing(surface, active);
            }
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
                    handle.show(CC_TARGET.with(|c| c.borrow().as_ref().map(|(monitor, _)| monitor.clone())));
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
    // Con el botón derecho se llega al panel también en 1×1, donde solo queda el interruptor.
    for (tile, page) in
        [(&wifi_tile, "wifi"), (&bt_tile, "bluetooth"), (&airdrop_tile, "airdrop")]
    {
        let click = GestureClick::new();
        click.set_button(3);
        let open = opens(page);
        click.connect_released(move |_, _, _, _| open());
        tile.surface.add_controller(click);
    }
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

    // Organizador visual
    let refresh_stage: Rc<dyn Fn()> = {
        let tile = stage_tile.clone();
        Rc::new(move || tile.set_active(super::stage_manager::is_enabled()))
    };
    refresh_stage();
    on_click(&stage_tile.button, {
        let refresh = refresh_stage.clone();
        Rc::new(move || {
            super::stage_manager::toggle();
            refresh();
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
            card.show_muted(false);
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
        let grid_h = grid.clone();
        cc_window.connect_hide(move |_| {
            cancel_h();
            grid_h.settle();
            if tgl_h.is_active() {
                tgl_h.set_active(false);
            }
            *last_h.borrow_mut() = Some((Vec::new(), 0.0));
            let _ = IpcClient::send_command(IpcMessage::SetControlCenterGlassRegions {
                regions: Vec::new(),
                editing: 0.0,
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
            cc_controls::sync_power_mode();
            cc_controls::refresh();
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
            refresh_stage,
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

/// Tarjeta de reproducción (MPRIS D-Bus).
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
                pic.set_texture(None);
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
                pic.set_texture(texture);
            });
        })
    };

    let refresh: Rc<dyn Fn()> = {
        let (title, artist) = (tile.title.clone(), tile.artist.clone());
        let (view, bus) = (tile.clone(), current_bus.clone());
        let buttons = [tile.prev.clone(), tile.play.clone(), tile.next.clone()];
        Rc::new(move || {
            let (title, artist) = (title.clone(), artist.clone());
            let (view, bus) = (view.clone(), bus.clone());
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
                    view.show_playing(false);
                    return;
                };
                *bus.borrow_mut() = media.player_bus.clone();
                set_art(media.art_url.clone().map(|u| (u, media.title.clone())));
                title.set_label(&media.title);
                artist.set_label(&media.artist);
                artist.set_visible(!media.artist.trim().is_empty());
                view.show_playing(media.is_playing);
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
    use malus_de_ui::image_decode::{decode_untrusted_image_bytes, ThumbnailFit};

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
    card.show_muted(muted);
}

/// Región de cristal de `w` (o suelta), con su iluminación actual. `panel` = cuánto tiene de submenú.
pub(crate) fn glass_region(
    w: Option<&gtk4::Widget>,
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
    let (hover, press, fill, grow) = w.and_then(glass_anim).map_or((0.0, 0.0, 0.0, (0.0, 0.0)), |a| {
        (a.hover() * light, a.press() * light, a.fill() * light, a.growth(rect.w, rect.h))
    });
    let (x0, y0) = (rect.x.round(), rect.y.round());
    let x1 = (rect.x + rect.w).round();
    let y1 = (rect.y + rect.h).round();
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
        grow: [(grow.0 * light) as f32, (grow.1 * light) as f32],
        ..Default::default()
    })
}

/// Región invisible con lo que abarca la rejilla: a ella se agarra el telón del compositor.
fn veil_area(regions: &[GlassRegion]) -> Option<GlassRegion> {
    regions
        .iter()
        .filter(|r| r.panel <= 0.0 && r.material == GlassMaterial::Glass)
        .map(|r| (r.x, r.y, r.x + r.width, r.y + r.height))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        .map(|(x0, y0, x1, y1)| GlassRegion {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
            fade: 1.0,
            ..Default::default()
        })
}

#[cfg(test)]
mod cc_reveal_tests {
    use super::*;

    #[test]
    fn the_veil_keeps_the_size_of_the_grid_while_a_panel_is_open() {
        let tile = GlassRegion { x: 10, y: 4, width: 140, height: 64, ..Default::default() };
        let edit = GlassRegion { x: 90, y: 470, width: 120, height: 28, fade: 1.0, ..tile };
        let slot = GlassRegion { y: 700, material: GlassMaterial::Slot, ..tile };
        let panel = GlassRegion { x: 0, y: 0, width: 308, height: 900, panel: 1.0, ..tile };
        let area = veil_area(&[tile, edit, slot, panel]).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (10, 4, 200, 494));
        assert!(!area.is_plain_glass() && area.panel == 0.0);
        assert_eq!(veil_area(&[panel]), None);
    }

    #[test]
    fn open_shows_the_backdrop_at_once_and_then_content_glass_and_edit() {
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 0.0);
        assert!(r.backdrop == 1.0 && r.content == 0.0 && r.zoom() > 1.006 && !done);
        // Opacidades leídas del vídeo, a tantos milisegundos del primer fotograma con el fondo borroso.
        for (ms, seen) in [(50.0, 0.15), (83.0, 0.44), (117.0, 0.70), (150.0, 0.82), (200.0, 0.93)] {
            let (r, _) = cc_reveal_at(true, CcReveal::HIDDEN, ms);
            assert!((r.content - seen).abs() < 0.04, "{ms} ms: {}", r.content);
            assert!(r.content > r.glass() && r.glass() > r.edit * 0.9);
        }
        let (r, done) = cc_reveal_at(true, CcReveal::HIDDEN, 420.0);
        assert!(done && r == CcReveal::SHOWN && r.zoom() == 1.0);
    }

    #[test]
    fn close_drops_the_backdrop_and_fades_the_rest() {
        for (ms, seen) in [(16.0, 0.94), (50.0, 0.63), (83.0, 0.36), (117.0, 0.19), (167.0, 0.07)] {
            let (r, done) = cc_reveal_at(false, CcReveal::SHOWN, ms);
            assert!(!done && r.backdrop == 0.0 && r.edit == r.content);
            assert!((r.content - seen).abs() < 0.06, "{ms} ms: {}", r.content);
        }
        let (r, done) = cc_reveal_at(false, CcReveal::SHOWN, 300.0);
        assert!(done && r == CcReveal::HIDDEN);
    }

    #[test]
    fn reversing_mid_close_never_goes_back() {
        let (mid, _) = cc_reveal_at(false, CcReveal::SHOWN, 60.0);
        let (r, _) = cc_reveal_at(true, mid, 0.0);
        assert!(r.content == mid.content && r.edit == mid.edit && r.backdrop == 1.0);
        let (r, done) = cc_reveal_at(true, mid, 450.0);
        assert!(done && r == CcReveal::SHOWN);
    }
}

use gdk_pixbuf::prelude::*;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, DrawingArea,
    EventControllerKey, EventControllerMotion, GestureClick, GestureDrag, Image, Label,
    Orientation, Overlay, Picture, Popover, Separator, Window,
};
use gtk4_layer_shell::{Edge, Layer, LayerShell};
use libadwaita as adw;
use malus_de_common::config::{DockAppConfig, DockConfig, DockIconAppearance, DockPosition};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{connect_ipc_socket, send_ipc_message, IpcMessage, MinimizedWindowInfo};
use malus_de_common::logging::init_logging;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tracing::{error, info, warn};

static DOCK_RESTARTING_FOR_LANG: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

mod folders;
mod progress;

fn dock_headroom_height(config: &DockConfig) -> i32 {
    config.headroom_height().min(i32::MAX as u32) as i32
}

struct DockLayoutRefs {
    window: ApplicationWindow,
    dock_root: GtkBox,
    dock_bar: Overlay,
    edge_sensor: GtkBox,
    magnification_headroom: GtkBox,
    dock_content: GtkBox,
    apps_box: GtkBox,
    recent_apps_revealer: gtk4::Revealer,
    recent_apps_box: GtkBox,
    graft_revealer: gtk4::Revealer,
    graft_box: GtkBox,
    separator_hit: GtkBox,
    separator: Separator,
    folders_box: GtkBox,
    minimized_box: GtkBox,
    dock_highlights: DrawingArea,
    trash_widget: GtkBox,
    dock_corner_radii: Rc<Cell<(f64, f64)>>,
    dock_refraction_enabled: Rc<Cell<bool>>,
}

struct RecentAppsUiState {
    section_gen: u64,
    items: Vec<(String, gtk4::Revealer, GtkBox)>,
    separator: Option<GtkBox>,
}

impl RecentAppsUiState {
    fn new() -> Self {
        Self {
            section_gen: 0,
            items: Vec::new(),
            separator: None,
        }
    }
}

fn recent_revealer_transition_for(position: DockPosition) -> gtk4::RevealerTransitionType {
    match position {
        DockPosition::Bottom => gtk4::RevealerTransitionType::SlideRight,
        DockPosition::Left | DockPosition::Right => gtk4::RevealerTransitionType::SlideDown,
    }
}

fn dock_app_recent_key(app_cfg: &DockAppConfig) -> String {
    normalized_command_basename(&app_cfg.command)
        .unwrap_or_else(|| app_cfg.name.trim().to_lowercase())
}

fn dock_bar_cross_size(cfg: &DockConfig) -> i32 {
    let edge_pad = ((cfg.icon_size as f64) * 0.308).round().clamp(10.0, 32.0) as i32;
    cfg.icon_size as i32 + edge_pad * 2
}

fn apply_popover_dock_placement(popover: &Popover, position: DockPosition) {
    apply_popover_dock_placement_with_extra(popover, position, 0);
}

fn apply_popover_dock_placement_with_extra(
    popover: &Popover,
    position: DockPosition,
    extra_px: i32,
) {
    apply_popover_dock_placement_aligned(popover, position, extra_px, 0, 0);
}

fn apply_popover_dock_placement_aligned(
    popover: &Popover,
    position: DockPosition,
    extra_px: i32,
    align_x: i32,
    align_y: i32,
) {
    let extra = extra_px.max(0);
    match position {
        DockPosition::Bottom => {
            popover.set_position(gtk4::PositionType::Top);
            popover.set_offset(align_x, POPOVER_SHADOW_GUTTER + 16 - extra);
        }
        DockPosition::Left => {
            popover.set_position(gtk4::PositionType::Right);
            popover.set_offset(-(POPOVER_SHADOW_GUTTER + 14) + extra, align_y);
        }
        DockPosition::Right => {
            popover.set_position(gtk4::PositionType::Left);
            popover.set_offset(POPOVER_SHADOW_GUTTER + 14 - extra, align_y);
        }
    }
}

fn find_ancestor_with_class(widget: &gtk4::Widget, class_name: &str) -> Option<gtk4::Widget> {
    let mut cur = widget.parent();
    while let Some(w) = cur {
        if w.has_css_class(class_name) {
            return Some(w);
        }
        cur = w.parent();
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DockPopoverEdgeAlign {
    Center,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DockPopoverTailAnchor {
    /// Centrada respecto al botón ancla (puede desplazarse si el popover se reubica cerca del borde).
    Center,
    /// Estrictamente centrada en el eje de la burbuja del popover.
    ExactCenter,
    /// Distancia exacta desde el borde inicial (izquierdo/superior) de la superficie del popover.
    FromStart(f64),
    /// Distancia exacta desde el borde final (derecho/inferior) de la superficie del popover.
    FromEnd(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DockPopoverPlacement {
    position: gtk4::PositionType,
    halign: gtk4::Align,
    valign: gtk4::Align,
    offset_x: i32,
    offset_y: i32,
    /// Posición de la cola en el espacio del `DrawingArea` del popover
    /// (`x` para Dock abajo, `y` para Dock izquierda/derecha).
    tail_anchor: DockPopoverTailAnchor,
}

fn is_first_dock_item(btn: &Button, is_pinned: bool, idx: usize) -> bool {
    if let Some(item_box) = btn.parent() {
        if item_box.has_css_class("dock-item-box") {
            if let Some(container) = item_box.parent() {
                if container.prev_sibling().is_none() {
                    return item_box.prev_sibling().is_none();
                }
            }
        }
    }
    is_pinned && idx == 0
}

fn compute_dock_popover_placement(
    position: DockPosition,
    edge_align: DockPopoverEdgeAlign,
    extra_px: i32,
    btn_w: f64,
    btn_h: f64,
    dock_bounds: Option<(f64, f64, f64, f64)>,
) -> DockPopoverPlacement {
    let extra = extra_px.max(0) as f64;
    let g = f64::from(POPOVER_SHADOW_GUTTER);
    const CONTEXT_TAIL_H: f64 = CONTEXT_MENU_TAIL_H;
    // En DockPosition::Bottom, la punta de la cola queda a `g + POPOVER_BODY_BOTTOM_INSET - tail_h`
    // por encima del borde inferior de la superficie del popover (32 + 34.5 - 11 = 55.5 px).
    let tail_from_bottom = g + POPOVER_BODY_BOTTOM_INSET - CONTEXT_TAIL_H;

    match position {
        DockPosition::Bottom => {
            let dock_left = dock_bounds.map(|(x, _, _, _)| x).unwrap_or(-12.0);
            let dock_right = dock_bounds
                .map(|(x, _, w, _)| x + w)
                .unwrap_or(btn_w + 12.0);
            let dock_top = dock_bounds.map(|(_, y, _, _)| y).unwrap_or(-6.0);
            let target_tail_y = dock_top.min(-extra) - 2.0;
            let offset_y = (target_tail_y + tail_from_bottom).round() as i32;

            match edge_align {
                DockPopoverEdgeAlign::Start => {
                    // Con `Align::Start` GTK4 alinea el borde izquierdo de la superficie del popover
                    // con el borde izquierdo de `btn`; descontando el gutter de sombra `g`, el borde
                    // visible de la burbuja queda exactamente a ras del borde exterior izquierdo del Dock.
                    let offset_x = (dock_left - g).round() as i32;
                    let tail_from_start = btn_w * 0.5 - f64::from(offset_x);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Top,
                        halign: gtk4::Align::Start,
                        valign: gtk4::Align::Fill,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromStart(tail_from_start),
                    }
                }
                DockPopoverEdgeAlign::End => {
                    // Con `Align::End` GTK4 alinea el borde derecho de la superficie del popover
                    // con el borde derecho de `btn`; sumando el gutter de sombra `g`, el borde
                    // visible derecho de la burbuja queda exactamente a ras del borde exterior derecho del Dock.
                    let offset_x = (dock_right - btn_w + g).round() as i32;
                    let tail_from_end = btn_w * 0.5 + f64::from(offset_x);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Top,
                        halign: gtk4::Align::End,
                        valign: gtk4::Align::Fill,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromEnd(tail_from_end),
                    }
                }
                DockPopoverEdgeAlign::Center => DockPopoverPlacement {
                    position: gtk4::PositionType::Top,
                    halign: gtk4::Align::Fill,
                    valign: gtk4::Align::Fill,
                    offset_x: 0,
                    offset_y,
                    tail_anchor: DockPopoverTailAnchor::Center,
                },
            }
        }
        DockPosition::Left => {
            let dock_top = dock_bounds.map(|(_, y, _, _)| y).unwrap_or(-12.0);
            let dock_bottom = dock_bounds
                .map(|(_, y, _, h)| y + h)
                .unwrap_or(btn_h + 12.0);
            let dock_right = dock_bounds
                .map(|(x, _, w, _)| x + w)
                .unwrap_or(btn_w + 12.0);
            let target_tail_x = dock_right.max(btn_w + extra) + 2.0;
            let offset_x = (target_tail_x - btn_w - (g - CONTEXT_TAIL_H)).round() as i32;

            match edge_align {
                DockPopoverEdgeAlign::Start => {
                    let offset_y = (dock_top - g).round() as i32;
                    let tail_from_start = btn_h * 0.5 - f64::from(offset_y);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Right,
                        halign: gtk4::Align::Fill,
                        valign: gtk4::Align::Start,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromStart(tail_from_start),
                    }
                }
                DockPopoverEdgeAlign::End => {
                    let offset_y =
                        (dock_bottom - btn_h + g + POPOVER_BODY_BOTTOM_INSET).round() as i32;
                    let tail_from_end = btn_h * 0.5 + f64::from(offset_y);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Right,
                        halign: gtk4::Align::Fill,
                        valign: gtk4::Align::End,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromEnd(tail_from_end),
                    }
                }
                DockPopoverEdgeAlign::Center => DockPopoverPlacement {
                    position: gtk4::PositionType::Right,
                    halign: gtk4::Align::Fill,
                    valign: gtk4::Align::Fill,
                    offset_x,
                    offset_y: 0,
                    tail_anchor: DockPopoverTailAnchor::Center,
                },
            }
        }
        DockPosition::Right => {
            let dock_left = dock_bounds.map(|(x, _, _, _)| x).unwrap_or(-12.0);
            let dock_top = dock_bounds.map(|(_, y, _, _)| y).unwrap_or(-12.0);
            let dock_bottom = dock_bounds
                .map(|(_, y, _, h)| y + h)
                .unwrap_or(btn_h + 12.0);
            let target_tail_x = dock_left.min(-extra) - 2.0;
            let offset_x = (target_tail_x + (g - CONTEXT_TAIL_H)).round() as i32;

            match edge_align {
                DockPopoverEdgeAlign::Start => {
                    let offset_y = (dock_top - g).round() as i32;
                    let tail_from_start = btn_h * 0.5 - f64::from(offset_y);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Left,
                        halign: gtk4::Align::Fill,
                        valign: gtk4::Align::Start,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromStart(tail_from_start),
                    }
                }
                DockPopoverEdgeAlign::End => {
                    let offset_y =
                        (dock_bottom - btn_h + g + POPOVER_BODY_BOTTOM_INSET).round() as i32;
                    let tail_from_end = btn_h * 0.5 + f64::from(offset_y);
                    DockPopoverPlacement {
                        position: gtk4::PositionType::Left,
                        halign: gtk4::Align::Fill,
                        valign: gtk4::Align::End,
                        offset_x,
                        offset_y,
                        tail_anchor: DockPopoverTailAnchor::FromEnd(tail_from_end),
                    }
                }
                DockPopoverEdgeAlign::Center => DockPopoverPlacement {
                    position: gtk4::PositionType::Left,
                    halign: gtk4::Align::Fill,
                    valign: gtk4::Align::Fill,
                    offset_x,
                    offset_y: 0,
                    tail_anchor: DockPopoverTailAnchor::Center,
                },
            }
        }
    }
}

fn apply_dock_popover_placement(
    popover: &Popover,
    tail_anchor_cell: &Cell<DockPopoverTailAnchor>,
    position: DockPosition,
    edge_align: DockPopoverEdgeAlign,
    extra_px: i32,
    btn: &Button,
) {
    apply_dock_popover_placement_for_widget(
        popover,
        tail_anchor_cell,
        position,
        edge_align,
        extra_px,
        btn.upcast_ref(),
    );
}

fn apply_dock_popover_placement_for_widget(
    popover: &Popover,
    tail_anchor_cell: &Cell<DockPopoverTailAnchor>,
    position: DockPosition,
    edge_align: DockPopoverEdgeAlign,
    extra_px: i32,
    anchor: &gtk4::Widget,
) {
    let dock_bounds = find_ancestor_with_class(anchor, "dock-bar-anim")
        .and_then(|dock_bar| dock_bar.compute_bounds(anchor))
        .map(|b| {
            (
                f64::from(b.x()),
                f64::from(b.y()),
                f64::from(b.width()),
                f64::from(b.height()),
            )
        });
    let btn_w = f64::from(anchor.width().max(24));
    let btn_h = f64::from(anchor.height().max(24));
    let placement =
        compute_dock_popover_placement(position, edge_align, extra_px, btn_w, btn_h, dock_bounds);
    tail_anchor_cell.set(placement.tail_anchor);
    popover.set_position(placement.position);
    popover.set_halign(placement.halign);
    popover.set_valign(placement.valign);
    popover.set_offset(placement.offset_x, placement.offset_y);
}

fn apply_tooltip_dock_placement_with_extra(
    popover: &Popover,
    position: DockPosition,
    extra_px: i32,
) {
    let extra = extra_px.max(0);
    match position {
        DockPosition::Bottom => {
            popover.set_position(gtk4::PositionType::Top);
            popover.set_offset(0, POPOVER_SHADOW_GUTTER + 10 - extra);
        }
        DockPosition::Left => {
            popover.set_position(gtk4::PositionType::Right);
            popover.set_offset(-(POPOVER_SHADOW_GUTTER + 10) + extra, 0);
        }
        DockPosition::Right => {
            popover.set_position(gtk4::PositionType::Left);
            popover.set_offset(POPOVER_SHADOW_GUTTER + 10 - extra, 0);
        }
    }
}

fn dock_button_zoom_extra_px(btn: &Button, position: DockPosition) -> i32 {
    if let Some(placeholder) =
        find_dock_widget_with_class(btn.upcast_ref(), "dock-icon-placeholder")
    {
        let w = placeholder.width_request();
        let h = placeholder.height_request();
        if w > 0 && h > 0 {
            return match position {
                DockPosition::Bottom => (w - h).max(0),
                DockPosition::Left | DockPosition::Right => (h - w).max(0),
            };
        }
    }
    match position {
        DockPosition::Bottom => (btn.width() - btn.height()).max(0),
        DockPosition::Left | DockPosition::Right => (btn.height() - btn.width()).max(0),
    }
}

fn dock_item_cross_alignment(position: DockPosition) -> (gtk4::Align, gtk4::Align) {
    match position {
        DockPosition::Bottom => (gtk4::Align::Center, gtk4::Align::End),
        DockPosition::Left => (gtk4::Align::Start, gtk4::Align::Center),
        DockPosition::Right => (gtk4::Align::End, gtk4::Align::Center),
    }
}

fn sync_dock_item_child_alignment(widget: &gtk4::Widget, position: DockPosition) {
    if widget.is::<Popover>() {
        return;
    }
    let (cross_h, cross_v) = dock_item_cross_alignment(position);
    if widget.is::<Button>()
        || widget.is::<Overlay>()
        || widget.is::<gtk4::Stack>()
        || widget.has_css_class("dock-icon-shadow")
        || widget.has_css_class("dock-folder-open-chevron")
        || widget.has_css_class("dock-folder-stack-front-icon")
        || widget.has_css_class("dock-progress-overlay")
        || widget.has_css_class("dock-window-card")
        || widget.has_css_class("dock-primary-icon")
    {
        widget.set_halign(cross_h);
        widget.set_valign(cross_v);
    }
    if widget.has_css_class("dock-icon-inset") {
        widget.set_margin_top(0);
        widget.set_margin_bottom(if position == DockPosition::Bottom { 5 } else { 0 });
        widget.set_margin_start(if position == DockPosition::Left { 5 } else { 0 });
        widget.set_margin_end(if position == DockPosition::Right { 5 } else { 0 });
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        sync_dock_item_child_alignment(&c, position);
        child = c.next_sibling();
    }
}

fn apply_dock_item_geometry(item: &GtkBox, position: DockPosition) {
    let (cross_h, cross_v) = dock_item_cross_alignment(position);
    item.set_orientation(if position == DockPosition::Bottom {
        Orientation::Vertical
    } else {
        Orientation::Horizontal
    });
    item.set_halign(cross_h);
    item.set_valign(cross_v);

    let mut main_child: Option<gtk4::Widget> = None;
    let mut indicator_child: Option<gtk4::Widget> = None;
    let mut child = item.first_child();
    while let Some(c) = child {
        if c.has_css_class("dock-indicator") {
            indicator_child = Some(c.clone());
        } else {
            main_child = Some(c.clone());
        }
        child = c.next_sibling();
    }

    if let (Some(main), Some(indicator)) = (main_child, indicator_child) {
        indicator.set_halign(cross_h);
        indicator.set_valign(cross_v);
        sync_dock_item_child_alignment(&main, position);
        match position {
            DockPosition::Left => {
                item.reorder_child_after(&main, Some(&indicator));
            }
            DockPosition::Bottom | DockPosition::Right => {
                item.reorder_child_after(&indicator, Some(&main));
            }
        }
    }
}

fn sync_all_dock_items_geometry(refs: &DockLayoutRefs, position: DockPosition) {
    let is_horizontal = position == DockPosition::Bottom;
    let mut child = refs.apps_box.first_child();
    while let Some(c) = child {
        if let Ok(item) = c.clone().downcast::<GtkBox>() {
            apply_dock_item_geometry(&item, position);
        } else if let Ok(sep) = c.clone().downcast::<Separator>() {
            sep.set_orientation(if is_horizontal {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            });
            sep.set_halign(gtk4::Align::Fill);
            sep.set_valign(if is_horizontal {
                gtk4::Align::End
            } else {
                gtk4::Align::Center
            });
        }
        child = c.next_sibling();
    }
    let mut recent_child = refs.recent_apps_box.first_child();
    while let Some(c) = recent_child {
        if let Ok(rev) = c.clone().downcast::<gtk4::Revealer>() {
            rev.set_transition_type(recent_revealer_transition_for(position));
            if let Some(inner) = rev.child().and_then(|w| w.downcast::<GtkBox>().ok()) {
                apply_dock_item_geometry(&inner, position);
            }
        } else if let Ok(item) = c.clone().downcast::<GtkBox>() {
            apply_dock_item_geometry(&item, position);
        } else if let Ok(sep) = c.clone().downcast::<Separator>() {
            sep.set_orientation(if is_horizontal {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            });
            sep.set_halign(gtk4::Align::Fill);
            sep.set_valign(if is_horizontal {
                gtk4::Align::End
            } else {
                gtk4::Align::Center
            });
        }
        recent_child = c.next_sibling();
    }
    let mut graft_child = refs.graft_box.first_child();
    while let Some(c) = graft_child {
        if let Ok(item) = c.clone().downcast::<GtkBox>() {
            apply_dock_item_geometry(&item, position);
        } else if let Ok(sep) = c.clone().downcast::<Separator>() {
            sep.set_orientation(if is_horizontal {
                Orientation::Vertical
            } else {
                Orientation::Horizontal
            });
            sep.set_halign(gtk4::Align::Fill);
            sep.set_valign(if is_horizontal {
                gtk4::Align::End
            } else {
                gtk4::Align::Center
            });
        }
        graft_child = c.next_sibling();
    }
    let mut folder_child = refs.folders_box.first_child();
    while let Some(c) = folder_child {
        if let Ok(item) = c.clone().downcast::<GtkBox>() {
            apply_dock_item_geometry(&item, position);
        }
        folder_child = c.next_sibling();
    }
    let mut min_child = refs.minimized_box.first_child();
    while let Some(c) = min_child {
        if let Ok(item) = c.clone().downcast::<GtkBox>() {
            apply_dock_item_geometry(&item, position);
        }
        min_child = c.next_sibling();
    }
    apply_dock_item_geometry(&refs.trash_widget, position);
}

const DOCK_AUTO_HIDE_ANIM_SPEED_IN: f64 = 16.5;
const DOCK_AUTO_HIDE_ANIM_SPEED_OUT: f64 = 15.5;
const DOCK_AUTO_HIDE_EPSILON_PX: f64 = 0.6;
const DOCK_AUTO_HIDE_SHADOW_CLEARANCE_PX: i32 = 30;

struct DockAutoHideAnimState {
    position: DockPosition,
    current_margin: f64,
    target_margin: f64,
    shown_margin: f64,
    hidden_margin: f64,
    last_applied_margin: i32,
    target_revealed: bool,
    collapsed: bool,
    running: bool,
    last_tick: Option<Instant>,
}

impl Default for DockAutoHideAnimState {
    fn default() -> Self {
        Self {
            position: DockPosition::Bottom,
            current_margin: 6.0,
            target_margin: 6.0,
            shown_margin: 6.0,
            hidden_margin: -110.0,
            last_applied_margin: 6,
            target_revealed: true,
            collapsed: false,
            running: false,
            last_tick: None,
        }
    }
}

thread_local! {
    static DOCK_AUTO_HIDE_ANIM: RefCell<DockAutoHideAnimState> =
        RefCell::new(DockAutoHideAnimState::default());
    static DOCK_AUTO_HIDE_HIDE_GEN: Cell<u64> = const { Cell::new(0) };
}

fn dock_auto_hide_layer_edge(position: DockPosition) -> Edge {
    match position {
        DockPosition::Bottom => Edge::Bottom,
        DockPosition::Left => Edge::Left,
        DockPosition::Right => Edge::Right,
    }
}

fn dock_auto_hide_hidden_margin(cfg: &DockConfig) -> f64 {
    let cross = dock_bar_cross_size(cfg);
    -((cross + cfg.floating_gap as i32 + DOCK_AUTO_HIDE_SHADOW_CLEARANCE_PX) as f64)
}

fn step_dock_auto_hide_margin(current: f64, target: f64, dt_secs: f64, speed: f64) -> f64 {
    let diff = target - current;
    if diff.abs() <= DOCK_AUTO_HIDE_EPSILON_PX {
        return target;
    }
    let alpha = 1.0 - (-dt_secs.clamp(0.004, 0.05) * speed).exp();
    let next = current + diff * alpha;
    if (target - next).abs() <= DOCK_AUTO_HIDE_EPSILON_PX {
        target
    } else {
        next
    }
}

fn dock_auto_hide_opacity(current_margin: f64, shown_margin: f64, hidden_margin: f64) -> f64 {
    let span = (shown_margin - hidden_margin).max(1.0);
    let progress = ((current_margin - hidden_margin) / span).clamp(0.0, 1.0);
    if progress >= 0.22 {
        1.0
    } else {
        (progress / 0.22).clamp(0.0, 1.0)
    }
}

fn collapse_dock_hidden_surface(refs: &DockLayoutRefs) {
    refs.dock_bar.set_visible(false);
    refs.magnification_headroom.set_visible(false);
    refs.window.set_opacity(0.0);
    update_dock_surface_input_region(&refs.window, false, 1, 1);
    refs.window.set_default_size(1, 1);
    refs.window.queue_resize();
}

fn ensure_dock_auto_hide_animation_loop(refs: &Rc<DockLayoutRefs>) {
    let should_start = DOCK_AUTO_HIDE_ANIM.with(|cell| {
        let mut st = cell.borrow_mut();
        if st.running {
            false
        } else {
            st.running = true;
            st.last_tick = Some(Instant::now());
            true
        }
    });
    if !should_start {
        return;
    }

    let refs_loop = refs.clone();
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let now = Instant::now();
        let supported = gtk4_layer_shell::is_supported();
        let mut apply_margin: Option<(Edge, i32)> = None;
        let mut apply_opacity: Option<f64> = None;
        let mut finish_revealed = false;
        let mut finish_collapsed = false;
        let mut keep_running = false;

        DOCK_AUTO_HIDE_ANIM.with(|cell| {
            let mut st = cell.borrow_mut();
            if !st.running {
                return;
            }
            let prev = st.last_tick.replace(now).unwrap_or(now);
            let dt = now
                .saturating_duration_since(prev)
                .as_secs_f64()
                .clamp(0.004, 0.05);
            let speed = if st.target_revealed {
                DOCK_AUTO_HIDE_ANIM_SPEED_IN
            } else {
                DOCK_AUTO_HIDE_ANIM_SPEED_OUT
            };
            st.current_margin =
                step_dock_auto_hide_margin(st.current_margin, st.target_margin, dt, speed);
            let desired_margin = st.current_margin.round() as i32;
            if supported && desired_margin != st.last_applied_margin {
                st.last_applied_margin = desired_margin;
                apply_margin = Some((dock_auto_hide_layer_edge(st.position), desired_margin));
            }
            let settled = (st.current_margin - st.target_margin).abs() <= DOCK_AUTO_HIDE_EPSILON_PX;
            if settled {
                st.current_margin = st.target_margin;
                let final_margin = st.target_margin.round() as i32;
                if supported && final_margin != st.last_applied_margin {
                    st.last_applied_margin = final_margin;
                    apply_margin = Some((dock_auto_hide_layer_edge(st.position), final_margin));
                }
                st.running = false;
                st.last_tick = None;
                if st.target_revealed {
                    st.collapsed = false;
                    apply_opacity = Some(1.0);
                    finish_revealed = true;
                } else {
                    st.collapsed = true;
                    apply_opacity = Some(0.0);
                    finish_collapsed = true;
                }
            } else {
                apply_opacity = Some(dock_auto_hide_opacity(
                    st.current_margin,
                    st.shown_margin,
                    st.hidden_margin,
                ));
                keep_running = true;
            }
        });

        if let Some((edge, margin)) = apply_margin {
            refs_loop.window.set_margin(edge, margin);
        }
        if let Some(opacity) = apply_opacity {
            refs_loop.window.set_opacity(opacity);
        }
        if finish_revealed {
            queue_dock_resize_mode(
                &refs_loop.window,
                &refs_loop.dock_root,
                &refs_loop.dock_bar,
                true,
            );
        } else if finish_collapsed {
            collapse_dock_hidden_surface(&refs_loop);
        }

        if keep_running {
            glib::ControlFlow::Continue
        } else {
            glib::ControlFlow::Break
        }
    });
}

fn set_dock_auto_hide_visibility(
    refs: &Rc<DockLayoutRefs>,
    cfg: &DockConfig,
    target_revealed: bool,
) {
    if target_revealed {
        DOCK_AUTO_HIDE_HIDE_GEN.with(|g| g.set(g.get().wrapping_add(1)));
    }
    let shown_margin = cfg.floating_gap as f64;
    let hidden_margin = dock_auto_hide_hidden_margin(cfg);
    let edge = dock_auto_hide_layer_edge(cfg.position);
    let supported = gtk4_layer_shell::is_supported();

    enum Transition {
        Noop,
        ExpandAndAnimate(i32),
        Animate,
    }

    let transition = DOCK_AUTO_HIDE_ANIM.with(|cell| {
        let mut st = cell.borrow_mut();
        st.position = cfg.position;
        st.shown_margin = shown_margin;
        st.hidden_margin = hidden_margin;
        if target_revealed {
            st.target_revealed = true;
            st.target_margin = shown_margin;
            if st.collapsed || !refs.dock_bar.is_visible() {
                st.collapsed = false;
                st.current_margin = hidden_margin;
                st.last_applied_margin = hidden_margin.round() as i32;
                Transition::ExpandAndAnimate(st.last_applied_margin)
            } else if (st.current_margin - shown_margin).abs() > DOCK_AUTO_HIDE_EPSILON_PX {
                Transition::Animate
            } else {
                Transition::Noop
            }
        } else {
            st.target_revealed = false;
            st.target_margin = hidden_margin;
            if st.collapsed && !refs.dock_bar.is_visible() {
                Transition::Noop
            } else {
                Transition::Animate
            }
        }
    });

    match transition {
        Transition::Noop => {}
        Transition::ExpandAndAnimate(start_margin) => {
            if supported {
                refs.window.set_margin(edge, start_margin);
            }
            refs.magnification_headroom.set_visible(true);
            refs.dock_bar.set_visible(true);
            refs.window.set_opacity(0.0);
            queue_dock_resize_mode(&refs.window, &refs.dock_root, &refs.dock_bar, true);
            ensure_dock_auto_hide_animation_loop(refs);
        }
        Transition::Animate => {
            ensure_dock_auto_hide_animation_loop(refs);
        }
    }
}

fn apply_dock_layout_config(
    refs: &Rc<DockLayoutRefs>,
    cfg: &DockConfig,
    auto_hide_revealed: bool,
    has_minimized_windows: bool,
    animate_visibility: bool,
) {
    let is_horizontal = cfg.position == DockPosition::Bottom;
    let is_revealed = !cfg.auto_hide || auto_hide_revealed;
    let edge_pad = ((cfg.icon_size as f64) * 0.308).round().clamp(10.0, 32.0) as i32;
    let dock_content_spacing = (edge_pad as f64 * 0.45).round().clamp(4.0, 14.0) as i32;

    DOCK_CURRENT_POSITION.set(cfg.position);
    apply_dock_scale_css(cfg);
    let (r_top, r_bot) = cfg.dock_corner_radii();
    refs.dock_corner_radii.set((r_top as f64, r_bot as f64));
    refs.dock_refraction_enabled
        .set(cfg.effective_refraction_enabled());
    refs.dock_highlights.queue_draw();

    if gtk4_layer_shell::is_supported() {
        refs.window
            .set_anchor(Edge::Bottom, cfg.position == DockPosition::Bottom);
        refs.window
            .set_anchor(Edge::Left, cfg.position == DockPosition::Left);
        refs.window
            .set_anchor(Edge::Right, cfg.position == DockPosition::Right);
        refs.window.set_anchor(Edge::Top, false);

        let gap = cfg.floating_gap as i32;
        refs.window.set_margin(
            Edge::Bottom,
            if cfg.position == DockPosition::Bottom {
                gap
            } else {
                0
            },
        );
        refs.window.set_margin(
            Edge::Left,
            if cfg.position == DockPosition::Left {
                gap
            } else {
                0
            },
        );
        refs.window.set_margin(
            Edge::Right,
            if cfg.position == DockPosition::Right {
                gap
            } else {
                0
            },
        );
        refs.window.set_margin(Edge::Top, 0);

        if cfg.auto_hide {
            refs.window.set_exclusive_zone(0);
        } else if is_horizontal {
            refs.window.auto_exclusive_zone_enable();
        } else {
            // Excluir únicamente la anchura visible de la barra (sin magnification_headroom)
            // para no desplazar ventanas ni agregar padding al top-bar.
            refs.window
                .set_exclusive_zone(dock_bar_cross_size(cfg) + gap);
        }
    }

    refs.dock_root.set_orientation(if is_horizontal {
        Orientation::Vertical
    } else {
        Orientation::Horizontal
    });
    let headroom = dock_headroom_height(cfg);
    match cfg.position {
        DockPosition::Bottom => {
            refs.magnification_headroom.set_size_request(-1, headroom);
            refs.dock_root
                .reorder_child_after(&refs.dock_bar, Some(&refs.magnification_headroom));
            refs.dock_root
                .reorder_child_after(&refs.edge_sensor, Some(&refs.dock_bar));
        }
        DockPosition::Left => {
            refs.magnification_headroom.set_size_request(headroom, -1);
            refs.dock_root
                .reorder_child_after(&refs.dock_bar, Some(&refs.edge_sensor));
            refs.dock_root
                .reorder_child_after(&refs.magnification_headroom, Some(&refs.dock_bar));
        }
        DockPosition::Right => {
            refs.magnification_headroom.set_size_request(headroom, -1);
            refs.dock_root
                .reorder_child_after(&refs.dock_bar, Some(&refs.magnification_headroom));
            refs.dock_root
                .reorder_child_after(&refs.edge_sensor, Some(&refs.dock_bar));
        }
    }
    refs.magnification_headroom.set_visible(is_revealed || animate_visibility);

    match cfg.position {
        DockPosition::Bottom => {
            refs.dock_bar.set_halign(gtk4::Align::Center);
            refs.dock_bar.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.dock_bar.set_halign(gtk4::Align::Start);
            refs.dock_bar.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.dock_bar.set_halign(gtk4::Align::End);
            refs.dock_bar.set_valign(gtk4::Align::Center);
        }
    }

    refs.dock_content.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    refs.dock_content.set_spacing(dock_content_spacing);
    refs.apps_box.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    refs.apps_box.set_spacing(edge_pad);
    match cfg.position {
        DockPosition::Bottom => {
            refs.apps_box.set_halign(gtk4::Align::Start);
            refs.apps_box.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.apps_box.set_halign(gtk4::Align::Start);
            refs.apps_box.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.apps_box.set_halign(gtk4::Align::End);
            refs.apps_box.set_valign(gtk4::Align::Center);
        }
    }
    refs.apps_box.set_margin_bottom(0);

    refs.recent_apps_revealer
        .set_transition_type(recent_revealer_transition_for(cfg.position));
    refs.recent_apps_box.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    refs.recent_apps_box.set_spacing(edge_pad);
    match cfg.position {
        DockPosition::Bottom => {
            refs.recent_apps_revealer.set_halign(gtk4::Align::Start);
            refs.recent_apps_revealer.set_valign(gtk4::Align::End);
            refs.recent_apps_box.set_halign(gtk4::Align::Start);
            refs.recent_apps_box.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.recent_apps_revealer.set_halign(gtk4::Align::Start);
            refs.recent_apps_revealer.set_valign(gtk4::Align::Center);
            refs.recent_apps_box.set_halign(gtk4::Align::Start);
            refs.recent_apps_box.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.recent_apps_revealer.set_halign(gtk4::Align::End);
            refs.recent_apps_revealer.set_valign(gtk4::Align::Center);
            refs.recent_apps_box.set_halign(gtk4::Align::End);
            refs.recent_apps_box.set_valign(gtk4::Align::Center);
        }
    }

    refs.graft_revealer
        .set_transition_type(recent_revealer_transition_for(cfg.position));
    refs.graft_box.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    refs.graft_box.set_spacing(edge_pad);
    match cfg.position {
        DockPosition::Bottom => {
            refs.graft_revealer.set_halign(gtk4::Align::Start);
            refs.graft_revealer.set_valign(gtk4::Align::End);
            refs.graft_box.set_halign(gtk4::Align::Start);
            refs.graft_box.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.graft_revealer.set_halign(gtk4::Align::Start);
            refs.graft_revealer.set_valign(gtk4::Align::Center);
            refs.graft_box.set_halign(gtk4::Align::Start);
            refs.graft_box.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.graft_revealer.set_halign(gtk4::Align::End);
            refs.graft_revealer.set_valign(gtk4::Align::Center);
            refs.graft_box.set_halign(gtk4::Align::End);
            refs.graft_box.set_valign(gtk4::Align::Center);
        }
    }

    refs.separator_hit.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    if is_horizontal {
        refs.separator_hit.set_halign(gtk4::Align::Center);
        refs.separator_hit.set_valign(gtk4::Align::End);
    } else {
        refs.separator_hit.set_halign(gtk4::Align::Fill);
        refs.separator_hit.set_valign(gtk4::Align::Center);
    }
    refs.separator.set_orientation(if is_horizontal {
        Orientation::Vertical
    } else {
        Orientation::Horizontal
    });
    refs.separator.set_halign(gtk4::Align::Center);
    refs.separator.set_valign(gtk4::Align::Center);

    refs.folders_box.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    refs.folders_box.set_spacing(edge_pad);
    match cfg.position {
        DockPosition::Bottom => {
            refs.folders_box.set_halign(gtk4::Align::Center);
            refs.folders_box.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.folders_box.set_halign(gtk4::Align::Start);
            refs.folders_box.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.folders_box.set_halign(gtk4::Align::End);
            refs.folders_box.set_valign(gtk4::Align::Center);
        }
    }
    refs.folders_box
        .set_visible(!cfg.folders.is_empty() || refs.folders_box.first_child().is_some());

    refs.minimized_box.set_orientation(if is_horizontal {
        Orientation::Horizontal
    } else {
        Orientation::Vertical
    });
    match cfg.position {
        DockPosition::Bottom => {
            refs.minimized_box.set_halign(gtk4::Align::Center);
            refs.minimized_box.set_valign(gtk4::Align::End);
        }
        DockPosition::Left => {
            refs.minimized_box.set_halign(gtk4::Align::Start);
            refs.minimized_box.set_valign(gtk4::Align::Center);
        }
        DockPosition::Right => {
            refs.minimized_box.set_halign(gtk4::Align::End);
            refs.minimized_box.set_valign(gtk4::Align::Center);
        }
    }
    refs.minimized_box
        .set_visible(has_minimized_windows && !cfg.minimize_to_app_icon);

    sync_all_dock_items_geometry(refs, cfg.position);

    refs.edge_sensor.set_size_request(0, 0);
    refs.edge_sensor.set_visible(false);

    let shown_margin = cfg.floating_gap as f64;
    let hidden_margin = dock_auto_hide_hidden_margin(cfg);
    if animate_visibility {
        // Preservar visibilidad actual y deslizar suavemente hacia el nuevo estado
        let currently_collapsed = DOCK_AUTO_HIDE_ANIM.with(|cell| cell.borrow().collapsed);
        if is_revealed && !currently_collapsed {
            refs.magnification_headroom.set_visible(true);
            refs.dock_bar.set_visible(true);
            refs.window.set_opacity(1.0);
            DOCK_AUTO_HIDE_ANIM.with(|cell| {
                let mut st = cell.borrow_mut();
                st.position = cfg.position;
                st.shown_margin = shown_margin;
                st.hidden_margin = hidden_margin;
                st.current_margin = shown_margin;
                st.target_margin = shown_margin;
                st.last_applied_margin = shown_margin.round() as i32;
                st.target_revealed = true;
                st.collapsed = false;
                st.running = false;
                st.last_tick = None;
            });
            queue_dock_resize_mode(&refs.window, &refs.dock_root, &refs.dock_bar, true);
        } else {
            // Restaurar el margen actual antes de iniciar el deslizamiento para evitar saltos
            let current_edge_margin = DOCK_AUTO_HIDE_ANIM.with(|cell| {
                let st = cell.borrow();
                if st.position == cfg.position {
                    st.current_margin.round() as i32
                } else if is_revealed {
                    shown_margin.round() as i32
                } else {
                    hidden_margin.round() as i32
                }
            });
            if gtk4_layer_shell::is_supported() {
                refs.window
                    .set_margin(dock_auto_hide_layer_edge(cfg.position), current_edge_margin);
            }
            set_dock_auto_hide_visibility(refs, cfg, is_revealed);
        }
    } else {
        DOCK_AUTO_HIDE_ANIM.with(|cell| {
            let mut st = cell.borrow_mut();
            st.position = cfg.position;
            st.shown_margin = shown_margin;
            st.hidden_margin = hidden_margin;
            st.target_revealed = is_revealed;
            st.running = false;
            st.last_tick = None;
            if is_revealed {
                st.current_margin = shown_margin;
                st.target_margin = shown_margin;
                st.last_applied_margin = shown_margin.round() as i32;
                st.collapsed = false;
            } else {
                st.current_margin = hidden_margin;
                st.target_margin = hidden_margin;
                st.last_applied_margin = hidden_margin.round() as i32;
                st.collapsed = true;
            }
        });
        if is_revealed {
            refs.magnification_headroom.set_visible(true);
            refs.dock_bar.set_visible(true);
            refs.window.set_opacity(1.0);
            queue_dock_resize_mode(&refs.window, &refs.dock_root, &refs.dock_bar, true);
        } else {
            if gtk4_layer_shell::is_supported() {
                refs.window.set_margin(
                    dock_auto_hide_layer_edge(cfg.position),
                    hidden_margin.round() as i32,
                );
            }
            collapse_dock_hidden_surface(refs);
        }
    }
}

fn apply_dock_icons_size_in_place(
    refs: &DockLayoutRefs,
    base_size: i32,
    animations: &Rc<RefCell<Vec<IconSizeAnimation>>>,
    is_hovered: bool,
) {
    let pos = DOCK_CURRENT_POSITION.get();
    let mut anims = animations.borrow_mut();
    if is_hovered {
        for anim in anims.iter_mut() {
            anim.base_size = base_size;
            anim.target_size = anim.target_size.max(base_size as f64);
        }
    } else {
        anims.clear();
    }
    drop(anims);

    let mut child = refs.apps_box.first_child();
    while let Some(c) = child {
        update_icon_size_recursive(&c, base_size, base_size, pos);
        child = c.next_sibling();
    }
    let mut recent_child = refs.recent_apps_box.first_child();
    while let Some(c) = recent_child {
        update_icon_size_recursive(&c, base_size, base_size, pos);
        recent_child = c.next_sibling();
    }
    let mut graft_child = refs.graft_box.first_child();
    while let Some(c) = graft_child {
        update_icon_size_recursive(&c, base_size, base_size, pos);
        graft_child = c.next_sibling();
    }
    let mut folder_child = refs.folders_box.first_child();
    while let Some(c) = folder_child {
        update_icon_size_recursive(&c, base_size, base_size, pos);
        folder_child = c.next_sibling();
    }
    let mut min_child = refs.minimized_box.first_child();
    while let Some(c) = min_child {
        update_icon_size_recursive(&c, base_size, base_size, pos);
        min_child = c.next_sibling();
    }
    update_icon_size_recursive(refs.trash_widget.upcast_ref(), base_size, base_size, pos);
    queue_dock_icon_backgrounds(refs.dock_content.upcast_ref());
    queue_dock_resize(&refs.window, &refs.dock_root, &refs.dock_bar);
    let win = refs.window.clone();
    let root = refs.dock_root.clone();
    let bar = refs.dock_bar.clone();
    glib::idle_add_local_once(move || {
        queue_dock_resize(&win, &root, &bar);
    });
}

fn sync_dock_indicators(
    indicators: &Rc<RefCell<Vec<(Vec<String>, Label)>>>,
    running_apps: &[String],
    show_indicators: bool,
) {
    for (matchers, indicator) in indicators.borrow().iter() {
        let is_running = show_indicators
            && running_apps.iter().any(|running| {
                let r_lower = running.to_lowercase();
                matchers.iter().any(|m| r_lower.contains(&m.to_lowercase()))
            });
        indicator.set_opacity(if is_running { 1.0 } else { 0.0 });
    }
}

fn find_matching_app_index_for_window(
    matcher_groups: &[Vec<String>],
    app_id: &str,
    title: &str,
) -> Option<usize> {
    if !app_id.trim().is_empty() {
        if let Some(idx) = matcher_groups
            .iter()
            .position(|matchers| !matchers.is_empty() && matches_dock_app(matchers, "", app_id))
        {
            return Some(idx);
        }
    }
    if !title.trim().is_empty() {
        if let Some(idx) = matcher_groups
            .iter()
            .position(|matchers| !matchers.is_empty() && matches_dock_app(matchers, "", title))
        {
            return Some(idx);
        }
    }
    None
}

fn find_app_icon_widget_for_window(
    indicators: &[(Vec<String>, Label)],
    app_id: &str,
    title: &str,
) -> Option<gtk4::Widget> {
    let groups: Vec<Vec<String>> = indicators.iter().map(|(m, _)| m.clone()).collect();
    let idx = find_matching_app_index_for_window(&groups, app_id, title)?;
    indicators.get(idx).and_then(|(_, label)| label.parent())
}

fn window_matches_app(
    matchers: &[String],
    app_name: &str,
    win_info: &malus_de_common::ipc::MinimizedWindowInfo,
) -> bool {
    matches_dock_app(matchers, app_name, &win_info.app_id)
        || matches_dock_app(matchers, app_name, &win_info.title)
}

#[allow(clippy::too_many_arguments)]
fn sync_minimized_windows_ui(
    windows: &[malus_de_common::ipc::MinimizedWindowInfo],
    minimize_to_app_icon: bool,
    icon_size: i32,
    min_box: &GtkBox,
    min_map: &Rc<RefCell<HashMap<u64, gtk4::Widget>>>,
    min_paths: &Rc<RefCell<HashMap<u64, Option<String>>>>,
    indicators: &Rc<RefCell<Vec<(Vec<String>, Label)>>>,
    win_ref: &ApplicationWindow,
    dock_root_ref: &GtkBox,
    dock_bar_ref: &Overlay,
) {
    let mut current_map = min_map.borrow_mut();
    let mut card_windows: Vec<&malus_de_common::ipc::MinimizedWindowInfo> = Vec::new();
    let mut app_icon_targets: Vec<(u64, gtk4::Widget)> = Vec::new();

    if minimize_to_app_icon {
        let ind_guard = indicators.borrow();
        for win_info in windows {
            if let Some(app_widget) =
                find_app_icon_widget_for_window(&ind_guard, &win_info.app_id, &win_info.title)
            {
                app_icon_targets.push((win_info.window_id, app_widget));
            } else {
                card_windows.push(win_info);
            }
        }
    } else {
        card_windows.extend(windows.iter());
    }

    let desired_card_ids: HashSet<u64> = card_windows.iter().map(|w| w.window_id).collect();
    let to_remove: Vec<u64> = current_map
        .keys()
        .filter(|id| !desired_card_ids.contains(id))
        .copied()
        .collect();

    if minimize_to_app_icon {
        for id in to_remove {
            if let Some(widget) = current_map.remove(&id) {
                min_box.remove(&widget);
                min_paths.borrow_mut().remove(&id);
            }
        }
    } else {
        for id in to_remove {
            if let Some(widget) = current_map.get(&id) {
                if let Ok(revealer) = widget.clone().downcast::<gtk4::Revealer>() {
                    widget.set_opacity(0.0);
                    widget.set_sensitive(false);
                    if revealer.reveals_child() {
                        revealer.set_reveal_child(false);
                        let widget = widget.clone();
                        let min_box = min_box.clone();
                        let min_map = min_map.clone();
                        let min_paths = min_paths.clone();
                        let win_ref = win_ref.clone();
                        let dock_root_ref = dock_root_ref.clone();
                        let dock_bar_ref = dock_bar_ref.clone();
                        glib::timeout_add_local_once(Duration::from_millis(240), move || {
                            let still_current = min_map
                                .borrow()
                                .get(&id)
                                .is_some_and(|current| *current == widget);
                            if !still_current || revealer.reveals_child() {
                                return;
                            }
                            min_box.remove(&widget);
                            min_map.borrow_mut().remove(&id);
                            min_paths.borrow_mut().remove(&id);
                            if min_box.first_child().is_none() {
                                min_box.set_visible(false);
                            }
                            queue_dock_resize(&win_ref, &dock_root_ref, &dock_bar_ref);
                        });
                    }
                }
            }
        }
    }

    for win_info in &card_windows {
        let thumbnail_changed =
            min_paths.borrow().get(&win_info.window_id) != Some(&win_info.thumbnail_path);
        if !current_map.contains_key(&win_info.window_id) || thumbnail_changed {
            if let Some(widget) = current_map.remove(&win_info.window_id) {
                min_box.remove(&widget);
            }
            let (card, id) = create_minimized_window_item(win_info, icon_size);
            let revealer = create_dock_item_revealer(&card);
            let widget = revealer.clone().upcast::<gtk4::Widget>();
            min_box.append(&revealer);
            revealer.set_reveal_child(true);
            current_map.insert(id, widget);
            min_paths
                .borrow_mut()
                .insert(id, win_info.thumbnail_path.clone());
        }
        if let Some(widget) = current_map.get(&win_info.window_id) {
            if let Ok(revealer) = widget.clone().downcast::<gtk4::Revealer>() {
                revealer.set_reveal_child(true);
            }
            widget.set_opacity(if win_info.is_animating { 0.0 } else { 1.0 });
            widget.set_sensitive(!win_info.is_animating);
        }
    }

    min_box.set_visible(!current_map.is_empty());
    let mut slot_targets: Vec<(u64, gtk4::Widget)> = current_map
        .iter()
        .filter(|(id, _)| desired_card_ids.contains(id))
        .map(|(id, widget)| (*id, widget.clone()))
        .collect();
    slot_targets.extend(app_icon_targets.iter().cloned());
    drop(current_map);

    queue_dock_resize(win_ref, dock_root_ref, dock_bar_ref);

    // Registrar de inmediato los iconos visibles en el Dock y reforzar tras el reajuste de layout.
    for (window_id, target_widget) in &app_icon_targets {
        register_minimized_dock_slot(target_widget, win_ref, *window_id);
    }
    let dock_window_weak = win_ref.downgrade();
    for delay in [16, 60, 180, 320] {
        let targets = slot_targets.clone();
        let dock_window_weak = dock_window_weak.clone();
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            if let Some(dock_window) = dock_window_weak.upgrade() {
                for (window_id, widget) in targets {
                    register_minimized_dock_slot(&widget, &dock_window, window_id);
                }
            }
        });
    }
}

const DOCK_CSS: &str = include_str!("styles/dock.css");

const DOCK_POPOVER_CSS: &str = include_str!("styles/dock-popover.css");

/// Conector de la pantalla de este Dock si es el de una pantalla secundaria
/// (`--secondary-output <conector>`); `None` en el Dock principal.
static DOCK_SECONDARY_OUTPUT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
/// Cerrojo que impide dos Docks secundarios en la misma pantalla.
static DOCK_SECONDARY_LOCK: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();
static DOCK_UI_BUILT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn dock_secondary_output() -> Option<&'static str> {
    DOCK_SECONDARY_OUTPUT.get().and_then(|o| o.as_deref())
}

#[allow(dead_code)]
fn parse_secondary_output_arg() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--secondary-output" {
            return args.next().filter(|v| !v.is_empty());
        }
        if let Some(v) = arg.strip_prefix("--secondary-output=") {
            return (!v.is_empty()).then(|| v.to_string());
        }
    }
    None
}

/// Toma el cerrojo del Dock secundario de `connector`; `false` si ya hay uno en esa pantalla.
fn acquire_secondary_dock_lock(connector: &str) -> bool {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let safe: String = connector
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let path = dir.join(format!("malus-dock-secondary-{safe}.lock"));
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
    else {
        return true;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = DOCK_SECONDARY_LOCK.set(file);
            true
        }
        Err(_) => false,
    }
}

fn gdk_monitors() -> Vec<gtk4::gdk::Monitor> {
    let Some(display) = gtk4::gdk::Display::default() else {
        return Vec::new();
    };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|i| monitors.item(i))
        .filter_map(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
        .collect()
}

/// Conectores de las pantallas secundarias conectadas.
fn secondary_monitor_connectors() -> Vec<String> {
    let Some(display) = gtk4::gdk::Display::default() else {
        return Vec::new();
    };
    let primary = find_primary_gdk_monitor(&display, &malus_de_common::config::DisplaysConfig::load());
    gdk_monitors()
        .into_iter()
        .filter(|m| Some(m) != primary.as_ref())
        .filter_map(|m| m.connector().map(|c| c.to_string()))
        .collect()
}

thread_local! {
    /// Docks secundarios lanzados por el principal, por conector.
    static SECONDARY_DOCK_CHILDREN: RefCell<HashMap<String, std::process::Child>> =
        RefCell::new(HashMap::new());
    static SECONDARY_DOCK_SYNC_PENDING: Cell<bool> = const { Cell::new(false) };
    static SECONDARY_DOCK_CONFIG_MONITOR: RefCell<Option<gio::FileMonitor>> =
        const { RefCell::new(None) };
}

/// Dock principal: lanza un Dock en cada pantalla secundaria si «Mostrar el Dock en la pantalla
/// secundaria» está activo. Cada Dock secundario se cierra solo cuando deja de hacer falta.
/// Dock secundario: se cierra si se desactiva la opción o su pantalla desaparece o pasa a ser
/// la principal.
fn sync_secondary_docks() {
    let enabled = DockConfig::load_or_create_default().show_on_secondary_displays
        && gtk4_layer_shell::is_supported();
    let connectors = secondary_monitor_connectors();
    if let Some(own) = dock_secondary_output() {
        if !enabled || !connectors.iter().any(|c| c == own) {
            info!("🖥 [Dock] Cerrando el Dock secundario de {own}: ya no hace falta");
            if let Some(app) = gio::Application::default() {
                app.quit();
            }
        }
        return;
    }
    SECONDARY_DOCK_CHILDREN.with(|cell| {
        let mut children = cell.borrow_mut();
        // Olvidar los que ya terminaron (se cierran solos al no hacer falta).
        children.retain(|_, child| matches!(child.try_wait(), Ok(None)));
        if !enabled {
            return;
        }
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("malus-de-dock"));
        for connector in connectors {
            if children.contains_key(&connector) {
                continue;
            }
            let mut cmd = Command::new(&exe);
            cmd.arg("--secondary-output").arg(&connector);
            malus_de_common::config::apply_isolated_environment(&mut cmd);
            match cmd.spawn() {
                Ok(child) => {
                    info!("🖥 [Dock] Dock secundario lanzado en {connector}");
                    children.insert(connector, child);
                }
                Err(err) => warn!("No se pudo lanzar el Dock secundario en {connector}: {err}"),
            }
        }
    });
}

fn schedule_secondary_docks_sync() {
    if SECONDARY_DOCK_SYNC_PENDING.with(|p| p.replace(true)) {
        return;
    }
    glib::timeout_add_local_once(Duration::from_millis(400), || {
        SECONDARY_DOCK_SYNC_PENDING.with(|p| p.set(false));
        sync_secondary_docks();
    });
}

/// Sigue la opción, las pantallas y la pantalla principal para crear o cerrar Docks secundarios.
fn watch_secondary_docks() {
    let file = gio::File::for_path(DockConfig::config_path());
    if let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
        monitor.connect_changed(|_, _, _, _| schedule_secondary_docks_sync());
        SECONDARY_DOCK_CONFIG_MONITOR.with(|c| *c.borrow_mut() = Some(monitor));
    }
    if let Some(display) = gtk4::gdk::Display::default() {
        display
            .monitors()
            .connect_items_changed(|_, _, _, _| schedule_secondary_docks_sync());
    }
    schedule_secondary_docks_sync();
}

/// Adjunta el Dock principal y el conmutador de apps a `malus-de-shell`.
pub fn attach(app: &Application) {
    info!("Iniciando módulo Floating Dock dentro de Malus DE Shell...");
    let _ = DOCK_SECONDARY_OUTPUT.set(None);
    load_css();
    if DOCK_UI_BUILT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    build_dock_ui(app);
    watch_secondary_docks();
}

/// Ejecuta un Dock ligero dedicado para una pantalla secundaria (`malus-de-shell --secondary-output <connector>`).
pub fn run_secondary(connector: &str) {
    init_logging("malus_de_dock_secondary");
    let _ = malus_de_common::config::setup_isolated_session_environment();
    let _ = malus_de_common::i18n::init();
    malus_de_common::wayland::wait_for_wayland(10);

    if let Err(err) = adw::init() {
        warn!("Aviso al inicializar libadwaita: {:?}", err);
    }
    adw::StyleManager::default().set_color_scheme(
        if malus_de_common::config::is_dark_mode_active() {
            adw::ColorScheme::ForceDark
        } else {
            adw::ColorScheme::ForceLight
        },
    );

    if !acquire_secondary_dock_lock(connector) {
        info!("Ya hay un Dock en la pantalla {connector}; saliendo.");
        return;
    }
    info!("Dock de la pantalla secundaria {connector}");
    let _ = DOCK_SECONDARY_OUTPUT.set(Some(connector.to_string()));

    let app = Application::builder()
        .application_id("org.malus_de.Dock.Secondary")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();

    app.connect_startup(|_| {
        load_css();
    });
    app.connect_activate(|app| {
        if DOCK_UI_BUILT.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        build_dock_ui(app);
        watch_secondary_docks();
    });

    let argv0 = std::env::args().next().unwrap_or_else(|| "malus-de-shell".to_string());
    app.run_with_args(&[argv0]);
}

thread_local! {
    static DOCK_GLASS_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static DOCK_ACCENT_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static DOCK_SCALE_PROVIDER: RefCell<Option<CssProvider>> = const { RefCell::new(None) };
    static DOCK_CURRENT_POSITION: Cell<DockPosition> = const { Cell::new(DockPosition::Bottom) };
    static DOCK_APPEARANCE_MONITOR: RefCell<Option<gtk4::gio::FileMonitor>> =
        const { RefCell::new(None) };
    static DOCK_REPAINT_TARGETS: RefCell<
        Option<(
            glib::WeakRef<GtkBox>,
            glib::WeakRef<GtkBox>,
            glib::WeakRef<gtk4::ApplicationWindow>,
        )>,
    > = const { RefCell::new(None) };
}

fn apply_dock_scale_css(cfg: &DockConfig) {
    let scale = (cfg.icon_size as f64 / 48.0).clamp(0.75, 2.0);
    // Calibrado a partir de macOS Tahoe (Dock3.png):
    // padding simétrico (~31% del icon_size) adaptado a la orientación (Bottom / Left / Right),
    // con el punto indicador en el borde exterior y el separador fino de 1px entre bloques.
    let edge_pad = ((cfg.icon_size as f64) * 0.308).round().clamp(10.0, 32.0) as i32;
    let btn_radius = (14.0 * scale).round().max(10.0) as i32;
    let sep_len = cfg.icon_size as i32;
    let sep_hit_pad = (edge_pad as f64 * 1.45).round().clamp(12.0, 20.0) as i32;
    let ind_font = (7.0 * scale.sqrt()).round().clamp(6.0, 10.0) as i32;
    let (items_pad, sep_hit_rule, sep_rule, ind_rule, card_margin) = match cfg.position {
        DockPosition::Bottom => (
            format!("{edge_pad}px {edge_pad}px 0px {edge_pad}px"),
            format!("padding: 0px {sep_hit_pad}px {edge_pad}px {sep_hit_pad}px; margin: 0px;"),
            format!("min-width: 1px; min-height: {sep_len}px; margin: 0px;"),
            format!("font-size: {ind_font}px; min-width: 0px; min-height: {edge_pad}px; margin: 0px; padding: 0px;"),
            "0px 2px",
        ),
        DockPosition::Left => (
            format!("{edge_pad}px {edge_pad}px {edge_pad}px 0px"),
            format!("padding: {sep_hit_pad}px 0px {sep_hit_pad}px {edge_pad}px; margin: 0px;"),
            format!("min-width: {sep_len}px; min-height: 1px; margin: 0px;"),
            format!("font-size: {ind_font}px; min-width: {edge_pad}px; min-height: 0px; margin: 0px; padding: 0px;"),
            "2px 0px",
        ),
        DockPosition::Right => (
            format!("{edge_pad}px 0px {edge_pad}px {edge_pad}px"),
            format!("padding: {sep_hit_pad}px {edge_pad}px {sep_hit_pad}px 0px; margin: 0px;"),
            format!("min-width: {sep_len}px; min-height: 1px; margin: 0px;"),
            format!("font-size: {ind_font}px; min-width: {edge_pad}px; min-height: 0px; margin: 0px; padding: 0px;"),
            "2px 0px",
        ),
    };
    let css = format!(
        ".dock-items {{ padding: {items_pad}; }}\n\
         .dock-item-box {{ padding: 0px; }}\n\
         .dock-item-btn {{ padding: 0px; border-radius: {btn_radius}px; }}\n\
         .dock-separator-hit {{ {sep_hit_rule} }}\n\
         .dock-separator {{ {sep_rule} }}\n\
         .dock-indicator {{ {ind_rule} }}\n\
         .dock-window-card {{ margin: {card_margin}; }}\n\
         .dock-graft-badge {{ background-color: rgba(24, 26, 32, 0.88); color: #ffffff; border-radius: 999px; border: 1px solid rgba(255, 255, 255, 0.35); padding: 3px; box-shadow: 0 2px 5px rgba(0, 0, 0, 0.38); }}\n"
    );
    DOCK_SCALE_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn apply_dock_accent_color(index: usize) {
    let css = malus_de_common::config::accent_color_css(index);
    DOCK_ACCENT_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn apply_dock_background_opacity(opacity: f32) {
    let dock_a = opacity.clamp(0.0, 0.95);
    let css = if malus_de_common::config::load_reduce_transparency() {
        if malus_de_common::config::is_dark_mode_active() {
            ".dock-glass-fill { color: @window_bg_color; }".to_string()
        } else {
            ".dock-glass-fill { color: rgb(224, 224, 228); }".to_string()
        }
    } else {
        format!(".dock-glass-fill {{ color: alpha(@window_bg_color, {dock_a:.3}); }}")
    };
    DOCK_GLASS_PROVIDER.with(|cell| {
        if let Some(provider) = cell.borrow().as_ref() {
            provider.load_from_string(&css);
        }
    });
}

fn load_css() {
    let provider = CssProvider::new();
    provider.load_from_string(DOCK_CSS);
    let glass_provider = CssProvider::new();
    let accent_provider = CssProvider::new();
    let scale_provider = CssProvider::new();

    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        let popover_provider = CssProvider::new();
        popover_provider.load_from_string(DOCK_POPOVER_CSS);
        gtk4::style_context_add_provider_for_display(
            &display,
            &popover_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
        );

        gtk4::style_context_add_provider_for_display(
            &display,
            &glass_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 2,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &accent_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 3,
        );
        gtk4::style_context_add_provider_for_display(
            &display,
            &scale_provider,
            gtk4::STYLE_PROVIDER_PRIORITY_USER + 4,
        );
    }

    DOCK_GLASS_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(glass_provider);
    });
    DOCK_ACCENT_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(accent_provider);
    });
    DOCK_SCALE_PROVIDER.with(|cell| {
        *cell.borrow_mut() = Some(scale_provider);
    });
    apply_dock_accent_color(malus_de_common::config::load_accent_color_index());
    apply_dock_background_opacity(DockConfig::load_or_create_default().clamped_background_opacity());

    let config_file =
        gtk4::gio::File::for_path(malus_de_common::config::appearance_settings_path());
    if let Ok(monitor) = config_file.monitor_file(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        monitor.connect_changed(|_, _, _, _| {
            malus_de_common::config::invalidate_appearance_settings_cache();
            apply_dock_accent_color(malus_de_common::config::load_accent_color_index());
            apply_dock_background_opacity(
                DockConfig::load_or_create_default().clamped_background_opacity(),
            );
            DOCK_REPAINT_TARGETS.with(|cell| {
                if let Some((apps_w, root_w, win_w)) = cell.borrow().as_ref() {
                    if let Some(apps_box) = apps_w.upgrade() {
                        queue_dock_icon_backgrounds(apps_box.upcast_ref());
                    }
                    if let Some(dock_root) = root_w.upgrade() {
                        queue_dock_icon_backgrounds(dock_root.upcast_ref());
                        dock_root.queue_draw();
                    }
                    if let Some(win) = win_w.upgrade() {
                        win.queue_draw();
                    }
                }
            });
        });
        DOCK_APPEARANCE_MONITOR.with(|cell| {
            *cell.borrow_mut() = Some(monitor);
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TahoeBubbleKind {
    TooltipPill,
    ContextMenu,
    FolderStack,
}

const POPOVER_BODY_BOTTOM_INSET: f64 = 34.5;
const POPOVER_SHADOW_GUTTER: i32 = 32;
const SQUIRCLE_EXPONENT: f64 = 4.2;
const SQUIRCLE_SEGMENTS: usize = 24;

type StackKeyHandler = Rc<dyn Fn(gdk::Key, gdk::ModifierType) -> bool>;

thread_local! {
    static ACTIVE_HOVER_TOOLTIP: RefCell<Option<glib::WeakRef<Popover>>> =
        const { RefCell::new(None) };
    static DOCK_CONTEXT_MENU_OPEN: Cell<bool> = const { Cell::new(false) };
    static DOCK_HOVER_TOOLTIPS: RefCell<Vec<(glib::WeakRef<Button>, glib::WeakRef<Popover>)>> =
        const { RefCell::new(Vec::new()) };
    static DOCK_BUTTON_LABELS: RefCell<Vec<(glib::WeakRef<Button>, String)>> =
        const { RefCell::new(Vec::new()) };
    static DOCK_CONTEXT_MENU_OPENERS: RefCell<Vec<(glib::WeakRef<Button>, Rc<dyn Fn()>)>> =
        const { RefCell::new(Vec::new()) };
    static DOCK_BUTTON_DROP_TARGETS: RefCell<Vec<(glib::WeakRef<Button>, DockButtonDropTarget)>> =
        const { RefCell::new(Vec::new()) };
    static DOCK_MENU_CLOSED_RESET_CALLBACK: RefCell<Option<Rc<dyn Fn()>>> =
        const { RefCell::new(None) };
    static DOCK_MAIN_WINDOW: RefCell<Option<glib::WeakRef<ApplicationWindow>>> =
        const { RefCell::new(None) };
    static DOCK_KBD_NAV_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static DOCK_KBD_FOCUSED_BUTTON: RefCell<Option<glib::WeakRef<Button>>> =
        const { RefCell::new(None) };
    static DOCK_KBD_TYPEAHEAD: RefCell<(String, Option<Instant>)> =
        const { RefCell::new((String::new(), None)) };
    static DOCK_ACTIVE_STACK_KEY_HANDLER: RefCell<Option<StackKeyHandler>> =
        const { RefCell::new(None) };
    static DOCK_SUBMENU_REGISTRY: RefCell<
        Vec<(glib::WeakRef<Button>, glib::WeakRef<Popover>, glib::WeakRef<GtkBox>)>,
    > = const { RefCell::new(Vec::new()) };
}

pub(crate) fn step_linear_index(
    current: Option<usize>,
    len: usize,
    delta: isize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match current {
        None => {
            if delta >= 0 {
                Some(0)
            } else {
                Some(len - 1)
            }
        }
        Some(idx) => {
            let n = len as isize;
            let next = ((idx as isize + delta) % n + n) % n;
            Some(next as usize)
        }
    }
}

pub(crate) fn step_grid_index(
    current: Option<usize>,
    len: usize,
    cols: usize,
    dx: isize,
    dy: isize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let cols = cols.max(1);
    let Some(idx) = current else {
        return Some(if dx < 0 || dy < 0 { len - 1 } else { 0 });
    };
    if dx != 0 {
        return step_linear_index(Some(idx), len, dx);
    }
    if dy != 0 {
        let delta = dy * (cols as isize);
        let candidate = idx as isize + delta;
        if candidate >= 0 && (candidate as usize) < len {
            return Some(candidate as usize);
        }
        // Si bajamos desde la penúltima fila a una última fila incompleta, saltar al último elemento
        if dy > 0 && idx + 1 < len {
            let last_row_start = ((len - 1) / cols) * cols;
            if idx < last_row_start {
                return Some(len - 1);
            }
        }
        // Envolver verticalmente manteniendo la columna cuando sea posible
        let col = idx % cols;
        if dy > 0 {
            return Some(col.min(len - 1));
        } else {
            let last_row_start = ((len - 1) / cols) * cols;
            let wrapped = last_row_start + col;
            if wrapped < len {
                return Some(wrapped);
            }
            return Some(wrapped.saturating_sub(cols).min(len - 1));
        }
    }
    Some(idx)
}

pub(crate) fn find_typeahead_index(
    labels: &[&str],
    prefix: &str,
    start_after: Option<usize>,
) -> Option<usize> {
    let needle = prefix.trim().to_lowercase();
    if needle.is_empty() || labels.is_empty() {
        return None;
    }
    let n = labels.len();
    let start = start_after.map(|i| (i + 1) % n).unwrap_or(0);
    // 1. Coincidencia exacta por prefijo
    for offset in 0..n {
        let idx = (start + offset) % n;
        if labels[idx].to_lowercase().starts_with(&needle) {
            return Some(idx);
        }
    }
    // 2. Respaldo por subcadena si no hubo coincidencia de prefijo
    for offset in 0..n {
        let idx = (start + offset) % n;
        if labels[idx].to_lowercase().contains(&needle) {
            return Some(idx);
        }
    }
    None
}

pub(crate) fn update_dock_layer_keyboard_mode() {
    if !gtk4_layer_shell::is_supported() {
        return;
    }
    let need_kbd = DOCK_KBD_NAV_ACTIVE.get()
        || DOCK_ACTIVE_STACK_KEY_HANDLER.with(|c| c.borrow().is_some());
    DOCK_MAIN_WINDOW.with(|cell| {
        if let Some(win) = cell.borrow().as_ref().and_then(|w| w.upgrade()) {
            win.set_keyboard_mode(if need_kbd {
                gtk4_layer_shell::KeyboardMode::OnDemand
            } else {
                gtk4_layer_shell::KeyboardMode::None
            });
        }
    });
}

pub(crate) fn set_active_stack_key_handler(handler: Option<StackKeyHandler>) {
    DOCK_ACTIVE_STACK_KEY_HANDLER.with(|cell| {
        *cell.borrow_mut() = handler;
    });
    update_dock_layer_keyboard_mode();
}

pub(crate) fn is_dock_keyboard_nav_active() -> bool {
    DOCK_KBD_NAV_ACTIVE.get()
}

fn clear_dock_kbd_focus_visual() {
    DOCK_KBD_FOCUSED_BUTTON.with(|cell| {
        if let Some(btn) = cell.borrow_mut().take().and_then(|w| w.upgrade()) {
            btn.remove_css_class("dock-kbd-focus");
        }
    });
}

pub(crate) fn exit_dock_keyboard_navigation(release_compositor_focus: bool) {
    let was_active = DOCK_KBD_NAV_ACTIVE.replace(false);
    clear_dock_kbd_focus_visual();
    DOCK_KBD_TYPEAHEAD.with(|cell| {
        let mut buf = cell.borrow_mut();
        buf.0.clear();
        buf.1 = None;
    });
    if was_active {
        hide_active_hover_tooltip();
    }
    update_dock_layer_keyboard_mode();
    if release_compositor_focus && was_active {
        let _ = send_ipc_message(&IpcMessage::ReleaseDockKeyboardFocus);
    }
}

fn set_dock_kbd_focused_button(btn: &Button) {
    clear_dock_kbd_focus_visual();
    btn.add_css_class("dock-kbd-focus");
    DOCK_KBD_FOCUSED_BUTTON.with(|cell| {
        *cell.borrow_mut() = Some(btn.downgrade());
    });
    show_hover_tooltip_for_button(btn);
}

fn collect_buttons_recursive(widget: &gtk4::Widget, out: &mut Vec<Button>) {
    if !widget.is_visible() {
        return;
    }
    if let Ok(btn) = widget.clone().downcast::<Button>() {
        if btn.is_sensitive()
            && (btn.has_css_class("dock-item-btn") || btn.has_css_class("dock-window-card-btn"))
        {
            out.push(btn);
            return;
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        collect_buttons_recursive(&c, out);
        child = c.next_sibling();
    }
}

fn collect_dock_bar_buttons(dock_content: &GtkBox) -> Vec<Button> {
    let mut buttons = Vec::new();
    collect_buttons_recursive(dock_content.upcast_ref(), &mut buttons);
    buttons
}

fn lookup_dock_button_label(btn: &Button) -> String {
    DOCK_BUTTON_LABELS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some());
        list.iter()
            .find_map(|(b, label)| {
                if b.upgrade().is_some_and(|existing| existing == *btn) {
                    Some(label.clone())
                } else {
                    None
                }
            })
            .unwrap_or_default()
    })
}

fn enter_dock_keyboard_navigation(dock_content: &GtkBox) {
    folders::close_open_folder_stack_animated();
    DOCK_KBD_NAV_ACTIVE.set(true);
    update_dock_layer_keyboard_mode();
    let buttons = collect_dock_bar_buttons(dock_content);
    if buttons.is_empty() {
        return;
    }
    let existing = DOCK_KBD_FOCUSED_BUTTON.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
            .filter(|b| buttons.iter().any(|cand| cand == b))
    });
    let target = existing.unwrap_or_else(|| buttons[0].clone());
    set_dock_kbd_focused_button(&target);
}

pub(crate) fn register_dock_submenu_for_trigger(
    trigger: &Button,
    submenu: &Popover,
    submenu_box: &GtkBox,
) {
    DOCK_SUBMENU_REGISTRY.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, p, bx)| {
            b.upgrade().is_some_and(|existing| existing != *trigger)
                && p.upgrade().is_some()
                && bx.upgrade().is_some()
        });
        list.push((
            trigger.downgrade(),
            submenu.downgrade(),
            submenu_box.downgrade(),
        ));
    });
}

fn lookup_dock_submenu_for_trigger(trigger: &Button) -> Option<(Popover, GtkBox)> {
    DOCK_SUBMENU_REGISTRY.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, p, bx)| {
            b.upgrade().is_some() && p.upgrade().is_some() && bx.upgrade().is_some()
        });
        list.iter().find_map(|(b, p, bx)| {
            if b.upgrade().is_some_and(|existing| existing == *trigger) {
                Some((p.upgrade()?, bx.upgrade()?))
            } else {
                None
            }
        })
    })
}

fn collect_menu_buttons(menu_box: &GtkBox) -> Vec<Button> {
    let mut out = Vec::new();
    let mut child = menu_box.first_child();
    while let Some(c) = child {
        if c.is_visible() {
            if let Ok(btn) = c.clone().downcast::<Button>() {
                if btn.is_sensitive() {
                    out.push(btn);
                }
            }
        }
        child = c.next_sibling();
    }
    out
}

fn clear_menu_kbd_selection(menu_box: &GtkBox) {
    for btn in collect_menu_buttons(menu_box) {
        if btn.has_css_class("dock-menu-kbd-selected") {
            btn.remove_css_class("dock-menu-kbd-selected");
            queue_dock_icon_backgrounds(btn.upcast_ref());
        }
    }
}

fn select_menu_button_by_index(menu_box: &GtkBox, idx: usize) -> Option<Button> {
    let buttons = collect_menu_buttons(menu_box);
    if buttons.is_empty() {
        return None;
    }
    let clamped = idx.min(buttons.len() - 1);
    for (i, btn) in buttons.iter().enumerate() {
        let should_select = i == clamped;
        if should_select {
            if !btn.has_css_class("dock-menu-kbd-selected") {
                btn.add_css_class("dock-menu-kbd-selected");
            }
            btn.grab_focus();
        } else if btn.has_css_class("dock-menu-kbd-selected") {
            btn.remove_css_class("dock-menu-kbd-selected");
        }
        queue_dock_icon_backgrounds(btn.upcast_ref());
    }
    Some(buttons[clamped].clone())
}

fn current_menu_selected_index(menu_box: &GtkBox) -> Option<usize> {
    let buttons = collect_menu_buttons(menu_box);
    buttons
        .iter()
        .position(|b| b.has_css_class("dock-menu-kbd-selected"))
}

/// Adjunta navegación completa por teclado (↑/↓/Tab/Home/End/Enter/Espacio/→ submenú/← volver/Esc)
/// a cualquier menú contextual del Dock y a sus submenús `autohide(false)`.
pub(crate) fn attach_dock_menu_keyboard_nav(popover: &Popover, menu_box: &GtkBox) {
    let active_sub: Rc<RefCell<Option<(Popover, GtkBox, Button)>>> = Rc::new(RefCell::new(None));

    // Limpiar resaltado por teclado cuando el usuario mueve el puntero sobre el menú
    {
        let motion = EventControllerMotion::new();
        let box_m = menu_box.clone();
        let sub_m = active_sub.clone();
        motion.connect_motion(move |_, _, _| {
            clear_menu_kbd_selection(&box_m);
            if let Some((_, ref sbox, _)) = *sub_m.borrow() {
                clear_menu_kbd_selection(sbox);
            }
        });
        menu_box.add_controller(motion);
    }

    // Al cerrarse el menú, limpiar cualquier selección previa
    {
        let box_c = menu_box.clone();
        let sub_c = active_sub.clone();
        popover.connect_closed(move |_| {
            clear_menu_kbd_selection(&box_c);
            if let Some((spop, sbox, _)) = sub_c.borrow_mut().take() {
                clear_menu_kbd_selection(&sbox);
                if spop.is_visible() {
                    spop.popdown();
                }
            }
        });
    }

    let key_ctrl = EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let pop_k = popover.clone();
    let box_k = menu_box.clone();
    let sub_k = active_sub;
    key_ctrl.connect_key_pressed(move |_, key, _, mods| {
        // Si hay un submenú abierto, comprobar si sigue visible
        let open_sub = {
            let mut guard = sub_k.borrow_mut();
            if let Some((ref sp, _, _)) = *guard {
                if !sp.is_visible() {
                    *guard = None;
                }
            }
            guard.clone()
        };

        if let Some((sub_pop, sub_box, trigger_btn)) = open_sub {
            let sub_buttons = collect_menu_buttons(&sub_box);
            let cur = current_menu_selected_index(&sub_box);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            match key {
                gdk::Key::Down | gdk::Key::Tab if !shift => {
                    if let Some(next) = step_linear_index(cur, sub_buttons.len(), 1) {
                        select_menu_button_by_index(&sub_box, next);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Up | gdk::Key::ISO_Left_Tab => {
                    if let Some(next) = step_linear_index(cur, sub_buttons.len(), -1) {
                        select_menu_button_by_index(&sub_box, next);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Tab if shift => {
                    if let Some(next) = step_linear_index(cur, sub_buttons.len(), -1) {
                        select_menu_button_by_index(&sub_box, next);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Home => {
                    select_menu_button_by_index(&sub_box, 0);
                    return glib::Propagation::Stop;
                }
                gdk::Key::End => {
                    if !sub_buttons.is_empty() {
                        select_menu_button_by_index(&sub_box, sub_buttons.len() - 1);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Left | gdk::Key::Escape => {
                    clear_menu_kbd_selection(&sub_box);
                    sub_pop.popdown();
                    *sub_k.borrow_mut() = None;
                    let parent_btns = collect_menu_buttons(&box_k);
                    if let Some(pos) = parent_btns.iter().position(|b| *b == trigger_btn) {
                        select_menu_button_by_index(&box_k, pos);
                    }
                    return glib::Propagation::Stop;
                }
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    if let Some(btn) = cur.and_then(|i| sub_buttons.get(i)) {
                        btn.emit_clicked();
                    }
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            }
        }

        let buttons = collect_menu_buttons(&box_k);
        let cur = current_menu_selected_index(&box_k);
        let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
        match key {
            gdk::Key::Down | gdk::Key::Tab if !shift => {
                if let Some(next) = step_linear_index(cur, buttons.len(), 1) {
                    select_menu_button_by_index(&box_k, next);
                }
                glib::Propagation::Stop
            }
            gdk::Key::Up | gdk::Key::ISO_Left_Tab => {
                if let Some(next) = step_linear_index(cur, buttons.len(), -1) {
                    select_menu_button_by_index(&box_k, next);
                }
                glib::Propagation::Stop
            }
            gdk::Key::Tab if shift => {
                if let Some(next) = step_linear_index(cur, buttons.len(), -1) {
                    select_menu_button_by_index(&box_k, next);
                }
                glib::Propagation::Stop
            }
            gdk::Key::Home => {
                select_menu_button_by_index(&box_k, 0);
                glib::Propagation::Stop
            }
            gdk::Key::End => {
                if !buttons.is_empty() {
                    select_menu_button_by_index(&box_k, buttons.len() - 1);
                }
                glib::Propagation::Stop
            }
            gdk::Key::Right => {
                if let Some(btn) = cur.and_then(|i| buttons.get(i)) {
                    if let Some((sub_pop, sub_box)) = lookup_dock_submenu_for_trigger(btn) {
                        btn.emit_clicked();
                        if !sub_pop.is_visible() {
                            sub_pop.popup();
                        }
                        *sub_k.borrow_mut() = Some((sub_pop, sub_box.clone(), btn.clone()));
                        select_menu_button_by_index(&sub_box, 0);
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Stop
            }
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                if let Some(btn) = cur.and_then(|i| buttons.get(i)) {
                    if let Some((sub_pop, sub_box)) = lookup_dock_submenu_for_trigger(btn) {
                        btn.emit_clicked();
                        if !sub_pop.is_visible() {
                            sub_pop.popup();
                        }
                        *sub_k.borrow_mut() = Some((sub_pop, sub_box.clone(), btn.clone()));
                        select_menu_button_by_index(&sub_box, 0);
                    } else {
                        btn.emit_clicked();
                    }
                }
                glib::Propagation::Stop
            }
            gdk::Key::Escape => {
                pop_k.popdown();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    popover.add_controller(key_ctrl);
}

/// Selecciona automáticamente el primer elemento de un menú recién abierto desde teclado.
pub(crate) fn focus_first_item_in_menu_box(menu_box: &GtkBox) {
    let box_idle = menu_box.clone();
    glib::idle_add_local_once(move || {
        select_menu_button_by_index(&box_idle, 0);
    });
}

#[derive(Clone)]
pub(crate) enum DockButtonDropTarget {
    App(DockAppConfig),
    Folder {
        dest_dir: PathBuf,
        on_transferred: Rc<dyn Fn()>,
    },
}

pub(crate) fn register_dock_button_drop_target(btn: &Button, target: DockButtonDropTarget) {
    DOCK_BUTTON_DROP_TARGETS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some_and(|existing| existing != *btn));
        list.push((btn.downgrade(), target));
    });
}

fn lookup_dock_button_drop_target(btn: &Button) -> Option<DockButtonDropTarget> {
    DOCK_BUTTON_DROP_TARGETS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some());
        list.iter().find_map(|(b, target)| {
            if b.upgrade().is_some_and(|existing| existing == *btn) {
                Some(target.clone())
            } else {
                None
            }
        })
    })
}

fn choose_drag_action(allowed: gdk::DragAction, prefer_move: bool) -> gdk::DragAction {
    if allowed.is_empty() {
        return if prefer_move {
            gdk::DragAction::MOVE
        } else {
            gdk::DragAction::COPY
        };
    }
    if prefer_move {
        if allowed.contains(gdk::DragAction::MOVE) {
            gdk::DragAction::MOVE
        } else if allowed.contains(gdk::DragAction::COPY) {
            gdk::DragAction::COPY
        } else if allowed.contains(gdk::DragAction::LINK) {
            gdk::DragAction::LINK
        } else {
            gdk::DragAction::empty()
        }
    } else if allowed.contains(gdk::DragAction::COPY) {
        gdk::DragAction::COPY
    } else if allowed.contains(gdk::DragAction::MOVE) {
        gdk::DragAction::MOVE
    } else if allowed.contains(gdk::DragAction::LINK) {
        gdk::DragAction::LINK
    } else {
        gdk::DragAction::empty()
    }
}

fn preferred_copy_or_move_action(target: &gtk4::DropTarget) -> gdk::DragAction {
    let allowed = target
        .current_drop()
        .map(|d| d.actions())
        .unwrap_or(gdk::DragAction::COPY);
    choose_drag_action(allowed, false)
}

fn preferred_move_or_copy_action(target: &gtk4::DropTarget) -> gdk::DragAction {
    let allowed = target
        .current_drop()
        .map(|d| d.actions())
        .unwrap_or(gdk::DragAction::MOVE);
    choose_drag_action(allowed, true)
}

fn drop_is_all_desktop_files(target: &gtk4::DropTarget) -> Option<bool> {
    let value = target.value()?;
    let file_list = value.get::<gdk::FileList>().ok()?;
    let paths: Vec<PathBuf> = file_list
        .files()
        .into_iter()
        .filter_map(|f| f.path())
        .collect();
    if paths.is_empty() {
        return Some(false);
    }
    Some(!should_app_icon_accept_dropped_paths(&paths))
}

fn set_hovered_drop_button(
    slot: &Rc<RefCell<Option<glib::WeakRef<Button>>>>,
    next: Option<&Button>,
) {
    let mut guard = slot.borrow_mut();
    if let Some(prev) = guard.as_ref().and_then(|w| w.upgrade()) {
        if next.is_some_and(|n| *n == prev) {
            return;
        }
        prev.remove_css_class("dock-item-drop-hover");
    }
    if let Some(btn) = next {
        btn.add_css_class("dock-item-drop-hover");
        *guard = Some(btn.downgrade());
    } else {
        *guard = None;
    }
}

fn hide_active_hover_tooltip() {
    ACTIVE_HOVER_TOOLTIP.with(|cell| {
        if let Some(weak) = cell.borrow_mut().take() {
            if let Some(pop) = weak.upgrade() {
                pop.popdown();
            }
        }
    });
}

fn register_dock_hover_tooltip(btn: &Button, tooltip: &Popover) {
    DOCK_HOVER_TOOLTIPS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, p)| b.upgrade().is_some() && p.upgrade().is_some());
        list.push((btn.downgrade(), tooltip.downgrade()));
    });
}

fn show_hover_tooltip_for_button(btn: &Button) {
    if DOCK_CONTEXT_MENU_OPEN.get() {
        return;
    }
    let tooltip = DOCK_HOVER_TOOLTIPS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, p)| b.upgrade().is_some() && p.upgrade().is_some());
        list.iter().find_map(|(b, p)| {
            if b.upgrade().is_some_and(|existing| existing == *btn) {
                p.upgrade()
            } else {
                None
            }
        })
    });
    let Some(tooltip) = tooltip else {
        return;
    };
    let already_active = ACTIVE_HOVER_TOOLTIP.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|w| w.upgrade())
            .is_some_and(|cur| cur == tooltip && cur.is_visible())
    });
    let pos = DOCK_CURRENT_POSITION.get();
    let extra_px = dock_button_zoom_extra_px(btn, pos);
    if already_active {
        apply_tooltip_dock_placement_with_extra(&tooltip, pos, extra_px);
        return;
    }
    hide_active_hover_tooltip();
    apply_tooltip_dock_placement_with_extra(&tooltip, pos, extra_px);
    ACTIVE_HOVER_TOOLTIP.with(|cell| {
        *cell.borrow_mut() = Some(tooltip.downgrade());
    });
    tooltip.popup();
}

fn register_dock_context_menu_opener(btn: &Button, opener: Rc<dyn Fn()>) {
    DOCK_CONTEXT_MENU_OPENERS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some());
        list.push((btn.downgrade(), opener));
    });
}

fn open_context_menu_for_button(btn: &Button) -> bool {
    let opener = DOCK_CONTEXT_MENU_OPENERS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some());
        list.iter().find_map(|(b, f)| {
            if b.upgrade().is_some_and(|existing| existing == *btn) {
                Some(f.clone())
            } else {
                None
            }
        })
    });
    if let Some(open) = opener {
        open();
        true
    } else {
        false
    }
}

fn notify_dock_context_menu_closed() {
    let cb = DOCK_MENU_CLOSED_RESET_CALLBACK.with(|cell| cell.borrow().clone());
    if let Some(reset) = cb {
        reset();
    }
}

fn widget_is_inside_dock_button(widget: &gtk4::Widget) -> bool {
    let mut current = Some(widget.clone());
    while let Some(w) = current {
        if w.is::<Button>() && w.has_css_class("dock-item-btn") {
            return true;
        }
        current = w.parent();
    }
    false
}

fn find_dock_button_at_point(
    dock_root: &GtkBox,
    apps_box: &GtkBox,
    recent_apps_revealer: &gtk4::Revealer,
    recent_apps_box: &GtkBox,
    folders_box: &GtkBox,
    trash_widget: &GtkBox,
    x: f64,
    y: f64,
    position: DockPosition,
    axis_slop: f64,
) -> Option<Button> {
    let mut best: Option<(f64, Button)> = None;
    let mut check_item = |item: &gtk4::Widget| {
        let Some(btn_widget) = find_dock_widget_with_class(item, "dock-item-btn") else {
            return;
        };
        let Ok(btn) = btn_widget.downcast::<Button>() else {
            return;
        };
        let Some(origin) = btn.compute_point(dock_root, &gtk4::graphene::Point::zero()) else {
            return;
        };
        let bx = f64::from(origin.x());
        let by = f64::from(origin.y());
        let bw = f64::from(btn.width());
        let bh = f64::from(btn.height());
        if bw <= 1.0 || bh <= 1.0 {
            return;
        }
        let extra = f64::from(dock_button_zoom_extra_px(&btn, position));
        let (inside, dist) = match position {
            DockPosition::Bottom => {
                let x_min = bx - axis_slop;
                let x_max = bx + bw + axis_slop;
                let y_min = by - extra;
                let y_max = by + bh + 20.0;
                (
                    x >= x_min && x <= x_max && y >= y_min && y <= y_max,
                    (x - (bx + bw * 0.5)).abs(),
                )
            }
            DockPosition::Left => {
                let x_min = bx - 20.0;
                let x_max = bx + bw + extra;
                let y_min = by - axis_slop;
                let y_max = by + bh + axis_slop;
                (
                    x >= x_min && x <= x_max && y >= y_min && y <= y_max,
                    (y - (by + bh * 0.5)).abs(),
                )
            }
            DockPosition::Right => {
                let x_min = bx - extra;
                let x_max = bx + bw + 20.0;
                let y_min = by - axis_slop;
                let y_max = by + bh + axis_slop;
                (
                    x >= x_min && x <= x_max && y >= y_min && y <= y_max,
                    (y - (by + bh * 0.5)).abs(),
                )
            }
        };
        if inside && best.as_ref().is_none_or(|(best_d, _)| dist < *best_d) {
            best = Some((dist, btn));
        }
    };

    let mut child = apps_box.first_child();
    while let Some(c) = child {
        if !c.is::<Separator>() {
            check_item(&c);
        }
        child = c.next_sibling();
    }
    if recent_apps_revealer.is_visible() && recent_apps_revealer.reveals_child() {
        let mut recent_child = recent_apps_box.first_child();
        while let Some(c) = recent_child {
            let is_closing = c
                .clone()
                .downcast::<gtk4::Revealer>()
                .is_ok_and(|r| !r.reveals_child());
            if !c.is::<Separator>() && !is_closing {
                check_item(&c);
            }
            recent_child = c.next_sibling();
        }
    }
    if let Some(next) = recent_apps_revealer.next_sibling() {
        if next.widget_name() == "dock-graft-revealer" {
            if let Ok(rev) = next.downcast::<gtk4::Revealer>() {
                if rev.is_visible() && rev.reveals_child() {
                    if let Some(graft_box) = rev.child().and_then(|c| c.downcast::<GtkBox>().ok()) {
                        let mut graft_child = graft_box.first_child();
                        while let Some(c) = graft_child {
                            if !c.is::<Separator>() {
                                check_item(&c);
                            }
                            graft_child = c.next_sibling();
                        }
                    }
                }
            }
        }
    }
    if folders_box.is_visible() {
        let mut folder_child = folders_box.first_child();
        while let Some(c) = folder_child {
            if !c.is::<Separator>() {
                check_item(&c);
            }
            folder_child = c.next_sibling();
        }
    }
    check_item(trash_widget.upcast_ref());

    best.map(|(_, btn)| btn)
}

/// Cola de los menús contextuales y pilas del Dock: el pico de los globos de Malus
/// (`malus_de_common::popup_arrow`), base de 28 px y 11 px de alto.
/// Radio de esquina del cuerpo de un menú contextual y de sus submenús.
const CONTEXT_MENU_RADIUS: f64 = 22.0;
pub(crate) const SUBMENU_RADIUS: f64 = 16.0;
const CONTEXT_MENU_TAIL_W: f64 = malus_de_common::popup_arrow::BASE;
const CONTEXT_MENU_TAIL_H: f64 = malus_de_common::popup_arrow::HEIGHT;

/// Añade al trazado una cola con el perfil de `malus_de_common::popup_arrow` (el mismo con que
/// el compositor la sombrea): flancos cóncavos que se funden con el borde y punta redondeada.
/// `(cx, cy)` es el centro de la base sobre el borde, `du` la dirección en que avanza el trazado
/// a lo largo del borde y `dn` la dirección hacia fuera. Empieza con un `line_to` hasta el inicio
/// de la base.
fn append_tahoe_tail(
    cr: &gtk4::cairo::Context,
    (cx, cy): (f64, f64),
    du: (f64, f64),
    dn: (f64, f64),
    half: f64,
    th: f64,
) {
    // En `segments` la x corre a lo largo del borde y la y es la distancia hacia fuera, negativa.
    let p = |(u, y): (f64, f64)| (cx + du.0 * u - dn.0 * y, cy + du.1 * u - dn.1 * y);
    let (x, y) = p((-half, 0.0));
    cr.line_to(x, y);
    for [a, b, c] in malus_de_common::popup_arrow::segments(0.0, half, th) {
        let (a, b, c) = (p(a), p(b), p(c));
        cr.curve_to(a.0, a.1, b.0, b.1, c.0, c.1);
    }
}

/// Cola ya colocada en un cuerpo `(bx, by, bw, bh)` de radio `radius`: lado del Dock, centro de
/// la base a lo largo de ese lado (en las coordenadas del cuerpo), semibase y alto. `None` si
/// no cabe entre las esquinas.
fn tahoe_tail_placement(
    (bx, by, bw, bh): (f64, f64, f64, f64),
    radius: f64,
    tail: Option<(DockPosition, f64, f64, f64)>,
) -> Option<(DockPosition, f64, f64, f64)> {
    let (pos, center, tw, th) = tail?;
    let r = radius.min(bw * 0.5).min(bh * 0.5).max(1.0);
    let half = match pos {
        DockPosition::Bottom => (tw * 0.5).min((bw * 0.5 - r).max(0.0)),
        DockPosition::Left | DockPosition::Right => (tw * 0.5).min((bh * 0.5 - r).max(0.0)),
    };
    if half < 4.0 || th < 2.0 {
        return None;
    }
    let center = match pos {
        DockPosition::Bottom => {
            let min_cx = (bx + r + half).min(bx + bw * 0.5);
            let max_cx = (bx + bw - r - half).max(bx + bw * 0.5);
            center.clamp(min_cx, max_cx)
        }
        DockPosition::Left | DockPosition::Right => {
            let lo = by + r + half + 2.0;
            center.clamp(lo, (by + bh - r - half - 2.0).max(lo))
        }
    };
    Some((pos, center, half, th))
}

/// Cola anunciada al compositor para un tamaño de cuerpo: lado y centro, en cuartos de px.
type SentDockTail = Option<(DockPosition, i64)>;

thread_local! {
    /// Última cola anunciada al compositor por tamaño de cuerpo (en cuartos de px), para no
    /// repetir el aviso en cada redibujado.
    static SENT_DOCK_TAILS: RefCell<HashMap<(i64, i64), SentDockTail>> =
        RefCell::new(HashMap::new());
}

/// Avisa al compositor de dónde cae la cola del globo de cuerpo `bw` × `bh` (`tail` como la
/// devuelve [`tahoe_tail_placement`], con el centro ya relativo al cuerpo), para que la sombree.
fn report_dock_tail(bw: f64, bh: f64, tail: Option<(DockPosition, f64, f64, f64)>) {
    let key = ((bw * 4.0).round() as i64, (bh * 4.0).round() as i64);
    let sent = tail.map(|(pos, center, _, _)| (pos, (center * 4.0).round() as i64));
    let changed = SENT_DOCK_TAILS.with(|map| map.borrow_mut().insert(key, sent) != Some(sent));
    if !changed {
        return;
    }
    use malus_de_common::popup_arrow::Side;
    let tail = tail.map(|(pos, center, half, th)| {
        let side = match pos {
            DockPosition::Bottom => Side::Bottom,
            DockPosition::Left => Side::Left,
            DockPosition::Right => Side::Right,
        };
        (side, center, half, th)
    });
    let _ = send_ipc_message(&IpcMessage::DockPopupTail { body_w: bw, body_h: bh, tail });
}

fn append_cairo_squircle_arc(
    cr: &gtk4::cairo::Context,
    cx: f64,
    cy: f64,
    radius: f64,
    start_angle: f64,
    end_angle: f64,
) {
    let power = 2.0 / SQUIRCLE_EXPONENT;
    for step in 1..=SQUIRCLE_SEGMENTS {
        let fraction = step as f64 / SQUIRCLE_SEGMENTS as f64;
        let angle = start_angle + (end_angle - start_angle) * fraction;
        let x = angle.cos().signum() * angle.cos().abs().powf(power);
        let y = angle.sin().signum() * angle.sin().abs().powf(power);
        cr.line_to(cx + radius * x, cy + radius * y);
    }
}

fn build_tahoe_bubble_path(
    cr: &gtk4::cairo::Context,
    bx: f64,
    by: f64,
    bw: f64,
    bh: f64,
    radius: f64,
    tail: Option<(DockPosition, f64, f64, f64)>,
) {
    let r = radius.min(bw * 0.5).min(bh * 0.5).max(1.0);
    let right = bx + bw;
    let bottom = by + bh;
    let tail = tahoe_tail_placement((bx, by, bw, bh), radius, tail);

    cr.new_sub_path();
    // Borde superior: izquierda -> derecha
    cr.move_to(bx + r, by);
    cr.line_to(right - r, by);
    // Esquina superior derecha
    append_cairo_squircle_arc(
        cr,
        right - r,
        by + r,
        r,
        -std::f64::consts::FRAC_PI_2,
        0.0,
    );

    // Borde derecho (con cola si el Dock está a la derecha)
    if let Some((DockPosition::Right, cy, half, th)) = tail {
        append_tahoe_tail(cr, (right, cy), (0.0, 1.0), (1.0, 0.0), half, th);
    }
    cr.line_to(right, bottom - r);

    // Esquina inferior derecha
    append_cairo_squircle_arc(
        cr,
        right - r,
        bottom - r,
        r,
        0.0,
        std::f64::consts::FRAC_PI_2,
    );

    // Borde inferior (con cola orgánica curva estilo macOS Tahoe si el Dock está abajo)
    if let Some((DockPosition::Bottom, cx, half, th)) = tail {
        append_tahoe_tail(cr, (cx, bottom), (-1.0, 0.0), (0.0, 1.0), half, th);
    }
    cr.line_to(bx + r, bottom);

    // Esquina inferior izquierda
    append_cairo_squircle_arc(
        cr,
        bx + r,
        bottom - r,
        r,
        std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI,
    );

    // Borde izquierdo (con cola si el Dock está a la izquierda)
    if let Some((DockPosition::Left, cy, half, th)) = tail {
        append_tahoe_tail(cr, (bx, cy), (0.0, -1.0), (-1.0, 0.0), half, th);
    }
    cr.line_to(bx, by + r);

    // Esquina superior izquierda
    append_cairo_squircle_arc(
        cr,
        bx + r,
        by + r,
        r,
        std::f64::consts::PI,
        3.0 * std::f64::consts::FRAC_PI_2,
    );
    cr.close_path();
}

/// Relleno Liquid Glass de las burbujas (arriba, abajo) como `(r, g, b, alfa)`: el de la burbuja
/// de carpetas (`folder_stack`) es algo más translúcido que el del menú contextual.
pub(crate) fn tahoe_bubble_glass_fill(
    folder_stack: bool,
    is_dark: bool,
    glass_scale: f64,
) -> [(f64, f64, f64, f64); 2] {
    use malus_de_common::config::scaled_liquid_glass_alpha;
    if is_dark {
        let (base_top, base_bot) = if folder_stack { (0.68, 0.74) } else { (0.76, 0.82) };
        [
            (0.19, 0.20, 0.24, scaled_liquid_glass_alpha(base_top, glass_scale, 0.24, 0.94)),
            (0.13, 0.14, 0.17, scaled_liquid_glass_alpha(base_bot, glass_scale, 0.30, 0.96)),
        ]
    } else {
        let (base_top, base_bot) = if folder_stack { (0.64, 0.56) } else { (0.80, 0.74) };
        [
            (0.96, 0.98, 1.0, scaled_liquid_glass_alpha(base_top, glass_scale, 0.24, 0.95)),
            (0.91, 0.94, 0.98, scaled_liquid_glass_alpha(base_bot, glass_scale, 0.20, 0.93)),
        ]
    }
}

/// Radio de esquina del cuerpo de la burbuja de carpetas para un ancho de cuerpo `bw`.
pub(crate) fn folder_stack_bubble_radius(bw: f64) -> f64 {
    let base: f64 = if bw >= 340.0 { 56.0 } else { 22.0 };
    base.min(bw * 0.5)
}

thread_local! {
    /// El último globo abierto dejó su cristal en manos del compositor.
    static COMPOSITOR_GLASS: Cell<bool> = const { Cell::new(false) };
}

/// Si el cristal de los globos lo dibuja el compositor (según el último que se abrió).
pub(crate) fn bubbles_use_compositor_glass() -> bool {
    COMPOSITOR_GLASS.get()
}

/// Pide al compositor el cristal del globo de `background` cada vez que se abre. Mientras la celda
/// valga `true`, el globo no pinta relleno ni reflejo: cuerpo y cola los dibuja el compositor.
pub(crate) fn delegate_bubble_glass(background: &DrawingArea, radius: f64) -> Rc<Cell<bool>> {
    let glass = Rc::new(Cell::new(false));
    let by_compositor = glass.clone();
    background.connect_map(move |area| {
        // El compositor solo recuerda las últimas colas: en cada apertura se le repite la suya.
        SENT_DOCK_TAILS.with(|sent| sent.borrow_mut().clear());
        let on = area
            .ancestor(Popover::static_type())
            .and_downcast::<Popover>()
            .is_some_and(|popover| malus_de_ui::bubble::request_compositor_glass(&popover, radius));
        by_compositor.set(on);
        if COMPOSITOR_GLASS.replace(on) != on {
            folders::refresh_stack_veil_css();
        }
        area.queue_draw();
    });
    glass
}

#[allow(clippy::too_many_arguments)]
fn draw_tahoe_bubble_surface(
    area: &DrawingArea,
    cr: &gtk4::cairo::Context,
    width: i32,
    height: i32,
    kind: TahoeBubbleKind,
    anchor: Option<&gtk4::Widget>,
    tail_anchor: DockPopoverTailAnchor,
    compositor_glass: bool,
) {
    if width <= 4 || height <= 4 {
        return;
    }
    let w = f64::from(width);
    let h = f64::from(height);
    let is_dark = libadwaita::StyleManager::default().is_dark();
    let glass_scale = malus_de_common::config::current_liquid_glass_scale();
    let pos = DOCK_CURRENT_POSITION.get();

    let g = f64::from(POPOVER_SHADOW_GUTTER);
    let bw = (w - g * 2.0).max(24.0);
    let bh = (h - g * 2.0 - POPOVER_BODY_BOTTOM_INSET).max(24.0);
    if area.has_css_class("dock-stack-frameless") {
        return;
    }
    let radius = match kind {
        TahoeBubbleKind::TooltipPill => (bh * 0.5).min(bw * 0.5),
        TahoeBubbleKind::ContextMenu => CONTEXT_MENU_RADIUS.min(bw * 0.5).min(bh * 0.5),
        TahoeBubbleKind::FolderStack => folder_stack_bubble_radius(bw).min(bh * 0.5),
    };
    let (tw, th) = match kind {
        TahoeBubbleKind::TooltipPill => (22.0, 8.5),
        TahoeBubbleKind::ContextMenu | TahoeBubbleKind::FolderStack => {
            (CONTEXT_MENU_TAIL_W, CONTEXT_MENU_TAIL_H)
        }
    };
    let default_center = match pos {
        DockPosition::Bottom => bx_center(g, bw),
        DockPosition::Left | DockPosition::Right => g + bh * 0.5,
    };
    let tail_center = if matches!(
        kind,
        TahoeBubbleKind::ContextMenu | TahoeBubbleKind::FolderStack
    ) {
        match tail_anchor {
            DockPopoverTailAnchor::ExactCenter => default_center,
            DockPopoverTailAnchor::FromStart(dist) => dist,
            DockPopoverTailAnchor::FromEnd(dist) => match pos {
                DockPosition::Bottom => w - dist,
                DockPosition::Left | DockPosition::Right => h - dist,
            },
            DockPopoverTailAnchor::Center => anchor
                .and_then(|btn| {
                    btn.compute_point(
                        area,
                        &gtk4::graphene::Point::new(
                            btn.width() as f32 * 0.5,
                            btn.height() as f32 * 0.5,
                        ),
                    )
                })
                .map(|pt| match pos {
                    DockPosition::Bottom => f64::from(pt.x()),
                    DockPosition::Left | DockPosition::Right => f64::from(pt.y()),
                })
                .unwrap_or(default_center),
        }
    } else {
        default_center
    };
    let (bx, by, tail) = (g, g, Some((pos, tail_center, tw, th)));

    // El compositor dibuja (o al menos sombrea) cuerpo y cola: le decimos dónde queda la cola, relativa al cuerpo.
    let placed = tahoe_tail_placement((bx, by, bw, bh), radius, tail).map(
        |(pos, center, half, th)| match pos {
            DockPosition::Bottom => (pos, center - bx, half, th),
            DockPosition::Left | DockPosition::Right => (pos, center - by, half, th),
        },
    );
    report_dock_tail(bw, bh, placed);
    if compositor_glass {
        return;
    }

    let _ = cr.save();

    // 1. La sombra difusa volumétrica la dibuja el compositor por GPU (`render_menu_shadow`),
    // evitando bandas sólidas duras alrededor de los menús contextuales y pilas de carpetas.

    // 2. Relleno translúcido Liquid Glass estilo macOS Tahoe
    build_tahoe_bubble_path(cr, bx, by, bw, bh, radius, tail);
    let fill_grad = gtk4::cairo::LinearGradient::new(0.0, by, 0.0, by + bh + 12.0);
    let [(tr, tg, tb, ta), (br, bg, bb, ba)] =
        tahoe_bubble_glass_fill(kind == TahoeBubbleKind::FolderStack, is_dark, glass_scale);
    fill_grad.add_color_stop_rgba(0.0, tr, tg, tb, ta);
    fill_grad.add_color_stop_rgba(1.0, br, bg, bb, ba);
    let _ = cr.set_source(&fill_grad);
    let _ = cr.fill();

    // 3. Reflejo de cristal curvo difuminado de 4 capas (idéntico al Dock):
    // abraza las curvas superior e inferior y desaparece a 0.0 en los laterales.
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let effective_r = radius.min(bw * 0.5).min(bh * 0.5);
    let curve_span = (effective_r * 0.92).max(16.0).min(bh * 0.44);
    let top_stop = (curve_span / bh).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    build_tahoe_bubble_path(cr, bx, by, bw, bh, radius, tail);
    let _ = cr.clip();

    if !reduce_transparency {
        let sheen = gtk4::cairo::LinearGradient::new(bx, by, bx, by + bh);
        let (ts, bs) = if is_dark { (0.055, 0.03) } else { (0.12, 0.06) };
        sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, ts);
        sheen.add_color_stop_rgba((top_stop * 0.68).min(0.45), 1.0, 1.0, 1.0, ts * 0.22);
        sheen.add_color_stop_rgba(0.50, 1.0, 1.0, 1.0, 0.0);
        sheen.add_color_stop_rgba((1.0 - top_stop * 0.55).max(0.55), 1.0, 1.0, 1.0, bs * 0.25);
        sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, bs);
        let _ = cr.set_source(&sheen);
        cr.rectangle(bx, by, bw, bh);
        let _ = cr.fill();
    }

    let (top_peak, bot_peak): (f64, f64) = if reduce_transparency {
        if is_dark { (0.14, 0.08) } else { (0.22, 0.14) }
    } else if is_dark {
        (0.24, 0.15)
    } else {
        (0.34, 0.22)
    };

    let feather_layers: [(f64, f64, f64); 4] = [
        (1.80, 5.2, 0.22),
        (1.20, 3.0, 0.34),
        (0.75, 1.3, 0.52),
        (0.55, 0.9, 0.78),
    ];

    for (inset, line_width, mult) in feather_layers {
        let iw = bw - inset * 2.0;
        let ih = bh - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        // El reflejo sigue también la curva de la cola (en vez de cruzar su base): la cola
        // interior conserva la altura, así que su punta queda `inset` px por dentro de la real.
        let inset_tail = tail.map(|(p, center, tw, th)| (p, center, (tw - inset * 1.6).max(8.0), th));
        build_tahoe_bubble_path(
            cr,
            bx + inset,
            by + inset,
            iw,
            ih,
            (effective_r - inset).max(1.0),
            inset_tail,
        );
        let grad = gtk4::cairo::LinearGradient::new(bx, by, bx, by + bh);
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
    let _ = cr.restore();
}

#[inline]
fn bx_center(bx: f64, bw: f64) -> f64 {
    bx + bw * 0.5
}

const POPOVER_SUBMENU_SHADOW_GUTTER: i32 = 18;

fn draw_tahoe_submenu_surface(cr: &gtk4::cairo::Context, width: i32, height: i32) {
    let w = f64::from(width);
    let h = f64::from(height);
    let g = f64::from(POPOVER_SUBMENU_SHADOW_GUTTER);
    let bw = (w - g * 2.0).max(16.0);
    let bh = (h - g * 2.0).max(16.0);
    if bw <= 16.0 || bh <= 16.0 {
        return;
    }

    let is_dark = malus_de_common::config::is_dark_mode_active();
    let opacity = malus_de_common::config::load_liquid_glass_opacity();
    let glass_scale = malus_de_common::config::liquid_glass_scale_for(opacity);
    let radius = SUBMENU_RADIUS.min(bw * 0.5).min(bh * 0.5);

    let _ = cr.save();
    build_tahoe_bubble_path(cr, g, g, bw, bh, radius, None);
    let fill_grad = gtk4::cairo::LinearGradient::new(0.0, g, 0.0, g + bh);
    if is_dark {
        let top_a =
            malus_de_common::config::scaled_liquid_glass_alpha(0.74, glass_scale, 0.28, 0.94);
        let bot_a =
            malus_de_common::config::scaled_liquid_glass_alpha(0.80, glass_scale, 0.34, 0.96);
        fill_grad.add_color_stop_rgba(0.0, 0.19, 0.20, 0.24, top_a);
        fill_grad.add_color_stop_rgba(1.0, 0.13, 0.14, 0.17, bot_a);
    } else {
        let top_a =
            malus_de_common::config::scaled_liquid_glass_alpha(0.72, glass_scale, 0.28, 0.95);
        let bot_a =
            malus_de_common::config::scaled_liquid_glass_alpha(0.66, glass_scale, 0.24, 0.93);
        fill_grad.add_color_stop_rgba(0.0, 0.96, 0.98, 1.0, top_a);
        fill_grad.add_color_stop_rgba(1.0, 0.91, 0.94, 0.98, bot_a);
    }
    let _ = cr.set_source(&fill_grad);
    let _ = cr.fill();

    let reduce_transparency = malus_de_common::config::load_reduce_transparency();
    let curve_span = (radius * 0.92).max(14.0).min(bh * 0.44);
    let top_stop = (curve_span / bh).clamp(0.05, 0.44);
    let bot_stop = (1.0 - top_stop).clamp(0.56, 0.95);

    let _ = cr.save();
    build_tahoe_bubble_path(cr, g, g, bw, bh, radius, None);
    let _ = cr.clip();
    let (top_peak, bot_peak): (f64, f64) = if reduce_transparency {
        if is_dark { (0.14, 0.08) } else { (0.22, 0.14) }
    } else if is_dark {
        (0.24, 0.15)
    } else {
        (0.34, 0.22)
    };
    for (inset, line_width, mult) in [
        (1.60, 4.4, 0.22),
        (1.05, 2.5, 0.34),
        (0.65, 1.2, 0.52),
        (0.50, 0.9, 0.78),
    ] {
        let iw = bw - inset * 2.0;
        let ih = bh - inset * 2.0;
        if iw <= 2.0 || ih <= 2.0 {
            continue;
        }
        build_tahoe_bubble_path(
            cr,
            g + inset,
            g + inset,
            iw,
            ih,
            (radius - inset).max(1.0),
            None,
        );
        let grad = gtk4::cairo::LinearGradient::new(g, g, g, g + bh);
        let tp = (top_peak * mult).min(1.0);
        let bp = (bot_peak * mult).min(1.0);
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(top_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(bot_stop, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);
        cr.set_line_width(line_width);
        let _ = cr.set_source(&grad);
        let _ = cr.stroke();
    }
    let _ = cr.restore();
    let _ = cr.restore();
}

fn create_dock_submenu_surface(menu_box: &GtkBox) -> Overlay {
    let overlay = Overlay::new();
    overlay.add_css_class("popover-surface");
    overlay.set_vexpand(false);
    overlay.set_valign(gtk4::Align::Start);
    menu_box.add_css_class("popover-menu-content");
    menu_box.set_vexpand(false);
    menu_box.set_size_request(152, -1);

    let background = DrawingArea::new();
    background.add_css_class("popover-surface");
    background.set_can_target(false);
    background.set_hexpand(true);
    background.set_vexpand(false);
    let glass = delegate_bubble_glass(&background, SUBMENU_RADIUS);
    background.set_draw_func(move |_, cr, w, h| {
        if !glass.get() {
            draw_tahoe_submenu_surface(cr, w, h);
        }
    });

    overlay.set_child(Some(&background));
    overlay.add_overlay(menu_box);
    overlay.set_measure_overlay(menu_box, true);
    overlay.set_clip_overlay(menu_box, false);

    menu_box.set_halign(gtk4::Align::Fill);
    menu_box.set_valign(gtk4::Align::Start);
    menu_box.set_margin_start(5 + POPOVER_SUBMENU_SHADOW_GUTTER);
    menu_box.set_margin_end(5 + POPOVER_SUBMENU_SHADOW_GUTTER);
    menu_box.set_margin_top(5 + POPOVER_SUBMENU_SHADOW_GUTTER);
    menu_box.set_margin_bottom(5 + POPOVER_SUBMENU_SHADOW_GUTTER);
    overlay
}

fn create_popover_surface(
    menu_box: &GtkBox,
    anchor: Option<&gtk4::Widget>,
    tail_anchor_cell: Option<Rc<Cell<DockPopoverTailAnchor>>>,
) -> Overlay {
    create_popover_surface_with_kind(
        menu_box,
        anchor,
        tail_anchor_cell,
        TahoeBubbleKind::ContextMenu,
    )
}

fn create_folder_stack_surface(
    menu_box: &GtkBox,
    anchor: Option<&gtk4::Widget>,
    tail_anchor_cell: Option<Rc<Cell<DockPopoverTailAnchor>>>,
) -> Overlay {
    create_popover_surface_with_kind(
        menu_box,
        anchor,
        tail_anchor_cell,
        TahoeBubbleKind::FolderStack,
    )
}

fn create_popover_surface_with_kind(
    menu_box: &GtkBox,
    anchor: Option<&gtk4::Widget>,
    tail_anchor_cell: Option<Rc<Cell<DockPopoverTailAnchor>>>,
    kind: TahoeBubbleKind,
) -> Overlay {
    let overlay = Overlay::new();
    overlay.add_css_class("popover-surface");
    overlay.set_vexpand(false);
    overlay.set_valign(gtk4::Align::Start);
    menu_box.add_css_class("popover-menu-content");
    menu_box.set_vexpand(false);
    menu_box.set_size_request(176, -1);

    let background = DrawingArea::new();
    background.add_css_class("popover-surface");
    background.set_can_target(false);
    background.set_hexpand(true);
    background.set_vexpand(false);

    let anchor_weak = anchor.map(glib::object::ObjectExt::downgrade);
    let glass = delegate_bubble_glass(&background, CONTEXT_MENU_RADIUS);
    background.set_draw_func(move |area, cr, width, height| {
        let anchor_ref = anchor_weak.as_ref().and_then(|w| w.upgrade());
        let tail_anchor = tail_anchor_cell
            .as_ref()
            .map(|c| c.get())
            .unwrap_or(DockPopoverTailAnchor::Center);
        draw_tahoe_bubble_surface(
            area,
            cr,
            width,
            height,
            kind,
            anchor_ref.as_ref(),
            tail_anchor,
            glass.get(),
        );
    });

    overlay.set_child(Some(&background));
    overlay.add_overlay(menu_box);
    overlay.set_measure_overlay(menu_box, true);
    overlay.set_clip_overlay(menu_box, false);

    menu_box.set_halign(gtk4::Align::Fill);
    menu_box.set_valign(gtk4::Align::Start);
    menu_box.set_margin_start(5 + POPOVER_SHADOW_GUTTER);
    menu_box.set_margin_end(5 + POPOVER_SHADOW_GUTTER);
    menu_box.set_margin_top(5 + POPOVER_SHADOW_GUTTER);
    menu_box.set_margin_bottom(40 + POPOVER_SHADOW_GUTTER);

    overlay
}

/// Restringe la `input_region` Wayland de un popover del Dock estrictamente al cuerpo visible
/// de la burbuja (excluyendo el gutter transparente de sombra y cola), para que la franja inferior
/// transparente que solapa el icono del Dock nunca intercepte hover ni clics sobre los iconos.
pub(crate) fn apply_dock_popover_input_region(
    popover: &Popover,
    gutter: i32,
    bottom_inset: i32,
) {
    let apply_now = move |surface: &gdk::Surface, w: i32, h: i32| {
        if w <= 0 || h <= 0 {
            return;
        }
        let body_w = (w - gutter * 2).max(1);
        let body_h = (h - gutter * 2 - bottom_inset).max(1);
        let region = gtk4::cairo::Region::create_rectangle(&gtk4::cairo::RectangleInt::new(
            gutter, gutter, body_w, body_h,
        ));
        surface.set_input_region(&region);
    };
    let last_committed = Rc::new(Cell::new((0i32, 0i32)));
    {
        let last_c = last_committed.clone();
        popover.connect_realize(move |pop| {
            if let Some(surface) = pop.surface() {
                let last_l = last_c.clone();
                surface.connect_layout(move |surf, w, h| {
                    apply_now(surf, w, h);
                    let surf_idle = surf.clone();
                    let last_i = last_l.clone();
                    glib::idle_add_local_once(move || {
                        let cw = surf_idle.width();
                        let ch = surf_idle.height();
                        apply_now(&surf_idle, cw, ch);
                        if last_i.replace((cw, ch)) != (cw, ch) {
                            surf_idle.queue_render();
                        }
                    });
                });
            }
        });
    }
    {
        let last_m = last_committed;
        popover.connect_map(move |pop| {
            last_m.set((0, 0));
            if let Some(surface) = pop.surface() {
                let w = surface.width();
                let h = surface.height();
                apply_now(&surface, w, h);
                let surf_idle = surface.clone();
                let last_i = last_m.clone();
                glib::idle_add_local_once(move || {
                    let cw = surf_idle.width();
                    let ch = surf_idle.height();
                    apply_now(&surf_idle, cw, ch);
                    if last_i.replace((cw, ch)) != (cw, ch) {
                        surf_idle.queue_render();
                    }
                });
            }
        });
    }
}

pub(crate) fn apply_dock_popover_body_input_region(popover: &Popover) {
    apply_dock_popover_input_region(
        popover,
        POPOVER_SHADOW_GUTTER,
        POPOVER_BODY_BOTTOM_INSET.round() as i32,
    );
}

/// Hace que un popover puramente visual (como el tooltip de nombre de app) tenga `input_region`
/// completamente vacía en cada layout/map para no robar hover ni clics de la parte superior de los iconos.
fn apply_empty_popover_input_region(popover: &Popover) {
    let apply_empty = |surface: &gdk::Surface| {
        let empty = gtk4::cairo::Region::create();
        surface.set_input_region(&empty);
    };
    let last_committed = Rc::new(Cell::new((0i32, 0i32)));
    {
        let last_c = last_committed.clone();
        popover.connect_realize(move |pop| {
            if let Some(surface) = pop.surface() {
                apply_empty(&surface);
                let last_l = last_c.clone();
                surface.connect_layout(move |surf, w, h| {
                    apply_empty(surf);
                    let surf_idle = surf.clone();
                    let last_i = last_l.clone();
                    glib::idle_add_local_once(move || {
                        apply_empty(&surf_idle);
                        if last_i.replace((w, h)) != (w, h) {
                            surf_idle.queue_render();
                        }
                    });
                });
            }
        });
    }
    {
        let last_m = last_committed;
        popover.connect_map(move |pop| {
            last_m.set((0, 0));
            if let Some(surface) = pop.surface() {
                apply_empty(&surface);
                let surf_idle = surface.clone();
                let last_i = last_m.clone();
                glib::idle_add_local_once(move || {
                    apply_empty(&surf_idle);
                    let cw = surf_idle.width();
                    let ch = surf_idle.height();
                    if last_i.replace((cw, ch)) != (cw, ch) {
                        surf_idle.queue_render();
                    }
                });
            }
        });
    }
}

/// Engancha `popover` a `anchor` y lo mantiene enganchado mientras `anchor` esté en una ventana.
///
/// GTK exige soltar los popovers de un widget que se va (`unrealize`), pero `unrealize` no significa
/// que se vaya para siempre: al apagarse o cambiar una pantalla, gtk4-layer-shell recrea la ventana
/// del Dock con los mismos botones. Por eso se vuelve a enganchar en `realize`; mostrar un popover
/// sin padre es una violación de segmento dentro de GTK y se lleva por delante toda la shell.
pub(crate) fn attach_popover_to_anchor(anchor: &impl IsA<gtk4::Widget>, popover: &Popover) {
    let anchor = anchor.upcast_ref::<gtk4::Widget>();
    popover.set_parent(anchor);
    let pop_out = popover.clone();
    anchor.connect_unrealize(move |_| {
        // Cerrarlo antes de soltarlo: así avisa con `closed` y no reaparece solo al reengancharse.
        // `get_visible` y no `is_visible`: la ventana ya está oculta y este último daría falso.
        if pop_out.get_visible() {
            pop_out.popdown();
        }
        if pop_out.parent().is_some() {
            pop_out.unparent();
        }
    });
    let pop_in = popover.clone();
    anchor.connect_realize(move |anchor| {
        if pop_in.parent().is_none() {
            pop_in.set_parent(anchor);
        }
    });
}

/// Crea y adjunta un popover píldora con cola curva estilo macOS Tahoe para el nombre de la app al pasar el cursor.
fn attach_dock_hover_tooltip(anchor: &Button, label_text: &str) -> Popover {
    let tooltip = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover", "dock-hover-tooltip"])
        .has_arrow(false)
        .autohide(false)
        .focusable(false)
        .can_focus(false)
        .can_target(false)
        .position(gtk4::PositionType::Top)
        .build();

    let pill_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .height_request(32)
        .build();
    let label = Label::builder()
        .label(label_text)
        .css_classes(["dock-hover-tooltip-label"])
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .single_line_mode(true)
        .build();
    pill_box.append(&label);

    let overlay = Overlay::new();
    overlay.add_css_class("popover-surface");
    overlay.set_can_target(false);
    let background = DrawingArea::new();
    background.add_css_class("popover-surface");
    background.set_can_target(false);
    background.set_hexpand(true);
    background.set_vexpand(false);
    let glass = delegate_bubble_glass(&background, CONTEXT_MENU_RADIUS);
    background.set_draw_func(move |area, cr, width, height| {
        draw_tahoe_bubble_surface(
            area,
            cr,
            width,
            height,
            TahoeBubbleKind::TooltipPill,
            None,
            DockPopoverTailAnchor::Center,
            glass.get(),
        );
    });

    overlay.set_child(Some(&background));
    overlay.add_overlay(&pill_box);
    overlay.set_measure_overlay(&pill_box, true);
    overlay.set_clip_overlay(&pill_box, false);

    pill_box.set_margin_start(POPOVER_SHADOW_GUTTER);
    pill_box.set_margin_end(POPOVER_SHADOW_GUTTER);
    pill_box.set_margin_top(POPOVER_SHADOW_GUTTER);
    pill_box.set_margin_bottom(35 + POPOVER_SHADOW_GUTTER);

    tooltip.set_child(Some(&overlay));
    attach_popover_to_anchor(anchor, &tooltip);
    apply_empty_popover_input_region(&tooltip);

    register_dock_hover_tooltip(anchor, &tooltip);
    DOCK_BUTTON_LABELS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(b, _)| b.upgrade().is_some_and(|existing| existing != *anchor));
        list.push((anchor.downgrade(), label_text.to_string()));
    });

    tooltip
}

fn resize_switcher_window(
    window: &Window,
    surface: &Overlay,
    switcher_box: &GtkBox,
    background: &DrawingArea,
) {
    switcher_box.queue_resize();
    surface.queue_resize();

    let (_, width, _, _) = surface.measure(Orientation::Horizontal, -1);
    let width = width.max(1);
    let (_, height, _, _) = surface.measure(Orientation::Vertical, width);
    let height = height.max(1);

    window.set_default_size(width, height);
    window.queue_resize();
    background.queue_draw();
}

fn update_dock_surface_input_region(window: &ApplicationWindow, revealed: bool, width: i32, height: i32) {
    if let Some(surface) = window.surface() {
        if revealed {
            let region = gtk4::cairo::Region::create_rectangle(
                &gtk4::cairo::RectangleInt::new(0, 0, width.max(1), height.max(1)),
            );
            surface.set_input_region(&region);
        } else {
            let empty = gtk4::cairo::Region::create();
            surface.set_input_region(&empty);
        }
    }
}

fn queue_dock_resize_mode(
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    allow_grow: bool,
) {
    if !dock_bar.is_visible() {
        update_dock_surface_input_region(window, false, 1, 1);
        if window.width() != 1 || window.height() != 1 {
            window.set_default_size(1, 1);
        }
        window.queue_resize();
        return;
    }

    dock_bar.queue_resize();
    dock_root.queue_resize();

    let (min_w, nat_w, _, _) = dock_root.measure(Orientation::Horizontal, -1);
    let width = nat_w.max(min_w);
    if (1..=16384).contains(&width) {
        let (min_h, nat_h, _, _) = dock_root.measure(Orientation::Vertical, width);
        let height = nat_h.max(min_h);
        let should_update = if allow_grow {
            width != window.width() || height != window.height()
        } else {
            width < window.width() || height < window.height()
        };
        if (1..=16384).contains(&height) && should_update {
            window.set_default_size(width, height);
        }
        update_dock_surface_input_region(window, true, width, height);
    }

    window.queue_resize();
}

thread_local! {
    static DOCK_TRANSITION_RESIZE_DEADLINE: RefCell<Option<std::time::Instant>> =
        const { RefCell::new(None) };
    static DOCK_TRANSITION_RESIZE_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

fn drive_dock_transition_resize(
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    duration_ms: u64,
) {
    let deadline = std::time::Instant::now() + Duration::from_millis(duration_ms);
    DOCK_TRANSITION_RESIZE_DEADLINE.with(|cell| {
        let mut cur = cell.borrow_mut();
        if cur.is_none_or(|existing| deadline > existing) {
            *cur = Some(deadline);
        }
    });
    if DOCK_TRANSITION_RESIZE_ACTIVE.replace(true) {
        return;
    }
    let window = window.clone();
    let dock_root = dock_root.clone();
    let dock_bar = dock_bar.clone();
    glib::timeout_add_local(Duration::from_millis(16), move || {
        queue_dock_resize_mode(&window, &dock_root, &dock_bar, true);
        let done = DOCK_TRANSITION_RESIZE_DEADLINE.with(|cell| {
            cell.borrow()
                .is_none_or(|end| std::time::Instant::now() >= end)
        });
        if done {
            DOCK_TRANSITION_RESIZE_ACTIVE.set(false);
            DOCK_TRANSITION_RESIZE_DEADLINE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            queue_dock_resize_mode(&window, &dock_root, &dock_bar, true);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn queue_dock_resize(window: &ApplicationWindow, dock_root: &GtkBox, dock_bar: &Overlay) {
    queue_dock_resize_mode(window, dock_root, dock_bar, false);
}

fn has_visible_dock_popover(widget: &gtk4::Widget) -> bool {
    if let Ok(popover) = widget.clone().downcast::<Popover>() {
        if popover.is_visible() {
            return true;
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if has_visible_dock_popover(&c) {
            return true;
        }
        child = c.next_sibling();
    }
    false
}

fn schedule_auto_hide_check(
    delay_ms: u64,
    hovered_check: Rc<Cell<bool>>,
    edge_check: Rc<Cell<bool>>,
    auto_hide_check: Rc<Cell<bool>>,
    cfg_check: Rc<RefCell<DockConfig>>,
    layout_check: Rc<DockLayoutRefs>,
    min_cache_check: Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
    dock_content_check: GtkBox,
) {
    let my_gen = DOCK_AUTO_HIDE_HIDE_GEN.with(|g| {
        let next = g.get().wrapping_add(1);
        g.set(next);
        next
    });
    glib::timeout_add_local_once(Duration::from_millis(delay_ms), move || {
        if DOCK_AUTO_HIDE_HIDE_GEN.with(Cell::get) != my_gen {
            return;
        }
        let cfg = cfg_check.borrow();
        if !cfg.auto_hide || hovered_check.get() || edge_check.get() || !auto_hide_check.get() {
            return;
        }
        if DOCK_CONTEXT_MENU_OPEN.get()
            || has_visible_dock_popover(dock_content_check.upcast_ref())
        {
            drop(cfg);
            schedule_auto_hide_check(
                150,
                hovered_check,
                edge_check,
                auto_hide_check,
                cfg_check,
                layout_check,
                min_cache_check,
                dock_content_check,
            );
            return;
        }
        auto_hide_check.set(false);
        set_dock_auto_hide_visibility(&layout_check, &cfg, false);
    });
}

fn sync_dock_apps_placeholder(apps_box: &GtkBox, placeholder: &GtkBox) {
    let (_, width, _, _) = apps_box.measure(Orientation::Horizontal, -1);
    if placeholder.width_request() != width {
        placeholder.set_size_request(width, -1);
    }
}

struct DockPlaceholderWidthAnimation {
    current_width: f64,
    target_width: f64,
}

fn start_dock_placeholder_width_animation(
    animation: &Rc<RefCell<DockPlaceholderWidthAnimation>>,
    animation_running: &Rc<Cell<bool>>,
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    apps_box: &GtkBox,
    placeholder: &GtkBox,
) {
    let (_, target_width, _, _) = apps_box.measure(Orientation::Horizontal, -1);
    animation.borrow_mut().target_width = target_width.max(0) as f64;
    if animation_running.replace(true) {
        return;
    }

    let animation = animation.clone();
    let animation_running = animation_running.clone();
    let window = window.clone();
    let dock_root = dock_root.clone();
    let dock_bar = dock_bar.clone();
    let placeholder = placeholder.clone();
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let mut animation = animation.borrow_mut();
        let difference = animation.target_width - animation.current_width;
        if difference.abs() < 0.5 {
            animation.current_width = animation.target_width;
        } else {
            animation.current_width += difference * 0.18;
        }
        let width = animation.current_width.round().max(0.0) as i32;
        let settled = difference.abs() < 0.5;
        drop(animation);

        if placeholder.width_request() != width {
            placeholder.set_size_request(width, -1);
            queue_dock_resize(&window, &dock_root, &dock_bar);
        }
        if settled {
            animation_running.set(false);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn draw_dock_edge_highlights(
    context: &gtk4::cairo::Context,
    fill: gdk::RGBA,
    width: i32,
    height: i32,
    corner_radii: (f64, f64),
    position: DockPosition,
    refraction_enabled: bool,
) {
    if width <= 4 || height <= 4 {
        return;
    }

    let w = width as f64;
    let h = height as f64;
    let exponent = malus_de_common::config::DOCK_SQUIRCLE_EXPONENT as f64;
    let max_r = (w * 0.5).min(h * 0.5);
    let r_top = corner_radii.0.clamp(0.0, max_r);
    let r_bot = corner_radii.1.clamp(0.0, max_r);
    let is_dark = malus_de_common::config::is_dark_mode_active();
    let reduce_transparency = malus_de_common::config::load_reduce_transparency();

    let _ = context.save();
    squircle_path_with_top_bottom_radii(context, 0.0, 0.0, w, h, r_top, r_bot, exponent);
    // 0. Fondo del cristal, pintado aquí con la silueta squircle exacta (el color viene de la
    // propiedad CSS `color` de `.dock-glass-fill`). El compositor ya no recorta la superficie:
    // esa máscara borraba la esquina de los iconos ampliados que sobresalen por encima del Dock.
    context.set_source_rgba(
        fill.red() as f64,
        fill.green() as f64,
        fill.blue() as f64,
        fill.alpha() as f64,
    );
    let _ = context.fill_preserve();
    let _ = context.clip();

    // 1. Velo interior muy sutil en los bordes largos para profundidad de cristal
    // En modo refracción Liquid Glass, el shader GPU ya calcula la transmisión adaptativa
    // y el bisel óptico: omitir el velo blanco evita opacar el texto y los bordes refractados.
    if !reduce_transparency && !refraction_enabled {
        let sheen = match position {
            DockPosition::Bottom => gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h),
            DockPosition::Left => gtk4::cairo::LinearGradient::new(0.0, 0.0, w, 0.0),
            DockPosition::Right => gtk4::cairo::LinearGradient::new(w, 0.0, 0.0, 0.0),
        };
        if is_dark {
            sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.055);
            sheen.add_color_stop_rgba(0.24, 1.0, 1.0, 1.0, 0.012);
            sheen.add_color_stop_rgba(0.55, 1.0, 1.0, 1.0, 0.0);
            sheen.add_color_stop_rgba(0.86, 1.0, 1.0, 1.0, 0.008);
            sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.03);
        } else {
            sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 0.12);
            sheen.add_color_stop_rgba(0.24, 1.0, 1.0, 1.0, 0.025);
            sheen.add_color_stop_rgba(0.55, 1.0, 1.0, 1.0, 0.0);
            sheen.add_color_stop_rgba(0.86, 1.0, 1.0, 1.0, 0.015);
            sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.06);
        }
        let _ = context.set_source(&sheen);
        context.rectangle(0.0, 0.0, w, h);
        let _ = context.fill();
    }

    // 2. Reflejo de cristal difuminado (concéntrico emplumado):
    // En modo refracción se usa un micro-filo especular limpio + contorno exterior oscuro muy fino
    // en modo claro para complementar el brillo Fresnel del compositor sin saturar sobre blanco.
    let (top_peak, bot_peak): (f64, f64) = if reduce_transparency {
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

    // (inset concéntrico, grosor de trazo, factor de opacidad por capa)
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
        if w <= inset * 2.0 + 2.0 || h <= inset * 2.0 + 2.0 {
            continue;
        }
        let inset_r_top = if r_top > 0.5 {
            (r_top - inset).max(0.0)
        } else {
            0.0
        };
        let inset_r_bot = if r_bot > 0.5 {
            (r_bot - inset).max(0.0)
        } else {
            0.0
        };
        squircle_path_with_top_bottom_radii(
            context,
            inset,
            inset,
            w - inset * 2.0,
            h - inset * 2.0,
            inset_r_top,
            inset_r_bot,
            exponent,
        );
        let grad = match position {
            DockPosition::Bottom => gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, h),
            DockPosition::Left => gtk4::cairo::LinearGradient::new(0.0, 0.0, w, 0.0),
            DockPosition::Right => gtk4::cairo::LinearGradient::new(w, 0.0, 0.0, 0.0),
        };
        let tp = top_peak * mult;
        let bp = bot_peak * mult;
        grad.add_color_stop_rgba(0.00, 1.0, 1.0, 1.0, tp);
        grad.add_color_stop_rgba(0.14, 1.0, 1.0, 1.0, tp * 0.62);
        grad.add_color_stop_rgba(0.28, 1.0, 1.0, 1.0, tp * 0.12);
        grad.add_color_stop_rgba(0.36, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(0.66, 1.0, 1.0, 1.0, 0.0);
        grad.add_color_stop_rgba(0.76, 1.0, 1.0, 1.0, bp * 0.15);
        grad.add_color_stop_rgba(0.88, 1.0, 1.0, 1.0, bp * 0.65);
        grad.add_color_stop_rgba(1.00, 1.0, 1.0, 1.0, bp);

        context.set_line_width(line_width);
        let _ = context.set_source(&grad);
        let _ = context.stroke();
    }

    // 3. En modo refracción claro, contorno exterior refractivo ultradelgado (~0.85px)
    // para definir el borde del cristal incluso sobre ventanas completamente blancas.
    if refraction_enabled && !reduce_transparency && !is_dark {
        let inset = 0.45;
        if w > inset * 2.0 + 2.0 && h > inset * 2.0 + 2.0 {
            let inset_r_top = if r_top > 0.5 {
                (r_top - inset).max(0.0)
            } else {
                0.0
            };
            let inset_r_bot = if r_bot > 0.5 {
                (r_bot - inset).max(0.0)
            } else {
                0.0
            };
            squircle_path_with_top_bottom_radii(
                context,
                inset,
                inset,
                w - inset * 2.0,
                h - inset * 2.0,
                inset_r_top,
                inset_r_bot,
                exponent,
            );
            context.set_line_width(0.85);
            context.set_source_rgba(0.0, 0.0, 0.0, 0.085);
            let _ = context.stroke();
        }
    }

    let _ = context.restore();
}

fn check_trash_full() -> bool {
    let trash = gio::File::for_uri("trash:///");
    if let Ok(enumerator) = trash.enumerate_children(
        "standard::name",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    ) {
        enumerator.into_iter().next().is_some()
    } else {
        false
    }
}

fn should_ignore_app(identifier: &str) -> bool {
    let lower = identifier.to_lowercase();
    let ignored = [
        "top-bar",
        "layer-shell",
        "desktop",
        "gdm",
        "compositor",
        "xwayland",
        "malus-session",
        "xsettings",
        "pipewire",
        "wireplumber",
        "gnome-shell",
        "unknown",
        "malus-de-shell",
        "org.malus_de.shell",
        "malus-de-top-bar",
        "malus-de-dock",
        "malus-de-wallpaper",
        "malus-de-link",
        "malus-de-canopy",
        "malus-de-notifications",
        "polkit",
        "authentication-agent",
        "auth-agent",
        "autenticar",
        "authenticate",
        "pinentry",
        "ssh-askpass",
        "gcr-prompter",
        "xdg-desktop-portal",
        "nm-applet",
        "blueman-applet",
        "ibus-",
        "fcitx",
        "kwalletd",
    ];
    ignored.iter().any(|ign| lower.contains(ign))
}

fn safe_app_info_executable(
    app_info: &impl glib::object::IsA<gio::AppInfo>,
) -> Option<std::path::PathBuf> {
    use glib::translate::ToGlibPtr;
    unsafe {
        let ptr = gio::ffi::g_app_info_get_executable(app_info.as_ref().to_glib_none().0);
        if ptr.is_null() {
            None
        } else {
            let cstr = std::ffi::CStr::from_ptr(ptr);
            cstr.to_str().ok().map(std::path::PathBuf::from)
        }
    }
}

fn safe_app_info_commandline(app_info: &impl glib::object::IsA<gio::AppInfo>) -> Option<String> {
    use glib::translate::ToGlibPtr;
    unsafe {
        let ptr = gio::ffi::g_app_info_get_commandline(app_info.as_ref().to_glib_none().0);
        if ptr.is_null() {
            None
        } else {
            let cstr = std::ffi::CStr::from_ptr(ptr);
            cstr.to_str().ok().map(str::to_string)
        }
    }
}

fn split_command_args(cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;

    for ch in cmd.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn clean_desktop_commandline(raw: &str) -> Option<String> {
    let tokens = split_command_args(raw);
    let mut cleaned: Vec<String> = Vec::new();
    let mut skip_next = false;

    for tok in tokens {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(
            tok.as_str(),
            "%f" | "%F"
                | "%u"
                | "%U"
                | "%d"
                | "%D"
                | "%n"
                | "%N"
                | "%i"
                | "%c"
                | "%k"
                | "%v"
                | "%m"
                | "@@u"
                | "@@"
        ) {
            continue;
        }
        if tok == "--file-forwarding" {
            continue;
        }
        if tok.contains('%') && tok.starts_with('%') && tok.len() == 2 {
            continue;
        }
        if tok == "--icon" && cleaned.last().is_some() {
            skip_next = true;
            continue;
        }
        let formatted = if tok.chars().any(char::is_whitespace) {
            format!("\"{}\"", tok.replace('"', "\\\""))
        } else {
            tok
        };
        cleaned.push(formatted);
    }

    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.join(" "))
    }
}

fn extract_gio_icon_name(icon: &gio::Icon) -> Option<String> {
    if let Some(themed) = icon.downcast_ref::<gio::ThemedIcon>() {
        if let Some(first) = themed.names().into_iter().next() {
            let trimmed = first.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(file_icon) = icon.downcast_ref::<gio::FileIcon>() {
        if let Some(path) = file_icon.file().path() {
            return Some(path.to_string_lossy().to_string());
        }
    }
    let raw = IconExt::to_string(icon)?.to_string();
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix(". GThemedIcon ") {
        rest.split_whitespace().next().map(str::to_string)
    } else if !trimmed.is_empty() {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn build_dock_app_from_app_info(
    identifier: &str,
    app_info: &gio::AppInfo,
) -> DockAppConfig {
    let lower = identifier.to_lowercase();
    let desktop_info = app_info.downcast_ref::<gio::DesktopAppInfo>();
    let name = app_info.name().to_string();
    let icon = app_info
        .icon()
        .as_ref()
        .and_then(extract_gio_icon_name)
        .unwrap_or_else(|| "application-x-executable".to_string());
    let exec = safe_app_info_commandline(app_info)
        .and_then(|raw| clean_desktop_commandline(&raw))
        .or_else(|| {
            safe_app_info_executable(app_info).map(|p| p.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| identifier.to_string());

    let mut matchers = Vec::new();
    let mut push_unique = |val: String| {
        let trimmed = val.trim().to_string();
        if !trimmed.is_empty()
            && !matchers
                .iter()
                .any(|m: &String| m.eq_ignore_ascii_case(&trimmed))
        {
            matchers.push(trimmed);
        }
    };
    push_unique(identifier.to_string());
    push_unique(lower);
    push_unique(name.to_lowercase());
    if let Some(id) = app_info.id() {
        let stem = id.trim().trim_end_matches(".desktop").to_lowercase();
        push_unique(stem);
    }
    if let Some(wm) = desktop_info.and_then(|d| d.startup_wm_class()) {
        push_unique(wm.to_lowercase());
    }
    if let Some(exe_base) = normalized_command_basename(&exec) {
        push_unique(exe_base);
    }

    DockAppConfig {
        name,
        icon,
        command: exec,
        matchers,
        icon_appearance: DockIconAppearance::Auto,
    }
}

fn resolve_launchable_desktop_app_config(identifier: &str) -> Option<DockAppConfig> {
    if identifier.trim().is_empty() || should_ignore_app(identifier) {
        return None;
    }
    let lower = identifier.to_lowercase();

    // 1. Mapeo específico para Ajustes del Sistema de Malus DE
    if lower == "dev.malus.settings"
        || lower == "malus-de-settings"
        || (lower.contains("malus") && lower.contains("settings"))
    {
        return Some(DockAppConfig {
            name: t("dock.app_system_settings").to_string(),
            icon: "dev.malus.Settings".to_string(),
            command: "malus-de-settings".to_string(),
            matchers: vec![
                "malus-de-settings".to_string(),
                "dev.malus.settings".to_string(),
                "dev.malus.Settings".to_string(),
                "ajustes".to_string(),
                "settings".to_string(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        });
    }

    // 1.1. Mapeo específico para Branches de Malus DE
    if lower == "dev.malus.branches"
        || lower == "malus-de-branches"
        || (lower.contains("malus") && lower.contains("branches"))
    {
        return Some(DockAppConfig {
            name: "Branches".to_string(),
            icon: "dev.malus.Branches".to_string(),
            command: "malus-de-branches".to_string(),
            matchers: vec![
                "dev.malus.Branches".to_string(),
                "dev.malus.branches".to_string(),
                "malus-de-branches".to_string(),
                "branches".to_string(),
                "files".to_string(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        });
    }

    // 1.2. Mapeo específico para Terminal nativa de Malus DE
    if lower == "dev.malus.terminal"
        || lower == "malus-de-terminal"
        || (lower.contains("malus") && lower.contains("terminal"))
    {
        return Some(DockAppConfig {
            name: "Terminal".to_string(),
            icon: "dev.malus.Terminal".to_string(),
            command: "malus-de-terminal".to_string(),
            matchers: vec![
                "dev.malus.Terminal".to_string(),
                "dev.malus.terminal".to_string(),
                "malus-de-terminal".to_string(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        });
    }

    // 1.3. Mapeo específico para Portapapeles de Malus DE
    if lower == "dev.malus.clipboard"
        || lower == "malus-de-clipboard"
        || (lower.contains("malus") && lower.contains("clipboard"))
    {
        return Some(DockAppConfig {
            name: "Portapapeles".to_string(),
            icon: "dev.malus.Clipboard".to_string(),
            command: "malus-de-clipboard --show".to_string(),
            matchers: vec![
                "dev.malus.Clipboard".to_string(),
                "dev.malus.clipboard".to_string(),
                "malus-de-clipboard".to_string(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        });
    }

    // 1.4. Mapeo específico para Contraseñas de Malus DE
    if lower == "dev.malus.passwords"
        || lower == "malus-de-passwords"
        || (lower.contains("malus") && lower.contains("passwords"))
    {
        return Some(DockAppConfig {
            name: "Contraseñas".to_string(),
            icon: "dev.malus.Passwords".to_string(),
            command: "malus-de-passwords".to_string(),
            matchers: vec![
                "dev.malus.Passwords".to_string(),
                "dev.malus.passwords".to_string(),
                "malus-de-passwords".to_string(),
            ],
            icon_appearance: DockIconAppearance::Auto,
        });
    }

    let candidates = [
        format!("{}.desktop", identifier),
        format!("{}.desktop", lower),
        format!("{}-ide.desktop", lower),
        format!("org.gnome.{}.desktop", identifier),
        format!("org.gnome.{}.desktop", lower),
        identifier.to_string(),
        lower.clone(),
    ];
    for cand in &candidates {
        if let Some(info) = gio::DesktopAppInfo::new(cand) {
            if info.should_show() {
                return Some(build_dock_app_from_app_info(identifier, info.upcast_ref()));
            }
        }
    }

    let all_apps: Vec<gio::AppInfo> = gio::AppInfo::all()
        .into_iter()
        .filter(|app_info| app_info.should_show())
        .collect();

    // Primero coincidencias exactas (id, StartupWMClass, nombre, ejecutable)
    for app_info in &all_apps {
        let desktop_info = app_info.downcast_ref::<gio::DesktopAppInfo>();
        let exact_id = app_info.id().is_some_and(|id| {
            id.to_lowercase().trim_end_matches(".desktop") == lower
        });
        let exact_name = app_info.name().to_lowercase() == lower;
        let exact_wm_class = desktop_info
            .and_then(|d| d.startup_wm_class())
            .is_some_and(|wm| wm.eq_ignore_ascii_case(identifier));
        let exact_exec = safe_app_info_executable(app_info)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .is_some_and(|exe| exe.eq_ignore_ascii_case(identifier));
        if exact_id || exact_name || exact_wm_class || exact_exec {
            return Some(build_dock_app_from_app_info(identifier, app_info));
        }
    }

    // Después coincidencias parciales por segmento/prefijo para IDs de longitud razonable
    if lower.len() >= 3 {
        for app_info in &all_apps {
            let id_matches = app_info.id().is_some_and(|id| {
                let stem = id.to_lowercase();
                let stem = stem.trim_end_matches(".desktop");
                identity_matches_token(stem, &lower)
            });
            let exec_matches = safe_app_info_executable(app_info)
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .is_some_and(|exe| identity_matches_token(&exe, &lower));
            if id_matches || exec_matches {
                return Some(build_dock_app_from_app_info(identifier, app_info));
            }
        }
    }

    None
}

fn resolve_desktop_app_info(identifier: &str) -> (String, String, String, Vec<String>) {
    if let Some(cfg) = resolve_launchable_desktop_app_config(identifier) {
        return (cfg.name, cfg.icon, cfg.command, cfg.matchers);
    }

    let lower = identifier.to_lowercase();
    let name = capitalize(identifier);
    let icon = identifier.to_string();
    let exec = identifier.to_string();
    let matchers = vec![identifier.to_string(), lower];
    (name, icon, exec, matchers)
}

fn dock_app_display_name(app_cfg: &DockAppConfig) -> &str {
    let cmd_base = normalized_command_basename(&app_cfg.command);
    let name_low = app_cfg.name.trim().to_lowercase();
    if cmd_base.as_deref() == Some("malus-de-settings")
        || matches!(name_low.as_str(), "ajustes del sistema" | "system settings")
    {
        return t("dock.app_system_settings");
    }
    if cmd_base.as_deref() == Some("nautilus") && matches!(name_low.as_str(), "archivos" | "files")
    {
        return t("dock.app_files");
    }
    if cmd_base.as_deref() == Some("gnome-text-editor")
        && matches!(name_low.as_str(), "editor de texto" | "text editor")
    {
        return t("dock.app_text_editor");
    }
    if cmd_base.as_deref() == Some("gnome-calculator")
        && matches!(name_low.as_str(), "calculadora" | "calculator")
    {
        return t("dock.app_calculator");
    }
    &app_cfg.name
}

fn dock_app_context_actions(
    app_cfg: &DockAppConfig,
    is_running: bool,
) -> Vec<(&'static str, &'static [&'static str])> {
    let identity = [
        app_cfg.name.as_str(),
        app_cfg.icon.as_str(),
        app_cfg.command.as_str(),
    ]
    .into_iter()
    .chain(app_cfg.matchers.iter().map(String::as_str))
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();

    let mut actions = Vec::new();
    let is_branches = identity.contains("dev.malus.branches")
        || identity.contains("malus-de-branches")
        || identity
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part == "branches");
    if identity.contains("nautilus") || (is_branches && is_running) {
        actions.push((t("dock.action_new_window"), &["--new-window"][..]));
    }

    if identity
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == "brave")
    {
        actions.push((t("dock.action_incognito"), &["--incognito"][..]));
    }

    let is_code_editor = identity.contains("antigravity")
        || identity.contains("visual studio code")
        || identity.contains("vscode")
        || identity.contains("code-oss")
        || identity.contains("code-insiders")
        || identity
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part == "code");
    if is_code_editor {
        actions.push((t("dock.action_new_empty_window"), &["--new-window"][..]));
    }

    actions
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn clear_dock_bounce_classes(widget: &gtk4::Widget) {
    widget.remove_css_class("dock-bounce-up");
    widget.remove_css_class("dock-bounce-down");
    widget.remove_css_class("dock-bounce-rebound-up");
    widget.remove_css_class("dock-bounce-rebound-down");
    widget.remove_css_class("dock-bounce-settle-up");
    widget.remove_css_class("dock-bounce-settle-down");
}

fn bounce_dock_icon(
    icon_container: &gtk4::Widget,
    animation_id: Rc<Cell<u64>>,
    running_cache: Option<Rc<RefCell<Vec<String>>>>,
    matchers: Vec<String>,
) {
    let current_id = animation_id.get().wrapping_add(1);
    animation_id.set(current_id);
    clear_dock_bounce_classes(icon_container);

    let target = icon_container.clone();
    let anim_id = animation_id.clone();

    glib::timeout_add_local_once(Duration::from_millis(1), move || {
        if anim_id.get() != current_id {
            return;
        }
        run_dock_bounce_cycle(target, anim_id, current_id, running_cache, matchers, 0);
    });
}

fn run_dock_bounce_cycle(
    target: gtk4::Widget,
    animation_id: Rc<Cell<u64>>,
    current_id: u64,
    cache: Option<Rc<RefCell<Vec<String>>>>,
    matchers: Vec<String>,
    cycle_count: u32,
) {
    if animation_id.get() != current_id {
        return;
    }

    // Fase 1: Impulso ascendente contra la gravedad (230ms con desaceleración hasta -24px)
    clear_dock_bounce_classes(&target);
    target.add_css_class("dock-bounce-up");

    let target_down = target.clone();
    let anim_id_down = animation_id.clone();
    let cache_down = cache.clone();
    let matchers_down = matchers.clone();

    glib::timeout_add_local_once(Duration::from_millis(230), move || {
        if anim_id_down.get() != current_id {
            return;
        }

        // Fase 2: Caída libre acelerada por gravedad hasta la base del dock (180ms hasta y=0)
        target_down.remove_css_class("dock-bounce-up");
        target_down.add_css_class("dock-bounce-down");

        let target_check = target_down.clone();
        let anim_id_check = anim_id_down.clone();

        glib::timeout_add_local_once(Duration::from_millis(180), move || {
            if anim_id_check.get() != current_id {
                return;
            }

            // Impacto firme con la base: verificar si la aplicación ya se encuentra en ejecución
            let is_running = if let Some(cache_ref) = &cache_down {
                let running = cache_ref.borrow();
                !matchers_down.is_empty()
                    && running.iter().any(|r| {
                        let r_lower = r.to_lowercase();
                        matchers_down
                            .iter()
                            .any(|m| r_lower.contains(&m.to_lowercase()))
                    })
            } else {
                true
            };

            // Permitir hasta 3 saltos completos si la aplicación continúa cargando
            if !is_running && cycle_count + 1 < 3 {
                run_dock_bounce_cycle(
                    target_check,
                    anim_id_check,
                    current_id,
                    cache_down,
                    matchers_down,
                    cycle_count + 1,
                );
            } else {
                run_dock_bounce_decay(target_check, anim_id_check, current_id);
            }
        });
    });
}

fn run_dock_bounce_decay(target: gtk4::Widget, animation_id: Rc<Cell<u64>>, current_id: u64) {
    if animation_id.get() != current_id {
        return;
    }

    // Fase 3: Rebote elástico secundario (135ms con desaceleración hasta -8.5px)
    clear_dock_bounce_classes(&target);
    target.add_css_class("dock-bounce-rebound-up");

    let target_reb_down = target.clone();
    let anim_id_reb_down = animation_id.clone();

    glib::timeout_add_local_once(Duration::from_millis(135), move || {
        if anim_id_reb_down.get() != current_id {
            return;
        }

        // Fase 4: Segunda caída libre acelerada hacia la superficie (115ms hasta y=0)
        target_reb_down.remove_css_class("dock-bounce-rebound-up");
        target_reb_down.add_css_class("dock-bounce-rebound-down");

        let target_settle = target_reb_down.clone();
        let anim_id_settle = anim_id_reb_down.clone();

        glib::timeout_add_local_once(Duration::from_millis(115), move || {
            if anim_id_settle.get() != current_id {
                return;
            }

            // Fase 5: Micro-asentamiento elástico (75ms hasta -2px)
            target_settle.remove_css_class("dock-bounce-rebound-down");
            target_settle.add_css_class("dock-bounce-settle-up");

            let target_final = target_settle.clone();
            let anim_id_final = anim_id_settle.clone();

            glib::timeout_add_local_once(Duration::from_millis(75), move || {
                if anim_id_final.get() != current_id {
                    return;
                }

                // Fase 6: Contacto final y descanso absoluto en la superficie (70ms hasta y=0)
                target_final.remove_css_class("dock-bounce-settle-up");
                target_final.add_css_class("dock-bounce-settle-down");

                let target_cleanup = target_final.clone();
                let anim_id_cleanup = anim_id_final.clone();

                glib::timeout_add_local_once(Duration::from_millis(70), move || {
                    if anim_id_cleanup.get() == current_id {
                        clear_dock_bounce_classes(&target_cleanup);
                    }
                });
            });
        });
    });
}

fn find_matching_running_app(
    running: &[String],
    matchers: &[String],
    app_name: &str,
) -> Option<String> {
    running
        .iter()
        .find(|identity| matches_dock_app(matchers, app_name, identity))
        .cloned()
}

fn matches_dock_app(matchers: &[String], app_name: &str, identity: &str) -> bool {
    let identity = identity.to_lowercase();
    matchers
        .iter()
        .filter(|matcher| !matcher.is_empty())
        .any(|matcher| identity.contains(&matcher.to_lowercase()))
        || (matchers.is_empty() && identity.contains(&app_name.to_lowercase()))
}

fn build_dock_ui(app: &Application) {
    progress::ensure_launcher_entry_listener();

    let window = ApplicationWindow::builder()
        .application(app)
        .title(t("dock.window_title"))
        .decorated(false)
        .css_classes(["malus-dock-window"])
        .build();

    window.set_decorated(false);
    DOCK_MAIN_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(window.downgrade());
    });

    // El Dock de una pantalla secundaria tiene su propia ocultación, ampliación y posición:
    // `DockConfig` las carga y guarda por la identidad de su pantalla.
    if let Some(own) = dock_secondary_output() {
        let key = gdk_monitors()
            .into_iter()
            .find(|m| m.connector().as_deref() == Some(own))
            .map(|m| {
                malus_de_common::config::menubar_display_key(
                    m.manufacturer().as_deref(),
                    m.model().as_deref(),
                    m.connector().as_deref(),
                )
            })
            .unwrap_or_else(|| malus_de_common::config::menubar_display_key(None, None, Some(own)));
        malus_de_common::config::set_dock_view_display(key);
    }

    // 1. Cargar configuración persistida desde dock.toml
    let dock_config = Rc::new(RefCell::new(DockConfig::load_or_create_default()));
    let initial_cfg = dock_config.borrow().clone();

    if gtk4_layer_shell::is_supported() {
        info!("Layer Shell soportado. Configurando Dock flotante centrado inferior...");
        window.init_layer_shell();
        if let Some(own) = dock_secondary_output() {
            // Dock de una pantalla secundaria: en la suya (el compositor no lo mueve).
            match gdk_monitors()
                .into_iter()
                .find(|m| m.connector().as_deref() == Some(own))
            {
                Some(mon) => window.set_monitor(&mon),
                None => warn!("No se encontró la pantalla {own} para el Dock secundario"),
            }
        } else if let Some(display) = gtk4::gdk::Display::default() {
            let displays_cfg = malus_de_common::config::DisplaysConfig::load();
            if let Some(primary_mon) = find_primary_gdk_monitor(&display, &displays_cfg) {
                window.set_monitor(&primary_mon);
            }
        }
        window.set_layer(Layer::Top);
        window.set_namespace(if dock_secondary_output().is_some() {
            "malus-dock-secondary"
        } else {
            "malus-dock"
        });
        window.set_anchor(Edge::Bottom, true);
        window.set_margin(Edge::Bottom, initial_cfg.floating_gap as i32);
        window.auto_exclusive_zone_enable();
    } else {
        info!("Layer Shell no detectado; ejecutando Dock en ventana flotante de desarrollo.");
    }

    let dock_root = GtkBox::new(Orientation::Vertical, 0);
    dock_root.add_css_class("dock-root");
    dock_root.set_overflow(gtk4::Overflow::Visible);
    let magnification_headroom = GtkBox::new(Orientation::Horizontal, 0);
    magnification_headroom.set_size_request(-1, dock_headroom_height(&initial_cfg));
    dock_root.append(&magnification_headroom);

    let dock_bar = Overlay::builder()
        .valign(gtk4::Align::End)
        .halign(gtk4::Align::Center)
        .css_classes(["dock-bar-anim"])
        .build();
    dock_bar.set_overflow(gtk4::Overflow::Visible);

    // Fondo del dock: contenedor acrílico + línea de brillo de bordes (en segundo plano absoluto)
    let dock_background = Overlay::new();
    dock_background.set_overflow(gtk4::Overflow::Visible);
    let dock_bg_box = GtkBox::builder()
        .css_classes(["dock-container"])
        .hexpand(true)
        .vexpand(true)
        .build();
    dock_bg_box.set_overflow(gtk4::Overflow::Visible);

    let (init_r_top, init_r_bot) = initial_cfg.dock_corner_radii();
    let dock_corner_radii = Rc::new(Cell::new((init_r_top as f64, init_r_bot as f64)));
    let dock_refraction_enabled = Rc::new(Cell::new(initial_cfg.effective_refraction_enabled()));
    let highlights = DrawingArea::new();
    highlights.add_css_class("dock-glass-fill");
    highlights.set_can_target(false);
    highlights.set_hexpand(true);
    highlights.set_vexpand(true);
    {
        let radii_draw = dock_corner_radii.clone();
        let refract_draw = dock_refraction_enabled.clone();
        highlights.set_draw_func(move |area, context, width, height| {
            draw_dock_edge_highlights(
                context,
                area.color(),
                width,
                height,
                radii_draw.get(),
                DOCK_CURRENT_POSITION.get(),
                refract_draw.get(),
            );
        });
    }
    dock_background.set_child(Some(&dock_bg_box));
    dock_background.add_overlay(&highlights);
    dock_background.set_measure_overlay(&highlights, false);

    dock_bar.set_child(Some(&dock_background));

    // Capa frontal de contenido: contiene apps_box, separator, miniaturas y papelera.
    // Al ser el overlay superior de dock_bar, TODOS los iconos y sus contenedores
    // se dibujan por encima del fondo y de la línea de brillo, garantizando que nunca se corten
    // al hacer el efecto zoom o al saltar en rebote.
    let dock_content = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["dock-items"])
        .spacing(4)
        .build();
    dock_content.set_overflow(gtk4::Overflow::Visible);

    // Contenedor modular de aplicaciones (fijadas y dinámicas en ejecución)
    let apps_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .valign(gtk4::Align::End)
        .build();
    apps_box.set_overflow(gtk4::Overflow::Visible);
    apps_box.set_halign(gtk4::Align::Start);
    apps_box.set_margin_bottom(1);

    dock_content.append(&apps_box);

    // Sección dedicada y animada para aplicaciones recientes / sugeridas
    let recent_apps_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .valign(gtk4::Align::End)
        .halign(gtk4::Align::Start)
        .build();
    recent_apps_box.set_overflow(gtk4::Overflow::Visible);

    let recent_apps_revealer = gtk4::Revealer::new();
    recent_apps_revealer.set_transition_type(recent_revealer_transition_for(initial_cfg.position));
    recent_apps_revealer.set_transition_duration(240);
    recent_apps_revealer.set_reveal_child(false);
    recent_apps_revealer.set_visible(false);
    recent_apps_revealer.set_halign(gtk4::Align::Start);
    recent_apps_revealer.set_valign(gtk4::Align::End);
    recent_apps_revealer.set_child(Some(&recent_apps_box));
    dock_content.append(&recent_apps_revealer);

    let recent_apps_state = Rc::new(RefCell::new(RecentAppsUiState::new()));

    // Sección dedicada para continuidad Graft (ADR 0018, Fase 4): muestra el icono de la app
    // activa en otro equipo de «Mis equipos» con un distintivo en la esquina.
    let graft_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(2)
        .valign(gtk4::Align::End)
        .halign(gtk4::Align::Start)
        .build();
    graft_box.set_overflow(gtk4::Overflow::Visible);

    let graft_revealer = gtk4::Revealer::new();
    graft_revealer.set_widget_name("dock-graft-revealer");
    graft_revealer.set_transition_type(recent_revealer_transition_for(initial_cfg.position));
    graft_revealer.set_transition_duration(220);
    graft_revealer.set_reveal_child(false);
    graft_revealer.set_visible(false);
    graft_revealer.set_halign(gtk4::Align::Start);
    graft_revealer.set_valign(gtk4::Align::End);
    graft_revealer.set_child(Some(&graft_box));
    dock_content.append(&graft_revealer);

    let apps_placeholder = GtkBox::new(Orientation::Horizontal, 0);

    // Separador de cristal translúcido envuelto en un área amplia clicable para abrir
    // el menú contextual del Dock (estilo macOS Tahoe) en cualquier orientación.
    let separator_hit = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["dock-separator-hit"])
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::End)
        .build();
    let separator = Separator::new(Orientation::Vertical);
    separator.add_css_class("dock-separator");
    separator.set_halign(gtk4::Align::Center);
    separator.set_valign(gtk4::Align::Center);
    separator_hit.append(&separator);
    attach_dock_separator_context_menu(&separator_hit, dock_config.clone());
    dock_content.append(&separator_hit);

    // Contenedor de carpetas/pilas ancladas en el Dock (estilo macOS Tahoe Stacks)
    let folders_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .valign(gtk4::Align::End)
        .build();
    folders_box.set_overflow(gtk4::Overflow::Visible);
    folders_box.set_visible(!initial_cfg.folders.is_empty());
    dock_content.append(&folders_box);

    // Contenedor dinámico de miniaturas de ventanas minimizadas (Bloque Derecho)
    let minimized_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .valign(gtk4::Align::End)
        .build();
    minimized_box.set_overflow(gtk4::Overflow::Visible);
    minimized_box.set_visible(false);
    dock_content.append(&minimized_box);

    // Papelera de Reciclaje (Trash) con estado reactivo y menú contextual
    let (trash_widget, trash_img) = create_trash_item(initial_cfg.icon_size as i32);
    dock_content.append(&trash_widget);

    dock_bar.add_overlay(&dock_content);
    dock_bar.set_measure_overlay(&dock_content, true);
    dock_bar.set_clip_overlay(&dock_content, false);

    let edge_sensor = GtkBox::new(Orientation::Horizontal, 0);
    edge_sensor.set_visible(false);

    dock_root.append(&dock_bar);
    dock_root.append(&edge_sensor);

    let dock_hovered = Rc::new(Cell::new(false));
    let dock_edge_active = Rc::new(Cell::new(true));
    let auto_hide_revealed = Rc::new(Cell::new(true));
    let icon_size_animations = Rc::new(RefCell::new(Vec::<IconSizeAnimation>::new()));
    let icon_size_animation_running = Rc::new(Cell::new(false));
    let layout_refs = Rc::new(DockLayoutRefs {
        window: window.clone(),
        dock_root: dock_root.clone(),
        dock_bar: dock_bar.clone(),
        edge_sensor: edge_sensor.clone(),
        magnification_headroom: magnification_headroom.clone(),
        dock_content: dock_content.clone(),
        apps_box: apps_box.clone(),
        recent_apps_revealer: recent_apps_revealer.clone(),
        recent_apps_box: recent_apps_box.clone(),
        graft_revealer: graft_revealer.clone(),
        graft_box: graft_box.clone(),
        separator_hit: separator_hit.clone(),
        separator: separator.clone(),
        folders_box: folders_box.clone(),
        minimized_box: minimized_box.clone(),
        dock_highlights: highlights.clone(),
        trash_widget: trash_widget.clone(),
        dock_corner_radii,
        dock_refraction_enabled,
    });
    apply_dock_layout_config(
        &layout_refs,
        &initial_cfg,
        auto_hide_revealed.get(),
        false,
        false,
    );

    start_graft_offer_listener(
        graft_revealer.clone(),
        graft_box.clone(),
        dock_config.clone(),
        window.clone(),
        dock_root.clone(),
        dock_bar.clone(),
    );

    // Controlador de teclado principal del Dock:
    // 1) Si hay una pila de carpeta abierta (Cuadrícula/Lista/Abanico), le entrega la tecla en vivo.
    // 2) Si el usuario activó el enfoque por teclado del Dock (Ctrl+F3), navega la barra completa.
    {
        let dock_key_ctrl = EventControllerKey::new();
        dock_key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let content_k = dock_content.clone();
        dock_key_ctrl.connect_key_pressed(move |_, key, _, mods| {
            let stack_handler = DOCK_ACTIVE_STACK_KEY_HANDLER.with(|c| c.borrow().clone());
            if let Some(handler) = stack_handler {
                if handler(key, mods) {
                    return glib::Propagation::Stop;
                }
            }
            if !DOCK_KBD_NAV_ACTIVE.get() {
                return glib::Propagation::Proceed;
            }
            let buttons = collect_dock_bar_buttons(&content_k);
            if buttons.is_empty() {
                exit_dock_keyboard_navigation(true);
                return glib::Propagation::Stop;
            }
            let cur_idx = DOCK_KBD_FOCUSED_BUTTON.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|w| w.upgrade())
                    .and_then(|cur| buttons.iter().position(|b| *b == cur))
            });
            let pos = DOCK_CURRENT_POSITION.get();
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let is_horizontal = pos == DockPosition::Bottom;

            let move_delta = match key {
                gdk::Key::Left if is_horizontal => Some(-1),
                gdk::Key::Right if is_horizontal => Some(1),
                gdk::Key::Up if !is_horizontal => Some(-1),
                gdk::Key::Down if !is_horizontal => Some(1),
                gdk::Key::Tab if !shift => Some(1),
                gdk::Key::Tab if shift => Some(-1),
                gdk::Key::ISO_Left_Tab => Some(-1),
                _ => None,
            };
            if let Some(delta) = move_delta {
                if let Some(next) = step_linear_index(cur_idx, buttons.len(), delta) {
                    set_dock_kbd_focused_button(&buttons[next]);
                }
                return glib::Propagation::Stop;
            }

            let open_ctx_key = matches!(key, gdk::Key::Menu)
                || (key == gdk::Key::F10 && shift)
                || (key == gdk::Key::Up && pos == DockPosition::Bottom)
                || (key == gdk::Key::Right && pos == DockPosition::Left)
                || (key == gdk::Key::Left && pos == DockPosition::Right);
            if open_ctx_key {
                if let Some(btn) = cur_idx.and_then(|i| buttons.get(i)) {
                    let _ = open_context_menu_for_button(btn);
                }
                return glib::Propagation::Stop;
            }

            match key {
                gdk::Key::Home => {
                    set_dock_kbd_focused_button(&buttons[0]);
                    glib::Propagation::Stop
                }
                gdk::Key::End => {
                    set_dock_kbd_focused_button(&buttons[buttons.len() - 1]);
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => {
                    if let Some(btn) = cur_idx.and_then(|i| buttons.get(i)) {
                        let is_folder = btn.has_css_class("dock-folder-btn");
                        if !is_folder {
                            exit_dock_keyboard_navigation(false);
                        } else {
                            clear_dock_kbd_focus_visual();
                            DOCK_KBD_NAV_ACTIVE.set(false);
                        }
                        btn.emit_clicked();
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    exit_dock_keyboard_navigation(true);
                    glib::Propagation::Stop
                }
                _ => {
                    // Salto rápido por teclado (type-ahead): escribir iniciales salta al icono
                    if !mods.intersects(
                        gdk::ModifierType::CONTROL_MASK
                            | gdk::ModifierType::ALT_MASK
                            | gdk::ModifierType::SUPER_MASK,
                    ) {
                        if let Some(ch) = key.to_unicode() {
                            if !ch.is_control() && !ch.is_whitespace() {
                                let query = DOCK_KBD_TYPEAHEAD.with(|cell| {
                                    let mut buf = cell.borrow_mut();
                                    let expired = buf
                                        .1
                                        .is_none_or(|t| t.elapsed() > Duration::from_millis(750));
                                    if expired {
                                        buf.0.clear();
                                    }
                                    buf.0.push(ch);
                                    buf.1 = Some(Instant::now());
                                    buf.0.clone()
                                });
                                let labels_owned: Vec<String> = buttons
                                    .iter()
                                    .map(lookup_dock_button_label)
                                    .collect();
                                let label_refs: Vec<&str> =
                                    labels_owned.iter().map(String::as_str).collect();
                                let start_after = if query.chars().count() == 1 {
                                    cur_idx
                                } else {
                                    None
                                };
                                if let Some(found) =
                                    find_typeahead_index(&label_refs, &query, start_after)
                                {
                                    set_dock_kbd_focused_button(&buttons[found]);
                                    return glib::Propagation::Stop;
                                }
                            }
                        }
                    }
                    glib::Propagation::Proceed
                }
            }
        });
        window.add_controller(dock_key_ctrl);
    }

    // Ventana modal Overlay del Selector Visual de Aplicaciones (⌘Tab App Switcher HUD)
    let switcher_window = Window::builder()
        .title(t("dock.switcher_title"))
        .css_classes(["malus-switcher-window"])
        .build();

    if gtk4_layer_shell::is_supported() {
        switcher_window.init_layer_shell();
        switcher_window.set_layer(Layer::Overlay);
        switcher_window.set_namespace("malus-app-switcher");
        switcher_window.set_keyboard_mode(gtk4_layer_shell::KeyboardMode::None);
        switcher_window.set_exclusive_zone(0);
    } else {
        switcher_window.set_decorated(false);
    }

    let switcher_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["switcher-container"])
        .spacing(8)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::Center)
        .build();

    let win_dismiss_click = GestureClick::new();
    win_dismiss_click.connect_released(|_, _, _, _| {
        let _ = send_ipc_message(&IpcMessage::HideAppSwitcher);
    });
    switcher_box.set_visible(false);
    let switcher_background = DrawingArea::new();
    switcher_background.add_css_class("switcher-container-background");
    switcher_background.set_can_target(false);
    switcher_background.set_draw_func(|area, context, width, height| {
        draw_switcher_squircle(
            area,
            context,
            width as f64,
            height as f64,
            32.0,
            false,
            true,
        );
    });
    let switcher_surface = Overlay::new();
    switcher_surface.add_css_class("switcher-surface");
    switcher_surface.set_child(Some(&switcher_background));
    switcher_surface.add_overlay(&switcher_box);
    switcher_surface.set_measure_overlay(&switcher_box, true);
    switcher_window.set_child(Some(&switcher_surface));

    // Canales y estado compartido
    let running_cache = Rc::new(RefCell::new(Vec::<String>::new()));
    let active_app_cache = Rc::new(RefCell::new(Vec::<String>::new()));
    let minimized_cache: Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>> =
        Rc::new(RefCell::new(Vec::new()));
    let dock_indicators: Rc<RefCell<Vec<(Vec<String>, Label)>>> = Rc::new(RefCell::new(Vec::new()));

    // Canal de actualización del layout de aplicaciones del Dock
    let (refresh_tx, refresh_rx) = async_channel::unbounded::<bool>();
    let r_tx = refresh_tx.clone();
    let on_refresh: Rc<dyn Fn()> = Rc::new(move || {
        let _ = r_tx.send_blocking(true);
    });
    let running_tx = refresh_tx.clone();
    let on_running_refresh: Rc<dyn Fn()> = Rc::new(move || {
        let _ = running_tx.send_blocking(false);
    });

    // Render inicial de aplicaciones y carpetas desde dock.toml
    render_dock_apps(
        &apps_box,
        &recent_apps_revealer,
        &recent_apps_box,
        &recent_apps_state,
        &window,
        &dock_root,
        &dock_bar,
        &dock_config,
        &running_cache,
        &active_app_cache,
        &minimized_cache,
        &dock_indicators,
        &on_refresh,
        true,
        false,
    );
    folders::render_dock_folders(&folders_box, &dock_config, &on_refresh);
    sync_dock_apps_placeholder(&apps_box, &apps_placeholder);
    let placeholder_width_animation = Rc::new(RefCell::new(DockPlaceholderWidthAnimation {
        current_width: apps_placeholder.width_request().max(0) as f64,
        target_width: apps_placeholder.width_request().max(0) as f64,
    }));
    let placeholder_width_animation_running = Rc::new(Cell::new(false));

    let dock_content_theme = dock_content.clone();
    let dock_root_theme = dock_root.clone();
    let win_theme = window.clone();
    adw::StyleManager::default().connect_dark_notify(move |_| {
        queue_dock_icon_backgrounds(dock_content_theme.upcast_ref());
        dock_root_theme.queue_draw();
        win_theme.queue_draw();
    });

    // Loop de refresco reactivo de las aplicaciones
    let apps_box_rf = apps_box.clone();
    let folders_box_rf = folders_box.clone();
    let recent_rev_rf = recent_apps_revealer.clone();
    let recent_box_rf = recent_apps_box.clone();
    let recent_state_rf = recent_apps_state.clone();
    let dock_cfg_rf = dock_config.clone();
    let run_cache_rf = running_cache.clone();
    let active_app_rf = active_app_cache.clone();
    let minimized_rf = minimized_cache.clone();
    let indicators_rf = dock_indicators.clone();
    let on_rf_loop = on_refresh.clone();
    let dock_bar_resize = dock_bar.clone();
    let apps_placeholder_resize = apps_placeholder.clone();
    let dock_root_resize = dock_root.clone();
    let win_resize = window.clone();
    let placeholder_animation_rf = placeholder_width_animation.clone();
    let placeholder_animation_running_rf = placeholder_width_animation_running.clone();

    let drop_placeholder: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));
    let drop_placeholder_ipc = drop_placeholder.clone();
    let drop_placeholder_rf = drop_placeholder.clone();
    let folder_drop_placeholder: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));
    let folder_drop_placeholder_rf = folder_drop_placeholder.clone();

    attach_dock_drop_target(
        &window,
        &dock_root,
        &dock_bar,
        &apps_box,
        &recent_apps_revealer,
        &recent_apps_box,
        &folders_box,
        &trash_widget,
        &trash_img,
        &dock_config,
        &drop_placeholder,
        &folder_drop_placeholder,
        &on_refresh,
    );

    glib::spawn_future_local(async move {
        while let Ok(refresh_pinned) = refresh_rx.recv().await {
            *drop_placeholder_rf.borrow_mut() = None;
            *folder_drop_placeholder_rf.borrow_mut() = None;
            render_dock_apps(
                &apps_box_rf,
                &recent_rev_rf,
                &recent_box_rf,
                &recent_state_rf,
                &win_resize,
                &dock_root_resize,
                &dock_bar_resize,
                &dock_cfg_rf,
                &run_cache_rf,
                &active_app_rf,
                &minimized_rf,
                &indicators_rf,
                &on_rf_loop,
                refresh_pinned,
                true,
            );
            if refresh_pinned {
                folders::render_dock_folders(&folders_box_rf, &dock_cfg_rf, &on_rf_loop);
            }
            start_dock_placeholder_width_animation(
                &placeholder_animation_rf,
                &placeholder_animation_running_rf,
                &win_resize,
                &dock_root_resize,
                &dock_bar_resize,
                &apps_box_rf,
                &apps_placeholder_resize,
            );
            queue_dock_resize(&win_resize, &dock_root_resize, &dock_bar_resize);
            if dock_cfg_rf.borrow().minimize_to_app_icon {
                let ind_guard = indicators_rf.borrow();
                for win_info in minimized_rf.borrow().iter() {
                    if let Some(app_widget) = find_app_icon_widget_for_window(
                        &ind_guard,
                        &win_info.app_id,
                        &win_info.title,
                    ) {
                        register_minimized_dock_slot(&app_widget, &win_resize, win_info.window_id);
                    }
                }
            }
        }
    });

    // Monitoreo reactivo de cambios en dock.toml en disco (GFileMonitor)
    let config_path = DockConfig::config_path();
    let gfile = gio::File::for_path(&config_path);
    let min_map: Rc<RefCell<HashMap<u64, gtk4::Widget>>> = Rc::new(RefCell::new(HashMap::new()));
    let min_paths: Rc<RefCell<HashMap<u64, Option<String>>>> =
        Rc::new(RefCell::new(HashMap::new()));
    if let Ok(monitor) = gfile.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
        let cfg_clone = dock_config.clone();
        let on_rf_mon = on_refresh.clone();
        let on_running_mon = on_running_refresh.clone();
        let layout_mon = layout_refs.clone();
        let auto_hide_mon = auto_hide_revealed.clone();
        let hovered_mon = dock_hovered.clone();
        let edge_mon = dock_edge_active.clone();
        let indicators_mon = dock_indicators.clone();
        let running_mon = running_cache.clone();
        let min_cache_mon = minimized_cache.clone();
        let min_map_mon = min_map.clone();
        let min_paths_mon = min_paths.clone();
        let min_box_mon = minimized_box.clone();
        let win_mon = window.clone();
        let root_mon = dock_root.clone();
        let bar_mon = dock_bar.clone();
        let anims_mon = icon_size_animations.clone();
        monitor.connect_changed(move |_, _, _, event_type| {
            if event_type == gio::FileMonitorEvent::ChangesDoneHint
                || event_type == gio::FileMonitorEvent::Created
            {
                let new_cfg = DockConfig::load_or_create_default();
                let old_cfg = cfg_clone.borrow().clone();
                if new_cfg == old_cfg {
                    return;
                }
                info!("🔄 dock.toml modificado externamente en disco. Recargando...");
                let bg_opacity_changed =
                    (old_cfg.background_opacity - new_cfg.background_opacity).abs() > f32::EPSILON;
                if bg_opacity_changed {
                    apply_dock_background_opacity(new_cfg.clamped_background_opacity());
                }
                let base_size = new_cfg.icon_size as i32;
                let rebuild_pinned_needed = old_cfg.apps != new_cfg.apps
                    || old_cfg.folders != new_cfg.folders
                    || old_cfg.indicator_style != new_cfg.indicator_style;
                let recent_changed = old_cfg.show_recent_apps != new_cfg.show_recent_apps;
                if !new_cfg.auto_hide {
                    auto_hide_mon.set(true);
                } else {
                    auto_hide_mon.set(hovered_mon.get() || edge_mon.get());
                }
                let min_to_icon = new_cfg.minimize_to_app_icon;
                let animate_ah = old_cfg.position == new_cfg.position
                    && old_cfg.auto_hide != new_cfg.auto_hide;
                apply_dock_layout_config(
                    &layout_mon,
                    &new_cfg,
                    auto_hide_mon.get(),
                    !min_cache_mon.borrow().is_empty(),
                    animate_ah,
                );
                if old_cfg.position != new_cfg.position {
                    anims_mon.borrow_mut().clear();
                }
                sync_dock_indicators(
                    &indicators_mon,
                    &running_mon.borrow(),
                    new_cfg.show_indicators,
                );
                *cfg_clone.borrow_mut() = new_cfg;
                if rebuild_pinned_needed {
                    on_rf_mon();
                } else if recent_changed {
                    on_running_mon();
                } else {
                    apply_dock_icons_size_in_place(
                        &layout_mon,
                        base_size,
                        &anims_mon,
                        hovered_mon.get(),
                    );
                }
                sync_minimized_windows_ui(
                    &min_cache_mon.borrow(),
                    min_to_icon,
                    base_size,
                    &min_box_mon,
                    &min_map_mon,
                    &min_paths_mon,
                    &indicators_mon,
                    &win_mon,
                    &root_mon,
                    &bar_mon,
                );
            }
        });
    }

    // Magnificación Analítica macOS (Efecto zoom suave con curva gaussiana estable sobre todo el Dock)
    let leave_gen = Rc::new(Cell::new(0u64));

    let reset_zoom_if_unhovered: Rc<dyn Fn()> = {
        let hovered_chk = dock_hovered.clone();
        let edge_chk = dock_edge_active.clone();
        let auto_hide_chk = auto_hide_revealed.clone();
        let cfg_chk = dock_config.clone();
        let layout_chk = layout_refs.clone();
        let min_cache_chk = minimized_cache.clone();
        let dock_content_chk = dock_content.clone();
        let anims_chk = icon_size_animations.clone();
        let anim_run_chk = icon_size_animation_running.clone();
        let win_chk = window.clone();
        let root_chk = dock_root.clone();
        let bar_chk = dock_bar.clone();
        let apps_chk = apps_box.clone();
        let ph_chk = apps_placeholder.clone();
        Rc::new(move || {
            let hovered_chk = hovered_chk.clone();
            let edge_chk = edge_chk.clone();
            let auto_hide_chk = auto_hide_chk.clone();
            let cfg_chk = cfg_chk.clone();
            let layout_chk = layout_chk.clone();
            let min_cache_chk = min_cache_chk.clone();
            let dock_content_chk = dock_content_chk.clone();
            let anims_chk = anims_chk.clone();
            let anim_run_chk = anim_run_chk.clone();
            let win_chk = win_chk.clone();
            let root_chk = root_chk.clone();
            let bar_chk = bar_chk.clone();
            let apps_chk = apps_chk.clone();
            let ph_chk = ph_chk.clone();
            glib::timeout_add_local_once(Duration::from_millis(90), move || {
                if hovered_chk.get()
                    || DOCK_CONTEXT_MENU_OPEN.get()
                    || DOCK_KBD_NAV_ACTIVE.get()
                {
                    return;
                }
                hide_active_hover_tooltip();
                let base_size = cfg_chk.borrow().icon_size as i32;
                let mut animations = anims_chk.borrow_mut();
                for animation in animations.iter_mut() {
                    animation.target_size = base_size as f64;
                    animation.base_size = base_size;
                }
                drop(animations);
                start_icon_size_animation(
                    &anims_chk,
                    &anim_run_chk,
                    &win_chk,
                    &root_chk,
                    &bar_chk,
                    &apps_chk,
                    &ph_chk,
                );
                schedule_auto_hide_check(
                    260,
                    hovered_chk,
                    edge_chk,
                    auto_hide_chk,
                    cfg_chk,
                    layout_chk,
                    min_cache_chk,
                    dock_content_chk,
                );
            });
        })
    };
    DOCK_MENU_CLOSED_RESET_CALLBACK.with(|cell| {
        *cell.borrow_mut() = Some(reset_zoom_if_unhovered.clone());
    });

    let update_dock_pointer_hover: Rc<dyn Fn(f64, f64)> = {
        let hovered_ptr = dock_hovered.clone();
        let leave_gen_ptr = leave_gen.clone();
        let auto_hide_ptr = auto_hide_revealed.clone();
        let layout_ptr = layout_refs.clone();
        let cfg_ptr = dock_config.clone();
        let apps_box_ptr = apps_box.clone();
        let recent_rev_ptr = recent_apps_revealer.clone();
        let recent_box_ptr = recent_apps_box.clone();
        let graft_rev_ptr = graft_revealer.clone();
        let graft_box_ptr = graft_box.clone();
        let folders_box_ptr = folders_box.clone();
        let min_box_ptr = minimized_box.clone();
        let trash_widget_ptr = trash_widget.clone();
        let dock_bar_ptr = dock_bar.clone();
        let apps_placeholder_ptr = apps_placeholder.clone();
        let dock_root_ptr = dock_root.clone();
        let window_ptr = window.clone();
        let anims_ptr = icon_size_animations.clone();
        let anim_run_ptr = icon_size_animation_running.clone();
        Rc::new(move |x: f64, y: f64| {
            hovered_ptr.set(true);
            leave_gen_ptr.set(leave_gen_ptr.get().wrapping_add(1));

            let cfg = cfg_ptr.borrow();
            if cfg.auto_hide && !auto_hide_ptr.get() {
                auto_hide_ptr.set(true);
                set_dock_auto_hide_visibility(&layout_ptr, &cfg, true);
            }
            if DOCK_CONTEXT_MENU_OPEN.get() {
                return;
            }

            let pos = cfg.position;
            let is_horizontal = pos == DockPosition::Bottom;

            // Actualizar tooltip del nombre desde el nivel del Dock (cubre huecos y mitad superior con zoom)
            if let Some(hovered_btn) = find_dock_button_at_point(
                &dock_root_ptr,
                &apps_box_ptr,
                &recent_rev_ptr,
                &recent_box_ptr,
                &folders_box_ptr,
                &trash_widget_ptr,
                x,
                y,
                pos,
                4.0,
            ) {
                show_hover_tooltip_for_button(&hovered_btn);
            } else {
                hide_active_hover_tooltip();
            }

            if !cfg.magnification_enabled {
                return;
            }

            let Some(bar_origin) =
                dock_bar_ptr.compute_point(&dock_root_ptr, &gtk4::graphene::Point::zero())
            else {
                return;
            };
            let bar_len = if is_horizontal {
                f64::from(dock_bar_ptr.width())
            } else {
                f64::from(dock_bar_ptr.height())
            };
            if bar_len <= 1.0 {
                return;
            }
            let bar_start = if is_horizontal {
                f64::from(bar_origin.x())
            } else {
                f64::from(bar_origin.y())
            };
            let bar_mid = bar_start + bar_len * 0.5;
            let pointer_axis = if is_horizontal { x } else { y };

            let base_size = cfg.icon_size as f64;
            let max_size = cfg.magnification_max_size as f64;
            let max_scale_diff = (max_size - base_size).max(0.0);
            let max_zoom_dist = (base_size * 2.5).max(120.0);
            let edge_pad = (base_size * 0.308).round().clamp(10.0, 32.0);
            let item_step = base_size + 6.0;
            let sep_step = 10.0;

            // Construir posiciones base inmutables (sin retroalimentación por el cambio de ancho durante la animación)
            let mut cursor_pos = edge_pad;
            let mut items: Vec<(gtk4::Widget, f64)> = Vec::new();

            let mut child = apps_box_ptr.first_child();
            while let Some(c) = child {
                if c.is::<Separator>() {
                    cursor_pos += sep_step;
                } else {
                    let center = cursor_pos + base_size * 0.5;
                    items.push((c.clone(), center));
                    cursor_pos += item_step;
                }
                child = c.next_sibling();
            }

            if recent_rev_ptr.is_visible() && recent_rev_ptr.reveals_child() {
                let mut recent_child = recent_box_ptr.first_child();
                while let Some(c) = recent_child {
                    if c.is::<Separator>() {
                        cursor_pos += sep_step;
                    } else {
                        let is_closing = c
                            .clone()
                            .downcast::<gtk4::Revealer>()
                            .is_ok_and(|r| !r.reveals_child());
                        if !is_closing {
                            let center = cursor_pos + base_size * 0.5;
                            items.push((c.clone(), center));
                            cursor_pos += item_step;
                        }
                    }
                    recent_child = c.next_sibling();
                }
            }

            if graft_rev_ptr.is_visible() && graft_rev_ptr.reveals_child() {
                let mut graft_child = graft_box_ptr.first_child();
                while let Some(c) = graft_child {
                    if c.is::<Separator>() {
                        cursor_pos += sep_step;
                    } else {
                        let center = cursor_pos + base_size * 0.5;
                        items.push((c.clone(), center));
                        cursor_pos += item_step;
                    }
                    graft_child = c.next_sibling();
                }
            }

            // Separador principal entre apps y carpetas/miniaturas/papelera
            cursor_pos += sep_step;

            if folders_box_ptr.is_visible() {
                let mut folder_child = folders_box_ptr.first_child();
                while let Some(c) = folder_child {
                    let center = cursor_pos + base_size * 0.5;
                    items.push((c.clone(), center));
                    cursor_pos += item_step;
                    folder_child = c.next_sibling();
                }
            }

            if min_box_ptr.is_visible() {
                let mut min_child = min_box_ptr.first_child();
                while let Some(c) = min_child {
                    let is_closing = c.opacity() <= 0.01
                        || c.clone()
                            .downcast::<gtk4::Revealer>()
                            .is_ok_and(|r| !r.reveals_child());
                    if !is_closing {
                        let center = cursor_pos + base_size * 0.5;
                        items.push((c.clone(), center));
                        cursor_pos += item_step;
                    }
                    min_child = c.next_sibling();
                }
            }

            // Papelera
            let trash_center = cursor_pos + base_size * 0.5;
            items.push((trash_widget_ptr.clone().upcast(), trash_center));
            cursor_pos += base_size + edge_pad;

            let unmag_total = cursor_pos.max(1.0);
            let pointer_unmag =
                unmag_total * 0.5 + (pointer_axis - bar_mid) * (unmag_total / bar_len);

            let mut targets: Vec<(gtk4::Widget, f64, i32)> = Vec::with_capacity(items.len());
            for (widget, center) in items {
                let dist = (pointer_unmag - center).abs();
                let factor = if dist < max_zoom_dist {
                    let norm = dist / max_zoom_dist;
                    (-norm * norm * 2.0).exp()
                } else {
                    0.0
                };
                let target_size = base_size + factor * max_scale_diff;
                targets.push((widget, target_size, base_size as i32));
            }

            update_icon_size_animation_targets(&anims_ptr, targets);
            start_icon_size_animation(
                &anims_ptr,
                &anim_run_ptr,
                &window_ptr,
                &dock_root_ptr,
                &dock_bar_ptr,
                &apps_box_ptr,
                &apps_placeholder_ptr,
            );
        })
    };

    let motion_controller = EventControllerMotion::new();
    let ptr_enter = update_dock_pointer_hover.clone();
    motion_controller.connect_enter(move |_, x, y| {
        ptr_enter(x, y);
    });
    let ptr_motion = update_dock_pointer_hover.clone();
    motion_controller.connect_motion(move |_, x, y| {
        ptr_motion(x, y);
    });

    let cfg_leave = dock_config.clone();
    let apps_box_leave = apps_box.clone();
    let apps_placeholder_leave = apps_placeholder.clone();
    let icon_size_animations_leave = icon_size_animations.clone();
    let icon_size_animation_running_leave = icon_size_animation_running.clone();
    let window_leave = window.clone();
    let dock_root_leave = dock_root.clone();
    let dock_bar_leave = dock_bar.clone();
    let hovered_leave = dock_hovered.clone();
    let edge_leave = dock_edge_active.clone();
    let auto_hide_leave = auto_hide_revealed.clone();
    let cfg_leave_ah = dock_config.clone();
    let layout_leave = layout_refs.clone();
    let min_cache_leave = minimized_cache.clone();
    let dock_content_leave = dock_content.clone();
    let leave_gen_leave = leave_gen.clone();
    motion_controller.connect_leave(move |_| {
        hovered_leave.set(false);
        if DOCK_CONTEXT_MENU_OPEN.get() || DOCK_KBD_NAV_ACTIVE.get() {
            // Mantener el zoom congelado mientras el menú contextual o la navegación por teclado esté abierta.
            return;
        }
        let expected_gen = leave_gen_leave.get().wrapping_add(1);
        leave_gen_leave.set(expected_gen);
        let hovered_chk = hovered_leave.clone();
        let gen_chk = leave_gen_leave.clone();
        let cfg_l = cfg_leave.clone();
        let anims_l = icon_size_animations_leave.clone();
        let anim_run_l = icon_size_animation_running_leave.clone();
        let win_l = window_leave.clone();
        let root_l = dock_root_leave.clone();
        let bar_l = dock_bar_leave.clone();
        let apps_l = apps_box_leave.clone();
        let ph_l = apps_placeholder_leave.clone();
        let edge_l = edge_leave.clone();
        let ah_l = auto_hide_leave.clone();
        let cfg_ah_l = cfg_leave_ah.clone();
        let layout_l = layout_leave.clone();
        let min_l = min_cache_leave.clone();
        let content_l = dock_content_leave.clone();
        glib::timeout_add_local_once(Duration::from_millis(65), move || {
            if hovered_chk.get()
                || gen_chk.get() != expected_gen
                || DOCK_CONTEXT_MENU_OPEN.get()
                || DOCK_KBD_NAV_ACTIVE.get()
            {
                return;
            }
            hide_active_hover_tooltip();
            let base_size = cfg_l.borrow().icon_size as i32;
            let mut animations = anims_l.borrow_mut();
            for animation in animations.iter_mut() {
                animation.target_size = base_size as f64;
                animation.base_size = base_size;
            }
            drop(animations);
            start_icon_size_animation(
                &anims_l,
                &anim_run_l,
                &win_l,
                &root_l,
                &bar_l,
                &apps_l,
                &ph_l,
            );

            schedule_auto_hide_check(
                260,
                hovered_chk,
                edge_l,
                ah_l,
                cfg_ah_l,
                layout_l,
                min_l,
                content_l,
            );
        });
    });
    dock_root.add_controller(motion_controller);

    // Reenvío de clic izquierdo y derecho desde la zona de headroom (mitad superior de iconos ampliados)
    let dock_click_forward = GestureClick::new();
    dock_click_forward.set_button(0);
    let root_clk = dock_root.clone();
    let apps_clk = apps_box.clone();
    let recent_rev_clk = recent_apps_revealer.clone();
    let recent_box_clk = recent_apps_box.clone();
    let folders_clk = folders_box.clone();
    let trash_clk = trash_widget.clone();
    dock_click_forward.connect_pressed(move |gesture, _, x, y| {
        let button = gesture.current_button();
        if button != 1 && button != 3 {
            return;
        }
        if let Some(picked) = root_clk.pick(x, y, gtk4::PickFlags::DEFAULT) {
            if widget_is_inside_dock_button(&picked) {
                return;
            }
        }
        let pos = DOCK_CURRENT_POSITION.get();
        if let Some(btn) = find_dock_button_at_point(
            &root_clk,
            &apps_clk,
            &recent_rev_clk,
            &recent_box_clk,
            &folders_clk,
            &trash_clk,
            x,
            y,
            pos,
            2.0,
        ) {
            if button == 3 {
                open_context_menu_for_button(&btn);
            } else if button == 1 {
                btn.emit_clicked();
            }
        }
    });
    dock_root.add_controller(dock_click_forward);
    setup_dock_apps_drag_controller(&apps_box, &dock_config, &on_refresh);
    folders::setup_dock_folders_drag_controller(&folders_box, &dock_config, &on_refresh);

    // Escucha de eventos IPC del compositor
    let (tx, rx) = async_channel::unbounded::<IpcMessage>();
    let cache_ipc = running_cache.clone();
    let apps_box_ipc = apps_box.clone();
    let min_box = minimized_box.clone();
    let dock_bar_ref = dock_bar.clone();
    let dock_root_ref = dock_root.clone();
    let win_ref = window.clone();
    let indicators_ipc = dock_indicators.clone();
    let active_app_ipc = active_app_cache.clone();
    let minimized_ipc = minimized_cache.clone();
    let cfg_ipc = dock_config.clone();
    let on_rf_ipc = on_refresh.clone();
    let on_rf_running_ipc = on_running_refresh.clone();
    let refresh_pending_ipc = Rc::new(Cell::new(false));
    let switcher_win_ipc = switcher_window.clone();
    let switcher_surface_ipc = switcher_surface.clone();
    let switcher_bg_ipc = switcher_background.clone();
    let switcher_box_ipc = switcher_box.clone();
    let switcher_cards_ipc: Rc<RefCell<Vec<(DrawingArea, Rc<std::cell::Cell<bool>>)>>> =
        Rc::new(RefCell::new(Vec::new()));
    let switcher_cards_show = switcher_cards_ipc.clone();

    let layout_ipc = layout_refs.clone();
    let auto_hide_ipc = auto_hide_revealed.clone();
    let hovered_ipc = dock_hovered.clone();
    let edge_ipc = dock_edge_active.clone();
    let dock_content_ipc = dock_content.clone();
    let anims_ipc = icon_size_animations.clone();
    glib::spawn_future_local(async move {
        while let Ok(msg) = rx.recv().await {
            match msg {
                IpcMessage::DockAutoHideEdge { active, output } => {
                    // Cada Dock atiende solo el estado de su pantalla.
                    if output.as_deref() != dock_secondary_output() {
                        continue;
                    }
                    edge_ipc.set(active);
                    let cfg = cfg_ipc.borrow();
                    if cfg.auto_hide {
                        if active {
                            if !auto_hide_ipc.get() {
                                auto_hide_ipc.set(true);
                            }
                            set_dock_auto_hide_visibility(&layout_ipc, &cfg, true);
                        } else if auto_hide_ipc.get() && !hovered_ipc.get() {
                            schedule_auto_hide_check(
                                220,
                                hovered_ipc.clone(),
                                edge_ipc.clone(),
                                auto_hide_ipc.clone(),
                                cfg_ipc.clone(),
                                layout_ipc.clone(),
                                minimized_ipc.clone(),
                                dock_content_ipc.clone(),
                            );
                        }
                    }
                }
                IpcMessage::ActiveAppChanged {
                    app_id,
                    title,
                    window_id,
                    ..
                } => {
                    ACTIVE_WINDOW_ID.with(|cell| cell.set(window_id));
                    let mut active_app = active_app_ipc.borrow_mut();
                    active_app.clear();
                    active_app.extend(app_id.into_iter().chain(title));
                    progress::notify_active_app_changed(&active_app);
                }
                IpcMessage::OpenWindowsChanged { windows } => {
                    OPEN_WINDOWS_CACHE.with(|cell| {
                        *cell.borrow_mut() = windows;
                    });
                }
                IpcMessage::RunningAppsChanged { running_apps } => {
                    let prev_apps = cache_ipc.borrow().clone();
                    *cache_ipc.borrow_mut() = running_apps.clone();
                    record_recent_unpinned_apps_from_running(
                        &running_apps,
                        &cfg_ipc.borrow().apps,
                    );

                    // 1. Actualizar indicadores de las apps visibles
                    let show_ind = cfg_ipc.borrow().show_indicators;
                    sync_dock_indicators(&indicators_ipc, &running_apps, show_ind);

                    // 2. Si la lista de aplicaciones ejecutándose cambió, refrescar apps unpinned y recientes
                    if prev_apps != running_apps && !refresh_pending_ipc.replace(true) {
                        let on_refresh = on_rf_running_ipc.clone();
                        let refresh_pending = refresh_pending_ipc.clone();
                        glib::timeout_add_local_once(Duration::from_millis(150), move || {
                            refresh_pending.set(false);
                            on_refresh();
                        });
                    }
                }
                IpcMessage::PinAppToDock {
                    name,
                    icon,
                    command,
                    matchers,
                    insert_at_dock_x,
                } => {
                    info!(
                        "📌 IPC PinAppToDock recibido para: {} (dock_x={:?})",
                        name, insert_at_dock_x
                    );
                    if let Some(placeholder) = drop_placeholder_ipc.borrow_mut().take() {
                        if placeholder.parent().as_ref() == Some(apps_box_ipc.as_ref()) {
                            apps_box_ipc.remove(&placeholder);
                        }
                    }
                    if let Some(folder_path) = folders::extract_branches_folder_path(&command) {
                        let mut cfg = cfg_ipc.borrow_mut();
                        if cfg.pin_folder_at(&folder_path, None) {
                            let _ = cfg.save();
                            drop(cfg);
                            on_rf_ipc();
                        }
                        continue;
                    }
                    let app_cfg = DockAppConfig {
                        name,
                        icon,
                        command,
                        matchers,
                        icon_appearance: DockIconAppearance::Auto,
                    };
                    let mut cfg = cfg_ipc.borrow_mut();
                    let target_idx = insert_at_dock_x.and_then(|dock_x| {
                        win_ref
                            .compute_point(
                                &apps_box_ipc,
                                &gtk4::graphene::Point::new(dock_x as f32, 0.0),
                            )
                            .map(|pt| {
                                let coord = if apps_box_ipc.orientation() == Orientation::Horizontal
                                {
                                    pt.x() as f64
                                } else {
                                    pt.y() as f64
                                };
                                compute_pinned_insert_index(
                                    &apps_box_ipc,
                                    None,
                                    cfg.apps.len(),
                                    coord,
                                )
                            })
                    });
                    if cfg.pin_app_at(app_cfg, target_idx) {
                        let _ = cfg.save();
                        drop(cfg);
                        on_rf_ipc();
                    }
                }
                IpcMessage::PreviewDockDropGap { .. } if dock_secondary_output().is_some() => {}
                IpcMessage::PreviewDockDropGap { dock_x } => {
                    let local_x = dock_x.and_then(|x| {
                        win_ref
                            .compute_point(
                                &apps_box_ipc,
                                &gtk4::graphene::Point::new(x as f32, 0.0),
                            )
                            .map(|p| p.x() as f64)
                    });
                    if dock_x.is_some() {
                        update_dock_drop_placeholder(
                            &apps_box_ipc,
                            &drop_placeholder_ipc,
                            &cfg_ipc,
                            local_x,
                        );
                    } else {
                        clear_dock_drop_placeholder(&apps_box_ipc, &drop_placeholder_ipc);
                    }
                }
                IpcMessage::DismissDockFolderPopup => {
                    folders::close_open_folder_stack_animated();
                    if DOCK_KBD_NAV_ACTIVE.get() {
                        exit_dock_keyboard_navigation(false);
                    }
                }
                IpcMessage::FocusDock if dock_secondary_output().is_some() => {}
                IpcMessage::FocusDock => {
                    let cfg = cfg_ipc.borrow();
                    if cfg.auto_hide {
                        auto_hide_ipc.set(true);
                        set_dock_auto_hide_visibility(&layout_ipc, &cfg, true);
                    }
                    drop(cfg);
                    enter_dock_keyboard_navigation(&dock_content_ipc);
                }
                IpcMessage::UnpinAppFromDock { name } => {
                    info!("📌 IPC UnpinAppFromDock recibido para: {}", name);
                    let mut cfg = cfg_ipc.borrow_mut();
                    let removed_app = cfg.unpin_app(&name);
                    let removed_folder = cfg.unpin_folder(&name);
                    if removed_app || removed_folder {
                        let _ = cfg.save();
                        drop(cfg);
                        on_rf_ipc();
                    }
                }
                IpcMessage::ReloadDockConfig => {
                    info!("🔄 IPC ReloadDockConfig recibido");
                    let new_cfg = DockConfig::load_or_create_default();
                    let old_cfg = cfg_ipc.borrow().clone();
                    apply_dock_background_opacity(new_cfg.clamped_background_opacity());
                    let only_visual_effect_changed = {
                        let mut cmp_old = old_cfg.clone();
                        cmp_old.background_opacity = new_cfg.background_opacity;
                        cmp_old.blur_enabled = new_cfg.blur_enabled;
                        cmp_old.refraction_enabled = new_cfg.refraction_enabled;
                        cmp_old.refraction_intensity = new_cfg.refraction_intensity;
                        cmp_old.corner_radius_top = new_cfg.corner_radius_top;
                        cmp_old.corner_radius_bottom = new_cfg.corner_radius_bottom;
                        cmp_old == new_cfg
                    };
                    if only_visual_effect_changed {
                        let (r_top, r_bot) = new_cfg.dock_corner_radii();
                        layout_ipc
                            .dock_corner_radii
                            .set((r_top as f64, r_bot as f64));
                        layout_ipc
                            .dock_refraction_enabled
                            .set(new_cfg.effective_refraction_enabled());
                        apply_dock_scale_css(&new_cfg);
                        *cfg_ipc.borrow_mut() = new_cfg;
                        layout_ipc.dock_highlights.queue_draw();
                        dock_bar_ref.queue_draw();
                        dock_root_ref.queue_draw();
                        win_ref.queue_draw();
                        continue;
                    }
                    let base_size = new_cfg.icon_size as i32;
                    let rebuild_pinned_needed = old_cfg.apps != new_cfg.apps
                        || old_cfg.folders != new_cfg.folders
                        || old_cfg.indicator_style != new_cfg.indicator_style;
                    let recent_changed = old_cfg.show_recent_apps != new_cfg.show_recent_apps;
                    if !new_cfg.auto_hide {
                        auto_hide_ipc.set(true);
                    } else {
                        auto_hide_ipc.set(hovered_ipc.get() || edge_ipc.get());
                    }
                    let has_min = !minimized_ipc.borrow().is_empty();
                    let position_changed = old_cfg.position != new_cfg.position;
                    let animate_ah = !position_changed && old_cfg.auto_hide != new_cfg.auto_hide;
                    let new_pos = new_cfg.position;
                    let min_to_icon = new_cfg.minimize_to_app_icon;
                    apply_dock_layout_config(
                        &layout_ipc,
                        &new_cfg,
                        auto_hide_ipc.get(),
                        has_min,
                        animate_ah,
                    );
                    if position_changed {
                        anims_ipc.borrow_mut().clear();
                    }
                    sync_dock_indicators(
                        &indicators_ipc,
                        &cache_ipc.borrow(),
                        new_cfg.show_indicators,
                    );
                    *cfg_ipc.borrow_mut() = new_cfg;
                    for widget in min_map.borrow().values() {
                        update_icon_size_recursive(widget, base_size, base_size, new_pos);
                    }
                    if rebuild_pinned_needed {
                        update_icon_size_recursive(
                            layout_ipc.trash_widget.upcast_ref(),
                            base_size,
                            base_size,
                            new_pos,
                        );
                        queue_dock_resize(&win_ref, &dock_root_ref, &dock_bar_ref);
                        on_rf_ipc();
                    } else if recent_changed || position_changed {
                        apply_dock_icons_size_in_place(
                            &layout_ipc,
                            base_size,
                            &anims_ipc,
                            hovered_ipc.get(),
                        );
                        on_rf_running_ipc();
                    } else {
                        apply_dock_icons_size_in_place(
                            &layout_ipc,
                            base_size,
                            &anims_ipc,
                            hovered_ipc.get(),
                        );
                    }
                    sync_minimized_windows_ui(
                        &minimized_ipc.borrow(),
                        min_to_icon,
                        base_size,
                        &min_box,
                        &min_map,
                        &min_paths,
                        &indicators_ipc,
                        &win_ref,
                        &dock_root_ref,
                        &dock_bar_ref,
                    );
                }
                IpcMessage::MinimizedWindowsChanged { windows } => {
                    // Solo las ventanas minimizadas que van a este Dock (el de su pantalla).
                    let windows: Vec<MinimizedWindowInfo> = windows
                        .into_iter()
                        .filter(|w| w.dock_output.as_deref() == dock_secondary_output())
                        .collect();
                    *minimized_ipc.borrow_mut() = windows.clone();
                    let cfg_now = cfg_ipc.borrow();
                    let min_to_icon = cfg_now.minimize_to_app_icon;
                    let base_size = cfg_now.icon_size as i32;
                    drop(cfg_now);
                    sync_minimized_windows_ui(
                        &windows,
                        min_to_icon,
                        base_size,
                        &min_box,
                        &min_map,
                        &min_paths,
                        &indicators_ipc,
                        &win_ref,
                        &dock_root_ref,
                        &dock_bar_ref,
                    );
                }
                // El selector de apps (⌘Tab) es del Dock principal.
                IpcMessage::ShowAppSwitcher { .. }
                | IpcMessage::UpdateAppSwitcher { .. }
                | IpcMessage::HideAppSwitcher
                    if dock_secondary_output().is_some() => {}
                IpcMessage::ShowAppSwitcher {
                    items,
                    selected_index,
                } => {
                    while let Some(c) = switcher_box_ipc.first_child() {
                        switcher_box_ipc.remove(&c);
                    }
                    switcher_cards_show.borrow_mut().clear();
                    for (i, item) in items.iter().enumerate() {
                        let content = GtkBox::builder()
                            .orientation(Orientation::Vertical)
                            .spacing(6)
                            .margin_top(18)
                            .margin_bottom(18)
                            .margin_start(20)
                            .margin_end(20)
                            .halign(gtk4::Align::Center)
                            .valign(gtk4::Align::Center)
                            .build();
                        let selected = Rc::new(std::cell::Cell::new(i == selected_index));
                        let card_background = DrawingArea::new();
                        card_background.add_css_class("switcher-card-background");
                        card_background.set_can_target(false);
                        let selected_for_draw = selected.clone();
                        card_background.set_draw_func(move |area, context, width, height| {
                            draw_switcher_squircle(
                                area,
                                context,
                                width as f64,
                                height as f64,
                                22.0,
                                selected_for_draw.get(),
                                false,
                            );
                        });
                        let card = Overlay::new();
                        card.add_css_class("switcher-card");
                        if selected.get() {
                            card.add_css_class("selected");
                        }
                        card.set_child(Some(&card_background));
                        card.add_overlay(&content);
                        card.set_measure_overlay(&content, true);

                        let icon_name = item
                            .icon_name
                            .as_deref()
                            .unwrap_or("application-x-executable");
                        let icon = Image::builder()
                            .icon_name(icon_name)
                            .pixel_size(64)
                            .halign(gtk4::Align::Center)
                            .build();
                        content.append(&icon);

                        let title_label = Label::builder()
                            .label(&item.title)
                            .css_classes(["switcher-title"])
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .max_width_chars(14)
                            .halign(gtk4::Align::Center)
                            .build();
                        content.append(&title_label);

                        // Conmutar a la ventana al hacer clic sobre su tarjeta
                        let target_wid = item.window_id;
                        let card_click = GestureClick::new();
                        card_click.connect_released(move |_, _, _, _| {
                            let _ = send_ipc_message(&IpcMessage::SwitchToWindow {
                                window_id: target_wid,
                            });
                        });
                        card.add_controller(card_click);

                        switcher_box_ipc.append(&card);
                        switcher_cards_show
                            .borrow_mut()
                            .push((card_background, selected));
                    }
                    switcher_box_ipc.set_visible(true);
                    resize_switcher_window(
                        &switcher_win_ipc,
                        &switcher_surface_ipc,
                        &switcher_box_ipc,
                        &switcher_bg_ipc,
                    );
                    if !switcher_win_ipc.is_visible() {
                        switcher_win_ipc.set_visible(true);
                    }
                    switcher_win_ipc.present();
                }
                IpcMessage::UpdateAppSwitcher { selected_index } => {
                    for (index, (background, selected)) in
                        switcher_cards_show.borrow().iter().enumerate()
                    {
                        selected.set(index == selected_index);
                        background.queue_draw();
                    }
                    let mut idx = 0;
                    let mut child = switcher_box_ipc.first_child();
                    while let Some(c) = child {
                        if idx == selected_index {
                            c.add_css_class("selected");
                        } else {
                            c.remove_css_class("selected");
                        }
                        idx += 1;
                        child = c.next_sibling();
                    }
                }
                IpcMessage::HideAppSwitcher => {
                    switcher_box_ipc.set_visible(false);
                    switcher_cards_show.borrow_mut().clear();
                    while let Some(c) = switcher_box_ipc.first_child() {
                        switcher_box_ipc.remove(&c);
                    }
                    // No llamar set_visible(false) sobre una LayerSurface de gtk4-layer-shell:
                    // GTK4 envía wl_surface.attach(nil)+commit() tras destruir zwlr_layer_surface_v1,
                    // y Smithay 0.7.0 dispara Error::InvalidSize cerrando todo el cliente (Dock + Switcher).
                    switcher_win_ipc.set_default_size(1, 1);
                    switcher_win_ipc.queue_resize();
                    switcher_bg_ipc.queue_draw();
                }
                IpcMessage::ThemeChanged { is_dark, .. } => {
                    info!("🎨 [Dock] IPC ThemeChanged recibido: is_dark={}", is_dark);
                    adw::StyleManager::default().set_color_scheme(if is_dark {
                        adw::ColorScheme::ForceDark
                    } else {
                        adw::ColorScheme::ForceLight
                    });
                    apply_dock_background_opacity(cfg_ipc.borrow().clamped_background_opacity());
                    queue_dock_icon_backgrounds(apps_box_ipc.upcast_ref());
                    dock_root_ref.queue_draw();
                    win_ref.queue_draw();
                }
                IpcMessage::AccentColorChanged { index } => {
                    info!("🎨 [Dock] IPC AccentColorChanged recibido: index={}", index);
                    malus_de_common::config::invalidate_appearance_settings_cache();
                    apply_dock_accent_color(index);
                    queue_dock_icon_backgrounds(apps_box_ipc.upcast_ref());
                    dock_root_ref.queue_draw();
                    win_ref.queue_draw();
                }
                IpcMessage::LiquidGlassOpacityChanged { opacity } => {
                    info!(
                        "✨ [Dock] IPC LiquidGlassOpacityChanged recibido: opacity={:.2} (fondo del Dock independiente)",
                        opacity
                    );
                    switcher_bg_ipc.queue_draw();
                    dock_root_ref.queue_draw();
                    win_ref.queue_draw();
                }
                IpcMessage::ReloadDisplaysConfig => {
                    info!("🖥 [Dock] IPC ReloadDisplaysConfig recibido — reajustando dock y miniaturas");
                    // La pantalla principal puede haber cambiado.
                    schedule_secondary_docks_sync();
                    queue_dock_resize(&win_ref, &dock_root_ref, &dock_bar_ref);
                    queue_dock_icon_backgrounds(apps_box_ipc.upcast_ref());
                    dock_root_ref.queue_draw();
                    win_ref.queue_draw();
                    let cards: Vec<(u64, gtk4::Widget)> = min_map
                        .borrow()
                        .iter()
                        .map(|(id, widget)| (*id, widget.clone()))
                        .collect();
                    let dock_window_weak = win_ref.downgrade();
                    for delay in [60, 180] {
                        let cards = cards.clone();
                        let dock_window_weak = dock_window_weak.clone();
                        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                            if let Some(dock_window) = dock_window_weak.upgrade() {
                                for (window_id, card) in cards {
                                    register_minimized_dock_slot(&card, &dock_window, window_id);
                                }
                            }
                        });
                    }
                }
                IpcMessage::LanguageChanged { language } => {
                    if DOCK_RESTARTING_FOR_LANG.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        continue;
                    }
                    info!(
                        "🌐 [Dock] IPC LanguageChanged recibido: language={} — animando transición y recargando Dock",
                        language
                    );
                    malus_de_common::i18n::reload_from_disk();
                    let is_secondary = dock_secondary_output().is_some();
                    let start_opacity = win_ref.opacity();
                    if start_opacity <= 0.05 {
                        if is_secondary {
                            glib::idle_add_local_once(|| {
                                malus_de_common::i18n::exec_restart_self();
                            });
                        }
                    } else {
                        let out_class = match DOCK_CURRENT_POSITION.get() {
                            DockPosition::Bottom => "dock-lang-out-bottom",
                            DockPosition::Left => "dock-lang-out-left",
                            DockPosition::Right => "dock-lang-out-right",
                        };
                        dock_bar_ref.add_css_class(out_class);
                        let win_fade = win_ref.clone();
                        let root_fade = dock_root_ref.clone();
                        let started = Instant::now();
                        let duration_ms = 180.0_f64;
                        glib::timeout_add_local(Duration::from_millis(16), move || {
                            let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms)
                                .clamp(0.0, 1.0);
                            let eased = t * t * t;
                            win_fade.set_opacity((start_opacity * (1.0 - eased)).clamp(0.0, 1.0));
                            root_fade.queue_draw();
                            win_fade.queue_draw();
                            if t >= 1.0 {
                                if is_secondary {
                                    malus_de_common::i18n::exec_restart_self();
                                }
                                return glib::ControlFlow::Break;
                            }
                            glib::ControlFlow::Continue
                        });
                    }
                }
                _ => {}
            }
        }
    });

    // Hilo lector del socket IPC del compositor
    std::thread::spawn(move || {
        loop {
            if let Ok(stream) = connect_ipc_socket() {
                let reader = std::io::BufReader::new(stream);
                for line in std::io::BufRead::lines(reader) {
                    if let Ok(line) = line {
                        if let Ok(msg) = serde_json::from_str::<IpcMessage>(&line) {
                            let _ = tx.send_blocking(msg);
                        }
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    });

    // Monitor reactivo de papelera (GVFS monitor en vez de polling cada 3 s en hilo GTK)
    let trash_img_ref = trash_img;
    let last_trash_full: Rc<Cell<Option<bool>>> = Rc::new(Cell::new(None));
    let sync_trash_icon: Rc<dyn Fn()> = {
        let img = trash_img_ref.clone();
        let last = last_trash_full.clone();
        Rc::new(move || {
            let is_full = check_trash_full();
            if last.get() != Some(is_full) {
                last.set(Some(is_full));
                img.set_icon_name(Some(if is_full {
                    "user-trash-full"
                } else {
                    "user-trash"
                }));
            }
        })
    };
    sync_trash_icon();
    let trash_file = gtk4::gio::File::for_uri("trash:///");
    match trash_file.monitor_directory(
        gtk4::gio::FileMonitorFlags::NONE,
        gtk4::gio::Cancellable::NONE,
    ) {
        Ok(monitor) => {
            let sync_cb = sync_trash_icon.clone();
            monitor.connect_changed(move |_, _, _, _| {
                sync_cb();
            });
            // Mantener vivo el monitor durante toda la vida de la app
            std::mem::forget(monitor);
        }
        Err(_) => {
            let sync_fallback = sync_trash_icon.clone();
            glib::timeout_add_local(std::time::Duration::from_secs(15), move || {
                sync_fallback();
                glib::ControlFlow::Continue
            });
        }
    }

    if let Some(display) = gtk4::gdk::Display::default() {
        let win_mon = window.clone();
        let dock_root_mon = dock_root.clone();
        let dock_bar_mon = dock_bar.clone();
        display.monitors().connect_items_changed(move |_, _, _, _| {
            queue_dock_resize(&win_mon, &dock_root_mon, &dock_bar_mon);
            dock_root_mon.queue_draw();
            win_mon.queue_draw();
        });
    }

    let entering_from_lang = malus_de_common::i18n::consume_language_transition_flag();
    let should_animate_lang_enter =
        entering_from_lang && (!initial_cfg.auto_hide || auto_hide_revealed.get());
    let in_class = match initial_cfg.position {
        DockPosition::Bottom => "dock-lang-in-bottom",
        DockPosition::Left => "dock-lang-in-left",
        DockPosition::Right => "dock-lang-in-right",
    };
    if should_animate_lang_enter {
        dock_bar.add_css_class(in_class);
        window.set_opacity(0.0);
    }

    window.set_child(Some(&dock_root));
    DOCK_REPAINT_TARGETS.with(|cell| {
        use glib::object::ObjectExt;
        *cell.borrow_mut() = Some((
            apps_box.downgrade(),
            dock_root.downgrade(),
            window.downgrade(),
        ));
    });
    let ah_map = auto_hide_revealed.clone();
    let cfg_map = dock_config.clone();
    window.connect_map(move |win| {
        if cfg_map.borrow().auto_hide && !ah_map.get() {
            update_dock_surface_input_region(win, false, 1, 1);
        }
    });
    window.present();
    if should_animate_lang_enter {
        let win_enter = window.clone();
        let root_enter = dock_root.clone();
        let bar_enter = dock_bar.clone();
        glib::timeout_add_local_once(Duration::from_millis(24), move || {
            bar_enter.remove_css_class(in_class);
            let started = Instant::now();
            let duration_ms = 250.0_f64;
            glib::timeout_add_local(Duration::from_millis(16), move || {
                let t = (started.elapsed().as_secs_f64() * 1000.0 / duration_ms).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - t).powi(3);
                win_enter.set_opacity(eased);
                root_enter.queue_draw();
                win_enter.queue_draw();
                if t >= 1.0 {
                    win_enter.set_opacity(1.0);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        });
    }
    if initial_cfg.auto_hide && !auto_hide_revealed.get() {
        update_dock_surface_input_region(&window, false, 1, 1);
    }
}

fn find_primary_gdk_monitor(
    display: &gtk4::gdk::Display,
    cfg: &malus_de_common::config::DisplaysConfig,
) -> Option<gtk4::gdk::Monitor> {
    let monitors = display.monitors();
    let monitor_list: Vec<gtk4::gdk::Monitor> = (0..monitors.n_items())
        .filter_map(|i| monitors.item(i))
        .filter_map(|m| m.downcast::<gtk4::gdk::Monitor>().ok())
        .collect();
    if let Some(primary_cfg) = cfg.primary_output() {
        if let Some(matched) = monitor_list.iter().find(|monitor| {
            let geo = monitor.geometry();
            primary_cfg.matches_monitor_identity(
                monitor.connector().as_deref(),
                monitor.model().as_deref(),
                monitor.description().as_deref(),
                geo.x(),
                geo.y(),
            )
        }) {
            return Some(matched.clone());
        }
    }
    monitor_list.into_iter().next()
}

/// Cierra con animación el hueco de soltar del Dock (al sacar el icono arrastrado): los iconos
/// vecinos vuelven a juntarse con suavidad.
fn clear_dock_drop_placeholder(apps_box: &GtkBox, drop_placeholder: &Rc<RefCell<Option<GtkBox>>>) {
    if let Some(gap) = drop_placeholder.borrow_mut().take() {
        if gap.parent().as_ref() == Some(apps_box.as_ref()) {
            close_drop_gap(&gap);
        }
    }
}

/// Quita el hueco de soltar sin animación: al soltar, el icono nuevo ocupa su sitio.
fn remove_dock_drop_placeholder_now(
    apps_box: &GtkBox,
    drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
) {
    if let Some(gap) = drop_placeholder.borrow_mut().take() {
        cancel_drop_gap_animation(gap.upcast_ref());
        if gap.parent().as_ref() == Some(apps_box.as_ref()) {
            apps_box.remove(&gap);
        }
    }
}

fn update_dock_drop_placeholder(
    apps_box: &GtkBox,
    drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
    dock_config: &Rc<RefCell<DockConfig>>,
    local_x: Option<f64>,
) {
    let cfg = dock_config.borrow();
    let total_pinned = cfg.apps.len();
    let icon_size = cfg.icon_size as i32;
    drop(cfg);
    update_drop_gap_at(apps_box, drop_placeholder, total_pinned, icon_size, local_x);
}

/// Abre (o mueve) el hueco de soltar en la posición `local_coord` de `container`. Al cambiar de
/// posición, el hueco anterior se cierra mientras el nuevo se abre, de modo que los iconos se
/// deslizan como en el Dock de macOS en lugar de saltar.
fn update_drop_gap_at(
    container: &GtkBox,
    drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
    total_items: usize,
    icon_size: i32,
    local_coord: Option<f64>,
) {
    let mut guard = drop_placeholder.borrow_mut();
    let target_idx = local_coord
        .map(|coord| {
            compute_pinned_insert_index(
                container,
                guard.as_ref().map(|w| w.upcast_ref::<gtk4::Widget>()),
                total_items,
                coord,
            )
        })
        .unwrap_or(total_items);

    if let Some(gap) = guard.as_ref() {
        let in_place = gap.parent().as_ref() == Some(container.upcast_ref())
            && drop_gap_index(container, gap.upcast_ref()) == Some(target_idx);
        if in_place {
            return;
        }
        if gap.parent().as_ref() == Some(container.upcast_ref()) {
            close_drop_gap(gap);
        }
    }
    let gap = create_drop_placeholder(container.orientation());
    insert_or_reorder_box_child(container, gap.upcast_ref(), target_idx);
    animate_drop_gap(gap.upcast_ref(), drop_gap_slot_size(icon_size), None);
    *guard = Some(gap);
}

fn extract_dropped_desktop_apps(file_list: &gdk::FileList) -> Vec<DockAppConfig> {
    file_list
        .files()
        .into_iter()
        .filter_map(|file| file.path())
        .filter_map(|path| malus_de_ui::desktop_trust::desktop_file_to_dock_app(&path))
        .collect()
}

fn drop_has_desktop_file(target: &gtk4::DropTarget) -> Option<bool> {
    let value = target.value()?;
    let file_list = value.get::<gdk::FileList>().ok()?;
    let has_desktop = file_list.files().into_iter().any(|f| {
        f.path()
            .map(|p| {
                p.extension().and_then(|e| e.to_str()) == Some("desktop")
                    && malus_de_ui::desktop_trust::desktop_entry_trust(&p)
                        != malus_de_common::apps::DesktopTrust::Untrusted
            })
            .unwrap_or(false)
    });
    Some(has_desktop)
}

fn pin_desktop_apps_at(
    cfg: &mut DockConfig,
    apps: Vec<DockAppConfig>,
    mut insert_idx: usize,
) -> bool {
    let mut changed = false;
    for app in apps {
        if cfg.pin_app_at(app, Some(insert_idx)) {
            changed = true;
        }
        insert_idx = insert_idx.saturating_add(1).min(cfg.apps.len());
    }
    changed
}

fn is_trashable_path(path: &Path) -> bool {
    if path.as_os_str().is_empty() || path == Path::new("/") {
        return false;
    }
    if std::env::var_os("HOME").is_some_and(|home| path == Path::new(&home)) {
        return false;
    }
    let path_str = path.to_string_lossy();
    if path_str.contains("/.local/share/Trash") {
        return false;
    }
    path.symlink_metadata().is_ok()
}

fn extract_trashable_paths(file_list: &gdk::FileList) -> Vec<PathBuf> {
    file_list
        .files()
        .into_iter()
        .filter_map(|file| file.path())
        .filter(|path| is_trashable_path(path))
        .collect()
}

fn drop_has_trashable_file(target: &gtk4::DropTarget) -> Option<bool> {
    let value = target.value()?;
    let file_list = value.get::<gdk::FileList>().ok()?;
    Some(!extract_trashable_paths(&file_list).is_empty())
}

fn is_point_over_trash(dock_root: &GtkBox, trash_widget: &GtkBox, x: f64, y: f64) -> bool {
    let Some(bounds) = trash_widget.compute_bounds(dock_root) else {
        return false;
    };
    let bx = f64::from(bounds.x());
    let by = f64::from(bounds.y());
    let bw = f64::from(bounds.width());
    let bh = f64::from(bounds.height());
    x >= bx - 6.0 && x <= bx + bw + 6.0 && y >= by - 12.0 && y <= by + bh + 12.0
}

fn trash_dropped_paths(paths: &[PathBuf]) -> usize {
    let mut trashed = 0usize;
    for path in paths {
        let file = gio::File::for_path(path);
        match file.trash(gio::Cancellable::NONE) {
            Ok(()) => {
                trashed += 1;
            }
            Err(err) => {
                warn!("🗑️ Error al enviar {:?} a la papelera: {}", path, err);
            }
        }
    }
    trashed
}

fn update_dock_folder_drop_placeholder(
    folders_box: &GtkBox,
    drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
    dock_config: &Rc<RefCell<DockConfig>>,
    local_coord: Option<f64>,
) {
    let cfg = dock_config.borrow();
    let total_folders = cfg.folders.len();
    let icon_size = cfg.icon_size as i32;
    drop(cfg);
    update_drop_gap_at(folders_box, drop_placeholder, total_folders, icon_size, local_coord);
}

#[allow(clippy::too_many_arguments)]
fn attach_dock_drop_target(
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    apps_box: &GtkBox,
    recent_apps_revealer: &gtk4::Revealer,
    recent_apps_box: &GtkBox,
    folders_box: &GtkBox,
    trash_widget: &GtkBox,
    trash_img: &Image,
    dock_config: &Rc<RefCell<DockConfig>>,
    drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
    folder_drop_placeholder: &Rc<RefCell<Option<GtkBox>>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    let drop_target = gtk4::DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::COPY | gdk::DragAction::MOVE,
    );
    drop_target.set_propagation_phase(gtk4::PropagationPhase::Capture);
    drop_target.set_preload(true);
    let hovered_drop_btn: Rc<RefCell<Option<glib::WeakRef<Button>>>> =
        Rc::new(RefCell::new(None));

    let update_hover = {
        let window = window.clone();
        let dock_root = dock_root.clone();
        let dock_bar = dock_bar.clone();
        let apps_box = apps_box.clone();
        let recent_apps_revealer = recent_apps_revealer.clone();
        let recent_apps_box = recent_apps_box.clone();
        let folders_box = folders_box.clone();
        let trash_widget = trash_widget.clone();
        let dock_config = dock_config.clone();
        let drop_placeholder = drop_placeholder.clone();
        let folder_drop_placeholder = folder_drop_placeholder.clone();
        let hovered_drop_btn = hovered_drop_btn.clone();
        move |target: &gtk4::DropTarget, x: f64, y: f64| -> gdk::DragAction {
            if is_point_over_trash(&dock_root, &trash_widget, x, y) {
                set_hovered_drop_button(&hovered_drop_btn, None);
                clear_dock_drop_placeholder(&apps_box, &drop_placeholder);
                clear_dock_drop_placeholder(&folders_box, &folder_drop_placeholder);
                folders_box.set_visible(!dock_config.borrow().folders.is_empty());
                queue_dock_resize(&window, &dock_root, &dock_bar);
                if drop_has_trashable_file(target) == Some(false) {
                    trash_widget.remove_css_class("dock-trash-drop-hover");
                    return gdk::DragAction::empty();
                }
                trash_widget.add_css_class("dock-trash-drop-hover");
                return preferred_move_or_copy_action(target);
            }

            trash_widget.remove_css_class("dock-trash-drop-hover");

            if let Some(btn) = find_dock_button_at_point(
                &dock_root,
                &apps_box,
                &recent_apps_revealer,
                &recent_apps_box,
                &folders_box,
                &trash_widget,
                x,
                y,
                DOCK_CURRENT_POSITION.get(),
                0.0,
            ) {
                if let Some(target_kind) = lookup_dock_button_drop_target(&btn) {
                    match target_kind {
                        DockButtonDropTarget::App(_) => {
                            if drop_is_all_desktop_files(target) != Some(true) {
                                clear_dock_drop_placeholder(&apps_box, &drop_placeholder);
                                clear_dock_drop_placeholder(&folders_box, &folder_drop_placeholder);
                                folders_box.set_visible(!dock_config.borrow().folders.is_empty());
                                set_hovered_drop_button(&hovered_drop_btn, Some(&btn));
                                queue_dock_resize(&window, &dock_root, &dock_bar);
                                return preferred_copy_or_move_action(target);
                            }
                        }
                        DockButtonDropTarget::Folder { .. } => {
                            clear_dock_drop_placeholder(&apps_box, &drop_placeholder);
                            clear_dock_drop_placeholder(&folders_box, &folder_drop_placeholder);
                            folders_box.set_visible(!dock_config.borrow().folders.is_empty());
                            set_hovered_drop_button(&hovered_drop_btn, Some(&btn));
                            queue_dock_resize(&window, &dock_root, &dock_bar);
                            return preferred_move_or_copy_action(target);
                        }
                    }
                }
            }

            set_hovered_drop_button(&hovered_drop_btn, None);

            let has_desktop = drop_has_desktop_file(target);
            let has_folder = folders::drop_has_folder(target);

            // Carpetas arrastradas al Dock (cuando no son archivos .desktop)
            if has_desktop != Some(true) && has_folder == Some(true) {
                clear_dock_drop_placeholder(&apps_box, &drop_placeholder);
                folders_box.set_visible(true);
                let local_coord = dock_root
                    .compute_point(
                        &folders_box,
                        &gtk4::graphene::Point::new(x as f32, y as f32),
                    )
                    .map(|p| {
                        if folders_box.orientation() == Orientation::Horizontal {
                            p.x() as f64
                        } else {
                            p.y() as f64
                        }
                    });
                update_dock_folder_drop_placeholder(
                    &folders_box,
                    &folder_drop_placeholder,
                    &dock_config,
                    local_coord,
                );
                queue_dock_resize(&window, &dock_root, &dock_bar);
                return preferred_copy_or_move_action(target);
            }

            clear_dock_drop_placeholder(&folders_box, &folder_drop_placeholder);
            folders_box.set_visible(!dock_config.borrow().folders.is_empty());

            if has_desktop == Some(true) {
                let local_x = dock_root
                    .compute_point(&apps_box, &gtk4::graphene::Point::new(x as f32, y as f32))
                    .map(|p| p.x() as f64);
                update_dock_drop_placeholder(&apps_box, &drop_placeholder, &dock_config, local_x);
                queue_dock_resize(&window, &dock_root, &dock_bar);
                return preferred_copy_or_move_action(target);
            }

            clear_dock_drop_placeholder(&apps_box, &drop_placeholder);
            queue_dock_resize(&window, &dock_root, &dock_bar);
            if has_desktop.is_none() {
                // Preload aún en curso: aceptar sin mostrar placeholder prematuro ni rechazar.
                preferred_copy_or_move_action(target)
            } else {
                gdk::DragAction::empty()
            }
        }
    };

    let enter_hover = update_hover.clone();
    drop_target.connect_enter(move |target, x, y| {
        info!("📥 [Dock DnD] Enter sobre el Dock en ({:.1}, {:.1})", x, y);
        enter_hover(target, x, y)
    });

    let motion_hover = update_hover;
    drop_target.connect_motion(move |target, x, y| motion_hover(target, x, y));

    let window_leave = window.clone();
    let dock_root_leave = dock_root.clone();
    let dock_bar_leave = dock_bar.clone();
    let apps_box_leave = apps_box.clone();
    let folders_box_leave = folders_box.clone();
    let trash_widget_leave = trash_widget.clone();
    let cfg_leave = dock_config.clone();
    let placeholder_leave = drop_placeholder.clone();
    let folder_placeholder_leave = folder_drop_placeholder.clone();
    let hovered_drop_btn_leave = hovered_drop_btn.clone();
    drop_target.connect_leave(move |_| {
        set_hovered_drop_button(&hovered_drop_btn_leave, None);
        trash_widget_leave.remove_css_class("dock-trash-drop-hover");
        clear_dock_drop_placeholder(&apps_box_leave, &placeholder_leave);
        clear_dock_drop_placeholder(&folders_box_leave, &folder_placeholder_leave);
        folders_box_leave.set_visible(!cfg_leave.borrow().folders.is_empty());
        queue_dock_resize(&window_leave, &dock_root_leave, &dock_bar_leave);
    });

    let dock_root_drop = dock_root.clone();
    let apps_box_drop = apps_box.clone();
    let recent_rev_drop = recent_apps_revealer.clone();
    let recent_box_drop = recent_apps_box.clone();
    let folders_box_drop = folders_box.clone();
    let trash_widget_drop = trash_widget.clone();
    let trash_img_drop = trash_img.clone();
    let cfg_drop = dock_config.clone();
    let placeholder_drop = drop_placeholder.clone();
    let folder_placeholder_drop = folder_drop_placeholder.clone();
    let on_refresh_drop = on_refresh.clone();
    let hovered_drop_btn_drop = hovered_drop_btn;
    drop_target.connect_drop(move |target, value, x, y| {
        set_hovered_drop_button(&hovered_drop_btn_drop, None);
        trash_widget_drop.remove_css_class("dock-trash-drop-hover");
        remove_dock_drop_placeholder_now(&apps_box_drop, &placeholder_drop);
        remove_dock_drop_placeholder_now(&folders_box_drop, &folder_placeholder_drop);
        let Ok(file_list) = value.get::<gdk::FileList>() else {
            folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
            return false;
        };

        if is_point_over_trash(&dock_root_drop, &trash_widget_drop, x, y) {
            folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
            let paths = extract_trashable_paths(&file_list);
            if paths.is_empty() {
                return false;
            }
            let trashed = trash_dropped_paths(&paths);
            if trashed > 0 {
                trash_img_drop.set_icon_name(Some(if check_trash_full() {
                    "user-trash-full"
                } else {
                    "user-trash"
                }));
                info!("🗑️ [Dock DnD] Enviados {} elementos a la papelera", trashed);
                return true;
            }
            return false;
        }

        if let Some(btn) = find_dock_button_at_point(
            &dock_root_drop,
            &apps_box_drop,
            &recent_rev_drop,
            &recent_box_drop,
            &folders_box_drop,
            &trash_widget_drop,
            x,
            y,
            DOCK_CURRENT_POSITION.get(),
            0.0,
        ) {
            if let Some(target_kind) = lookup_dock_button_drop_target(&btn) {
                let paths: Vec<PathBuf> = file_list
                    .files()
                    .into_iter()
                    .filter_map(|f| f.path())
                    .collect();
                match target_kind {
                    DockButtonDropTarget::App(app_cfg) => {
                        if should_app_icon_accept_dropped_paths(&paths) {
                            folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
                            return open_files_with_dock_app(&app_cfg, &paths);
                        }
                    }
                    DockButtonDropTarget::Folder {
                        dest_dir,
                        on_transferred,
                    } => {
                        folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
                        if paths.is_empty() {
                            return false;
                        }
                        let copy_only = target
                            .current_drop()
                            .is_some_and(|d| d.actions() == gdk::DragAction::COPY);
                        let moved = folders::transfer_dropped_paths_into_folder(
                            &paths,
                            &dest_dir,
                            copy_only,
                        );
                        if moved > 0 {
                            info!(
                                "📂 {} elemento(s) {} en carpeta del Dock: {}",
                                moved,
                                if copy_only { "copiados" } else { "movidos" },
                                dest_dir.display()
                            );
                            on_transferred();
                            return true;
                        }
                        return false;
                    }
                }
            }
        }

        let apps = extract_dropped_desktop_apps(&file_list);
        if apps.is_empty() {
            let dropped_folders = folders::extract_dropped_folders(&file_list);
            if !dropped_folders.is_empty() {
                info!(
                    "📁 [Dock DnD] Drop de {} carpetas recibido en ({:.1}, {:.1})",
                    dropped_folders.len(),
                    x,
                    y
                );
                let mut cfg = cfg_drop.borrow_mut();
                let mut target_idx = dock_root_drop
                    .compute_point(
                        &folders_box_drop,
                        &gtk4::graphene::Point::new(x as f32, y as f32),
                    )
                    .map(|pt| {
                        let coord = if folders_box_drop.orientation() == Orientation::Horizontal {
                            pt.x() as f64
                        } else {
                            pt.y() as f64
                        };
                        compute_pinned_insert_index(
                            &folders_box_drop,
                            None,
                            cfg.folders.len(),
                            coord,
                        )
                    })
                    .unwrap_or(cfg.folders.len());
                let mut changed = false;
                for dir in dropped_folders {
                    if cfg.pin_folder_at(&dir, Some(target_idx)) {
                        changed = true;
                        target_idx = target_idx.saturating_add(1).min(cfg.folders.len());
                    }
                }
                if changed {
                    let _ = cfg.save();
                    drop(cfg);
                    on_refresh_drop();
                } else {
                    folders_box_drop.set_visible(!cfg.folders.is_empty());
                }
                return true;
            }
            folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
            return false;
        }

        folders_box_drop.set_visible(!cfg_drop.borrow().folders.is_empty());
        info!(
            "📥 [Dock DnD] Drop recibido en ({:.1}, {:.1}) con {} apps .desktop",
            x,
            y,
            apps.len()
        );

        let mut cfg = cfg_drop.borrow_mut();
        let target_idx = dock_root_drop
            .compute_point(
                &apps_box_drop,
                &gtk4::graphene::Point::new(x as f32, y as f32),
            )
            .map(|pt| {
                let coord = if apps_box_drop.orientation() == Orientation::Horizontal {
                    pt.x() as f64
                } else {
                    pt.y() as f64
                };
                compute_pinned_insert_index(&apps_box_drop, None, cfg.apps.len(), coord)
            })
            .unwrap_or(cfg.apps.len());

        if pin_desktop_apps_at(&mut cfg, apps, target_idx) {
            let _ = cfg.save();
            drop(cfg);
            on_refresh_drop();
        }
        true
    });

    dock_root.add_controller(drop_target);
}

struct DockItemDragState {
    widget: gtk4::Widget,
    app_name: String,
    icon_name: String,
    current_idx: usize,
    total_pinned: usize,
    start_x: f64,
    start_y: f64,
    active: bool,
    will_remove: bool,
    order_changed: bool,
    /// El icono está fuera del Dock: oculto y con su ranura cerrada.
    collapsed: bool,
    /// Hueco que se abre al volver a entrar; al terminar, el icono vuelve a ocupar su sitio.
    reentry_gap: Option<GtkBox>,
}

fn is_drop_gap(widget: &gtk4::Widget) -> bool {
    widget.has_css_class(DROP_GAP_CLASS)
}

/// Clase CSS de los huecos de soltar del Dock.
const DROP_GAP_CLASS: &str = "dock-drop-placeholder";
/// Clase de un hueco que se está cerrando: ya no cuenta como posición del Dock.
const DROP_GAP_CLOSING_CLASS: &str = "dock-drop-gap-closing";
/// Duración de la apertura y el cierre del hueco de soltar.
const DROP_GAP_ANIM_MS: f64 = 220.0;

thread_local! {
    /// Animación en curso de cada hueco de soltar, para cancelarla si cambia de destino.
    static DROP_GAP_ANIMS: RefCell<Vec<(glib::WeakRef<gtk4::Widget>, gtk4::TickCallbackId)>> =
        const { RefCell::new(Vec::new()) };
}

/// Hueco vacío donde caerá el icono arrastrado, como en el Dock de macOS: no dibuja nada, sólo
/// aparta los iconos vecinos. Empieza cerrado; `animate_drop_gap` lo abre.
fn create_drop_placeholder(orientation: Orientation) -> GtkBox {
    let gap = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes([DROP_GAP_CLASS])
        .can_target(false)
        .build();
    if orientation == Orientation::Horizontal {
        gap.set_size_request(0, -1);
    } else {
        gap.set_size_request(-1, 0);
    }
    gap
}

/// Ancho (o alto, con el Dock vertical) del hueco: el de la ranura de un icono del Dock.
fn drop_gap_slot_size(icon_size: i32) -> i32 {
    icon_size + 12
}

fn is_closing_drop_gap(widget: &gtk4::Widget) -> bool {
    widget.has_css_class(DROP_GAP_CLOSING_CLASS)
}

/// Posición de `gap` entre los hijos de `container` que cuentan (sin huecos que se cierran).
fn drop_gap_index(container: &GtkBox, gap: &gtk4::Widget) -> Option<usize> {
    let mut idx = 0usize;
    let mut child = container.first_child();
    while let Some(c) = child {
        if c == *gap {
            return Some(idx);
        }
        if !is_closing_drop_gap(&c) {
            idx += 1;
        }
        child = c.next_sibling();
    }
    None
}

fn cancel_drop_gap_animation(widget: &gtk4::Widget) {
    DROP_GAP_ANIMS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|(w, _)| w.upgrade().is_some());
        if let Some(pos) = list.iter().position(|(w, _)| w.upgrade().as_ref() == Some(widget)) {
            let (_, id) = list.remove(pos);
            id.remove();
        }
    });
}

/// Cierra `gap` con animación y lo quita de su contenedor al terminar.
fn close_drop_gap(gap: &GtkBox) {
    gap.add_css_class(DROP_GAP_CLOSING_CLASS);
    let gap_done = gap.clone();
    animate_drop_gap(
        gap.upcast_ref(),
        0,
        Some(Box::new(move || {
            if let Some(parent) = gap_done.parent().and_downcast::<GtkBox>() {
                parent.remove(&gap_done);
            }
        })),
    );
}

/// Anima el tamaño del hueco `gap` en el eje del Dock hasta `to` px, con aceleración de salida
/// suave, y llama a `on_done` al acabar. Sustituye cualquier animación previa del mismo hueco.
fn animate_drop_gap(gap: &gtk4::Widget, to: i32, on_done: Option<Box<dyn FnOnce()>>) {
    cancel_drop_gap_animation(gap);
    let horizontal = gap
        .parent()
        .and_downcast::<GtkBox>()
        .is_none_or(|p| p.orientation() == Orientation::Horizontal);
    let current = {
        let (w, h) = gap.size_request();
        if horizontal { w } else { h }
    }
    .max(0);
    let set = move |g: &gtk4::Widget, v: i32| {
        if horizontal {
            g.set_size_request(v, -1);
        } else {
            g.set_size_request(-1, v);
        }
    };
    // Un hueco recién insertado aún no está mapeado; basta con que lo esté su contenedor para
    // que el reloj de fotogramas lo anime desde el siguiente fotograma.
    let can_animate = gap.parent().is_some_and(|p| p.is_mapped());
    if current == to || !can_animate {
        set(gap, to);
        if let Some(done) = on_done {
            done();
        }
        return;
    }
    let from = f64::from(current);
    let target = f64::from(to);
    let start: Cell<Option<i64>> = Cell::new(None);
    let on_done = RefCell::new(on_done);
    let id = gap.add_tick_callback(move |g, clock| {
        let now = clock.frame_time();
        let t0 = *start.get().get_or_insert(now);
        start.set(Some(t0));
        let t = ((now - t0) as f64 / 1000.0 / DROP_GAP_ANIM_MS).clamp(0.0, 1.0);
        // Aceleración de salida (cúbica): arranca rápido y se posa con suavidad.
        let eased = 1.0 - (1.0 - t).powi(3);
        set(g, (from + (target - from) * eased).round() as i32);
        if t >= 1.0 {
            DROP_GAP_ANIMS.with(|cell| {
                cell.borrow_mut().retain(|(w, _)| w.upgrade().is_some_and(|w| w != *g));
            });
            if let Some(done) = on_done.borrow_mut().take() {
                done();
            }
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
    DROP_GAP_ANIMS.with(|cell| cell.borrow_mut().push((gap.downgrade(), id)));
}

fn compute_pinned_insert_index(
    apps_box: &GtkBox,
    ignore_child: Option<&gtk4::Widget>,
    total_pinned: usize,
    local_coord: f64,
) -> usize {
    let is_horizontal = apps_box.orientation() == Orientation::Horizontal;
    let mut child = apps_box.first_child();
    let mut idx = 0usize;
    while let Some(c) = child {
        if ignore_child.is_some_and(|ignored| c == *ignored) || is_closing_drop_gap(&c) {
            child = c.next_sibling();
            continue;
        }
        if idx >= total_pinned {
            break;
        }
        if let Some(bounds) = c.compute_bounds(apps_box) {
            let center = if is_horizontal {
                bounds.x() as f64 + (bounds.width() as f64) * 0.5
            } else {
                bounds.y() as f64 + (bounds.height() as f64) * 0.5
            };
            if local_coord < center {
                return idx;
            }
        }
        idx += 1;
        child = c.next_sibling();
    }
    total_pinned
}

fn insert_or_reorder_box_child(apps_box: &GtkBox, widget: &gtk4::Widget, target_idx: usize) {
    if widget.parent().as_ref() == Some(apps_box.as_ref()) {
        reorder_box_child_to_index(apps_box, widget, target_idx);
    } else {
        let mut others = Vec::new();
        let mut child = apps_box.first_child();
        while let Some(c) = child {
            let next = c.next_sibling();
            if !is_closing_drop_gap(&c) {
                others.push(c);
            }
            child = next;
        }

        if target_idx == 0 {
            apps_box.insert_child_after(widget, None::<&gtk4::Widget>);
        } else if let Some(prev) = others.get(target_idx - 1) {
            apps_box.insert_child_after(widget, Some(prev));
        } else {
            apps_box.append(widget);
        }
    }
}

fn reorder_box_child_to_index(apps_box: &GtkBox, widget: &gtk4::Widget, target_idx: usize) {
    let mut others = Vec::new();
    let mut child = apps_box.first_child();
    while let Some(c) = child {
        let next = c.next_sibling();
        if c != *widget && !is_closing_drop_gap(&c) {
            others.push(c);
        }
        child = next;
    }

    if target_idx == 0 {
        apps_box.reorder_child_after(widget, None::<&gtk4::Widget>);
    } else if let Some(prev) = others.get(target_idx - 1) {
        apps_box.reorder_child_after(widget, Some(prev));
    } else if let Some(last) = others.last() {
        apps_box.reorder_child_after(widget, Some(last));
    }
}

/// Al sacar del Dock un icono anclado: lo oculta y deja en su sitio un hueco de su tamaño que se
/// cierra con animación, para que los vecinos se junten con suavidad.
fn collapse_dragged_dock_item(apps_box: &GtkBox, state: &mut DockItemDragState) {
    state.collapsed = true;
    if let Some(gap) = state.reentry_gap.take() {
        // Volvía a entrar y sale otra vez: el hueco a medio abrir se cierra desde donde está.
        close_drop_gap(&gap);
        return;
    }
    let horizontal = apps_box.orientation() == Orientation::Horizontal;
    let slot = if horizontal {
        state.widget.width()
    } else {
        state.widget.height()
    };
    let gap = create_drop_placeholder(apps_box.orientation());
    if horizontal {
        gap.set_size_request(slot, -1);
    } else {
        gap.set_size_request(-1, slot);
    }
    apps_box.insert_child_after(&gap, state.widget.prev_sibling().as_ref());
    state.widget.set_visible(false);
    close_drop_gap(&gap);
}

/// Al devolver al Dock el icono arrastrado: lo coloca bajo el cursor y abre allí un hueco con
/// animación; al terminar, el hueco se quita y el icono (aún transparente) ocupa su ranura.
fn reopen_dragged_dock_item(
    apps_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    state: &mut DockItemDragState,
    state_rc: &Rc<RefCell<Option<DockItemDragState>>>,
    cur_x: f64,
) {
    state.collapsed = false;
    let others = state.total_pinned.saturating_sub(1);
    let target_idx = compute_pinned_insert_index(apps_box, Some(&state.widget), others, cur_x);
    if target_idx != state.current_idx
        && dock_config.borrow_mut().move_app(state.current_idx, target_idx)
    {
        reorder_box_child_to_index(apps_box, &state.widget, target_idx);
        state.current_idx = target_idx;
        state.order_changed = true;
    }

    let gap = create_drop_placeholder(apps_box.orientation());
    apps_box.insert_child_after(&gap, state.widget.prev_sibling().as_ref());
    let slot = drop_gap_slot_size(dock_config.borrow().icon_size as i32);
    let gap_done = gap.clone();
    let state_weak = Rc::downgrade(state_rc);
    animate_drop_gap(
        gap.upcast_ref(),
        slot,
        Some(Box::new(move || {
            // Diferido: puede ejecutarse dentro de `drag_update`, con el estado ya prestado.
            glib::idle_add_local_once(move || {
                let Some(state_rc) = state_weak.upgrade() else {
                    return;
                };
                let mut guard = state_rc.borrow_mut();
                let Some(state) = guard.as_mut() else {
                    return;
                };
                if state.reentry_gap.as_ref() != Some(&gap_done) {
                    return;
                }
                state.reentry_gap = None;
                if let Some(parent) = gap_done.parent().and_downcast::<GtkBox>() {
                    parent.remove(&gap_done);
                }
                state.widget.set_visible(true);
            });
        })),
    );
    state.reentry_gap = Some(gap);
}

fn setup_dock_apps_drag_controller(
    apps_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    let drag = GestureDrag::new();
    drag.set_button(1);
    drag.set_propagation_phase(gtk4::PropagationPhase::Capture);

    let drag_state: Rc<RefCell<Option<DockItemDragState>>> = Rc::new(RefCell::new(None));

    let apps_box_begin = apps_box.clone();
    let cfg_begin = dock_config.clone();
    let state_begin = drag_state.clone();
    drag.connect_drag_begin(move |_, start_x, start_y| {
        let cfg = cfg_begin.borrow();
        let total_pinned = cfg.apps.len();
        let mut child = apps_box_begin.first_child();
        let mut idx = 0usize;
        while let Some(c) = child {
            if is_drop_gap(&c) {
                child = c.next_sibling();
                continue;
            }
            if idx >= total_pinned {
                break;
            }
            if let Some(bounds) = c.compute_bounds(&apps_box_begin) {
                let bx = bounds.x() as f64;
                let bw = bounds.width() as f64;
                if start_x >= bx - 2.0 && start_x <= bx + bw + 2.0 {
                    if let Some(app_cfg) = cfg.apps.get(idx) {
                        let resolved_icon = resolve_dock_app_icon_name(app_cfg);
                        *state_begin.borrow_mut() = Some(DockItemDragState {
                            widget: c,
                            app_name: app_cfg.name.clone(),
                            icon_name: resolved_icon.to_string(),
                            current_idx: idx,
                            total_pinned,
                            start_x,
                            start_y,
                            active: false,
                            will_remove: false,
                            order_changed: false,
                            collapsed: false,
                            reentry_gap: None,
                        });
                    }
                    return;
                }
            }
            idx += 1;
            child = c.next_sibling();
        }
        *state_begin.borrow_mut() = None;
    });

    let apps_box_update = apps_box.clone();
    let cfg_update = dock_config.clone();
    let state_update = drag_state.clone();
    drag.connect_drag_update(move |gesture, offset_x, offset_y| {
        let mut guard = state_update.borrow_mut();
        let Some(ref mut state) = *guard else {
            return;
        };

        if !state.active {
            if offset_x.hypot(offset_y) < 6.0 {
                return;
            }
            state.active = true;
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            state.widget.add_css_class("dock-item-dragging");
            state.widget.set_opacity(0.0);
            let _ = send_ipc_message(&IpcMessage::StartDockIconDrag {
                name: state.app_name.clone(),
                icon: state.icon_name.clone(),
            });
        }

        let cur_x = state.start_x + offset_x;
        let cur_y = state.start_y + offset_y;
        let outside_dock = cur_y < -52.0
            || cur_y > (apps_box_update.height() as f64 + 42.0)
            || cur_x < -72.0
            || cur_x > (apps_box_update.width() as f64 + 72.0);

        if outside_dock {
            state.will_remove = true;
            if !state.collapsed {
                collapse_dragged_dock_item(&apps_box_update, state);
            }
        } else {
            state.will_remove = false;

            if state.collapsed {
                reopen_dragged_dock_item(&apps_box_update, &cfg_update, state, &state_update, cur_x);
                return;
            }
            if state.reentry_gap.is_some() {
                // El hueco de reentrada aún se está abriendo: no reordenar hasta que termine.
                return;
            }

            let mut target_idx = state.current_idx;
            let mut child = apps_box_update.first_child();
            let mut idx = 0usize;
            while let Some(c) = child {
                if is_drop_gap(&c) {
                    child = c.next_sibling();
                    continue;
                }
                if idx >= state.total_pinned {
                    break;
                }
                if let Some(bounds) = c.compute_bounds(&apps_box_update) {
                    let center_x = bounds.x() as f64 + (bounds.width() as f64) * 0.5;
                    if idx < state.current_idx && cur_x < center_x {
                        target_idx = idx;
                        break;
                    } else if idx > state.current_idx && cur_x > center_x {
                        target_idx = idx;
                    }
                }
                idx += 1;
                child = c.next_sibling();
            }

            if target_idx != state.current_idx
                && cfg_update
                    .borrow_mut()
                    .move_app(state.current_idx, target_idx)
            {
                reorder_box_child_to_index(&apps_box_update, &state.widget, target_idx);
                state.current_idx = target_idx;
                state.order_changed = true;
            }
        }
    });

    let cfg_end = dock_config.clone();
    let on_rf_end = on_refresh.clone();
    let state_end = drag_state;
    drag.connect_drag_end(move |_, _, _| {
        let Some(state) = state_end.borrow_mut().take() else {
            return;
        };
        state.widget.remove_css_class("dock-item-dragging");
        if let Some(gap) = state.reentry_gap.as_ref() {
            cancel_drop_gap_animation(gap.upcast_ref());
            if let Some(parent) = gap.parent().and_downcast::<GtkBox>() {
                parent.remove(gap);
            }
        }
        if !state.will_remove {
            state.widget.set_visible(true);
        }

        if !state.active {
            state.widget.set_opacity(1.0);
            return;
        }

        let _ = send_ipc_message(&IpcMessage::EndDockIconDrag {
            poof: state.will_remove,
        });

        if state.will_remove {
            info!(
                "🗑️ Icono '{}' arrastrado fuera del Dock; eliminando con efecto Poof",
                state.app_name
            );
            let mut cfg = cfg_end.borrow_mut();
            if cfg.unpin_app(&state.app_name) {
                let _ = cfg.save();
                drop(cfg);
                on_rf_end();
            } else {
                state.widget.set_visible(true);
                state.widget.set_opacity(1.0);
            }
        } else {
            state.widget.set_opacity(1.0);
            if state.order_changed {
                info!(
                    "🔀 Orden de iconos del Dock actualizado tras arrastrar '{}'",
                    state.app_name
                );
                let _ = cfg_end.borrow().save();
                on_rf_end();
            }
        }
    });

    apps_box.add_controller(drag);
}

#[allow(clippy::too_many_arguments)]
fn sync_recent_apps_section(
    recent_revealer: &gtk4::Revealer,
    recent_box: &GtkBox,
    recent_state: &Rc<RefCell<RecentAppsUiState>>,
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    config: &DockConfig,
    desired: Vec<DockAppConfig>,
    running_cache: &Rc<RefCell<Vec<String>>>,
    active_app_cache: &Rc<RefCell<Vec<String>>>,
    minimized_cache: &Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
    animate: bool,
) {
    let icon_size = config.icon_size as i32;
    let is_horizontal = config.position == DockPosition::Bottom;
    let transition = recent_revealer_transition_for(config.position);
    recent_revealer.set_transition_type(transition);

    let make_recent_separator = |hidden: bool| -> GtkBox {
        let sep_hit = GtkBox::builder()
            .orientation(if is_horizontal {
                Orientation::Horizontal
            } else {
                Orientation::Vertical
            })
            .css_classes(["dock-separator-hit", "dock-recent-separator", "dock-recent-anim-item"])
            .halign(if is_horizontal {
                gtk4::Align::Center
            } else {
                gtk4::Align::Fill
            })
            .valign(if is_horizontal {
                gtk4::Align::End
            } else {
                gtk4::Align::Center
            })
            .build();
        if hidden {
            sep_hit.add_css_class("dock-recent-hidden");
        }
        let sep = Separator::new(if is_horizontal {
            Orientation::Vertical
        } else {
            Orientation::Horizontal
        });
        sep.add_css_class("dock-separator");
        sep.set_halign(gtk4::Align::Center);
        sep.set_valign(gtk4::Align::Center);
        sep_hit.append(&sep);
        attach_dock_separator_context_menu(&sep_hit, dock_config.clone());
        sep_hit
    };

    let desired_keys: Vec<String> = desired.iter().map(dock_app_recent_key).collect();

    if !animate {
        let mut state = recent_state.borrow_mut();
        state.section_gen = state.section_gen.wrapping_add(1);
        while let Some(child) = recent_box.first_child() {
            recent_box.remove(&child);
        }
        state.items.clear();
        state.separator = None;

        if desired.is_empty() {
            recent_revealer.set_reveal_child(false);
            recent_revealer.set_visible(false);
            return;
        }

        let sep = make_recent_separator(false);
        recent_box.append(&sep);
        state.separator = Some(sep);

        for (key, app_cfg) in desired_keys.into_iter().zip(desired.into_iter()) {
            let (widget, _) = create_dock_item(
                &app_cfg,
                false,
                0,
                0,
                icon_size,
                false,
                running_cache.clone(),
                active_app_cache.clone(),
                minimized_cache.clone(),
                dock_config.clone(),
                on_refresh.clone(),
            );
            widget.add_css_class("dock-recent-anim-item");
            let item_rev = gtk4::Revealer::new();
            item_rev.set_transition_type(transition);
            item_rev.set_transition_duration(220);
            item_rev.set_child(Some(&widget));
            item_rev.set_reveal_child(true);
            item_rev.set_overflow(gtk4::Overflow::Visible);
            recent_box.append(&item_rev);
            state.items.push((key, item_rev, widget));
        }

        recent_revealer.set_visible(true);
        recent_revealer.set_sensitive(true);
        recent_revealer.set_reveal_child(true);
        recent_revealer.set_overflow(gtk4::Overflow::Visible);
        return;
    }

    // Caso 1: ocultar toda la sección de apps recientes con animación de salida
    if desired.is_empty() {
        if !recent_revealer.is_visible() || !recent_revealer.reveals_child() {
            return;
        }
        let gen = {
            let mut state = recent_state.borrow_mut();
            state.section_gen = state.section_gen.wrapping_add(1);
            if let Some(ref sep) = state.separator {
                sep.add_css_class("dock-recent-hidden");
            }
            for (_, _, item_widget) in &state.items {
                item_widget.add_css_class("dock-recent-hidden");
            }
            state.section_gen
        };
        recent_revealer.set_sensitive(false);
        recent_revealer.set_overflow(gtk4::Overflow::Hidden);
        recent_revealer.set_transition_duration(220);
        recent_revealer.set_reveal_child(false);
        drive_dock_transition_resize(window, dock_root, dock_bar, 270);

        let rev_cleanup = recent_revealer.clone();
        let box_cleanup = recent_box.clone();
        let state_cleanup = recent_state.clone();
        let win_cleanup = window.clone();
        let root_cleanup = dock_root.clone();
        let bar_cleanup = dock_bar.clone();
        glib::timeout_add_local_once(Duration::from_millis(245), move || {
            let mut state = state_cleanup.borrow_mut();
            if state.section_gen != gen || rev_cleanup.reveals_child() {
                return;
            }
            while let Some(child) = box_cleanup.first_child() {
                box_cleanup.remove(&child);
            }
            state.items.clear();
            state.separator = None;
            drop(state);
            rev_cleanup.set_visible(false);
            queue_dock_resize_mode(&win_cleanup, &root_cleanup, &bar_cleanup, true);
        });
        return;
    }

    // Caso 2: mostrar toda la sección de apps recientes (de oculta/cerrando a visible)
    if !recent_revealer.is_visible() || !recent_revealer.reveals_child() {
        let mut created_widgets: Vec<GtkBox> = Vec::with_capacity(desired.len());
        let (gen, sep) = {
            let mut state = recent_state.borrow_mut();
            state.section_gen = state.section_gen.wrapping_add(1);
            while let Some(child) = recent_box.first_child() {
                recent_box.remove(&child);
            }
            state.items.clear();
            state.separator = None;

            let sep = make_recent_separator(true);
            recent_box.append(&sep);
            state.separator = Some(sep.clone());

            for (key, app_cfg) in desired_keys.into_iter().zip(desired.into_iter()) {
                let (widget, _) = create_dock_item(
                    &app_cfg,
                    false,
                    0,
                    0,
                    icon_size,
                    false,
                    running_cache.clone(),
                    active_app_cache.clone(),
                    minimized_cache.clone(),
                    dock_config.clone(),
                    on_refresh.clone(),
                );
                widget.add_css_class("dock-recent-anim-item");
                widget.add_css_class("dock-recent-hidden");
                let item_rev = gtk4::Revealer::new();
                item_rev.set_transition_type(transition);
                item_rev.set_transition_duration(220);
                item_rev.set_child(Some(&widget));
                item_rev.set_reveal_child(true);
                item_rev.set_overflow(gtk4::Overflow::Visible);
                recent_box.append(&item_rev);
                created_widgets.push(widget.clone());
                state.items.push((key, item_rev, widget));
            }
            (state.section_gen, sep)
        };

        recent_revealer.set_visible(true);
        recent_revealer.set_sensitive(true);
        recent_revealer.set_overflow(gtk4::Overflow::Hidden);
        recent_revealer.set_transition_duration(240);
        recent_revealer.set_reveal_child(false);

        let rev_enter = recent_revealer.clone();
        let state_enter = recent_state.clone();
        let win_enter = window.clone();
        let root_enter = dock_root.clone();
        let bar_enter = dock_bar.clone();
        glib::idle_add_local_once(move || {
            if state_enter.borrow().section_gen != gen {
                return;
            }
            rev_enter.set_reveal_child(true);
            sep.remove_css_class("dock-recent-hidden");
            for (idx, w) in created_widgets.into_iter().enumerate() {
                let delay = (idx as u64) * 28;
                if delay == 0 {
                    w.remove_css_class("dock-recent-hidden");
                } else {
                    let state_stagger = state_enter.clone();
                    glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                        if state_stagger.borrow().section_gen == gen {
                            w.remove_css_class("dock-recent-hidden");
                        }
                    });
                }
            }
            drive_dock_transition_resize(&win_enter, &root_enter, &bar_enter, 300);

            let rev_ov = rev_enter.clone();
            let state_ov = state_enter.clone();
            glib::timeout_add_local_once(Duration::from_millis(270), move || {
                if state_ov.borrow().section_gen == gen && rev_ov.reveals_child() {
                    rev_ov.set_overflow(gtk4::Overflow::Visible);
                }
            });
        });
        return;
    }

    // Caso 3: la sección ya está visible -> animar entrada/salida solo de las apps recientes que cambiaron
    let mut state = recent_state.borrow_mut();
    let current_keys: Vec<String> = state.items.iter().map(|(k, _, _)| k.clone()).collect();
    if current_keys == desired_keys {
        return;
    }

    let mut animated_any = false;

    // 3a. Animar salida de las apps recientes que ya no están en la lista
    let mut surviving: Vec<(String, gtk4::Revealer, GtkBox)> = Vec::new();
    for (key, item_rev, item_widget) in state.items.drain(..) {
        if desired_keys.contains(&key) {
            surviving.push((key, item_rev, item_widget));
        } else {
            animated_any = true;
            item_widget.add_css_class("dock-recent-hidden");
            item_rev.set_sensitive(false);
            item_rev.set_overflow(gtk4::Overflow::Hidden);
            item_rev.set_transition_type(transition);
            item_rev.set_transition_duration(210);
            item_rev.set_reveal_child(false);
            let box_rm = recent_box.clone();
            let rev_rm = item_rev.clone();
            let win_rm = window.clone();
            let root_rm = dock_root.clone();
            let bar_rm = dock_bar.clone();
            glib::timeout_add_local_once(Duration::from_millis(235), move || {
                if rev_rm.parent().as_ref() == Some(box_rm.upcast_ref::<gtk4::Widget>()) {
                    box_rm.remove(&rev_rm);
                }
                queue_dock_resize_mode(&win_rm, &root_rm, &bar_rm, true);
            });
        }
    }

    // 3b. Reconstruir el orden final y animar entrada de las nuevas apps recientes
    let mut next_items: Vec<(String, gtk4::Revealer, GtkBox)> = Vec::with_capacity(desired.len());
    let mut prev_anchor: Option<gtk4::Widget> = state
        .separator
        .as_ref()
        .map(|s| s.clone().upcast::<gtk4::Widget>());

    for (key, app_cfg) in desired_keys.into_iter().zip(desired.into_iter()) {
        if let Some(pos_idx) = surviving.iter().position(|(k, _, _)| *k == key) {
            let (k, item_rev, item_widget) = surviving.remove(pos_idx);
            recent_box.reorder_child_after(&item_rev, prev_anchor.as_ref());
            prev_anchor = Some(item_rev.clone().upcast::<gtk4::Widget>());
            next_items.push((k, item_rev, item_widget));
        } else {
            animated_any = true;
            let (widget, _) = create_dock_item(
                &app_cfg,
                false,
                0,
                0,
                icon_size,
                false,
                running_cache.clone(),
                active_app_cache.clone(),
                minimized_cache.clone(),
                dock_config.clone(),
                on_refresh.clone(),
            );
            widget.add_css_class("dock-recent-anim-item");
            widget.add_css_class("dock-recent-hidden");
            let item_rev = gtk4::Revealer::new();
            item_rev.set_transition_type(transition);
            item_rev.set_transition_duration(220);
            item_rev.set_child(Some(&widget));
            item_rev.set_reveal_child(false);
            item_rev.set_overflow(gtk4::Overflow::Hidden);
            recent_box.insert_child_after(&item_rev, prev_anchor.as_ref());
            prev_anchor = Some(item_rev.clone().upcast::<gtk4::Widget>());

            let rev_in = item_rev.clone();
            let w_in = widget.clone();
            glib::idle_add_local_once(move || {
                rev_in.set_reveal_child(true);
                w_in.remove_css_class("dock-recent-hidden");
                let rev_ov = rev_in.clone();
                glib::timeout_add_local_once(Duration::from_millis(250), move || {
                    if rev_ov.reveals_child() {
                        rev_ov.set_overflow(gtk4::Overflow::Visible);
                    }
                });
            });

            next_items.push((key, item_rev, widget));
        }
    }

    state.items = next_items;
    drop(state);

    if animated_any {
        drive_dock_transition_resize(window, dock_root, dock_bar, 280);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_dock_apps(
    apps_box: &GtkBox,
    recent_apps_revealer: &gtk4::Revealer,
    recent_apps_box: &GtkBox,
    recent_apps_state: &Rc<RefCell<RecentAppsUiState>>,
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    dock_config: &Rc<RefCell<DockConfig>>,
    running_cache: &Rc<RefCell<Vec<String>>>,
    active_app_cache: &Rc<RefCell<Vec<String>>>,
    minimized_cache: &Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
    dock_indicators: &Rc<RefCell<Vec<(Vec<String>, Label)>>>,
    on_refresh: &Rc<dyn Fn()>,
    refresh_pinned: bool,
    animate_recent: bool,
) {
    let config = dock_config.borrow().clone();
    let running = running_cache.borrow().clone();
    let icon_size = config.icon_size as i32;
    let total_pinned = config.apps.len();

    if refresh_pinned {
        while let Some(child) = apps_box.first_child() {
            apps_box.remove(&child);
        }
        dock_indicators.borrow_mut().clear();
    } else {
        let mut child = apps_box.first_child();
        let mut index = 0;
        while let Some(current) = child {
            child = current.next_sibling();
            if index >= total_pinned || current.has_css_class("dock-dynamic-item") {
                apps_box.remove(&current);
            }
            index += 1;
        }
        dock_indicators.borrow_mut().truncate(total_pinned);
    }

    // 1. Aplicaciones fijadas (Pinned Apps)
    if refresh_pinned {
        for (idx, app) in config.apps.iter().enumerate() {
            let is_running = running.iter().any(|r| app.matches(r));
            let (widget, ind) = create_dock_item(
                app,
                true,
                idx,
                total_pinned,
                icon_size,
                is_running,
                running_cache.clone(),
                active_app_cache.clone(),
                minimized_cache.clone(),
                dock_config.clone(),
                on_refresh.clone(),
            );
            apps_box.append(&widget);
            let ind_matchers = if app.matchers.is_empty() {
                vec![app.name.clone()]
            } else {
                app.matchers.clone()
            };
            dock_indicators.borrow_mut().push((ind_matchers, ind));
        }
    }

    // 2. Aplicaciones en ejecución no fijadas (SIEMPRE visibles en el Dock mientras estén abiertas)
    let mut running_unpinned_apps: Vec<DockAppConfig> = Vec::new();
    for r in &running {
        if should_ignore_app(r) {
            continue;
        }
        if config.apps.iter().any(|a| a.matches(r)) {
            continue;
        }
        let app_cfg = resolve_dock_app_config(r);
        if config
            .apps
            .iter()
            .any(|a| dock_apps_represent_same_app(a, &app_cfg))
        {
            continue;
        }
        if running_unpinned_apps
            .iter()
            .any(|existing| dock_apps_represent_same_app(existing, &app_cfg))
        {
            continue;
        }
        running_unpinned_apps.push(app_cfg);
    }

    for app_cfg in &running_unpinned_apps {
        let (widget, ind) = create_dock_item(
            app_cfg,
            false,
            0,
            0,
            icon_size,
            true,
            running_cache.clone(),
            active_app_cache.clone(),
            minimized_cache.clone(),
            dock_config.clone(),
            on_refresh.clone(),
        );
        widget.add_css_class("dock-dynamic-item");
        apps_box.append(&widget);
        let ind_matchers = if app_cfg.matchers.is_empty() {
            vec![app_cfg.name.clone()]
        } else {
            app_cfg.matchers.clone()
        };
        dock_indicators.borrow_mut().push((ind_matchers, ind));
    }

    // 3. Aplicaciones recientes cerradas no fijadas (con animación suave de entrada y salida)
    let recent_closed = if config.show_recent_apps {
        RECENT_UNPINNED_APPS.with(|cell| {
            let mut recent = cell.borrow_mut();
            if recent.is_empty() {
                *recent = load_recent_unpinned_apps_from_disk();
                if update_recent_unpinned_history(
                    &mut recent,
                    &running,
                    &config.apps,
                    MAX_STORED_RECENT_APPS,
                ) {
                    save_recent_unpinned_apps_to_disk(&recent);
                }
            }
            select_visible_recent_closed_apps_with(
                &recent,
                &running,
                &running_unpinned_apps,
                &config.apps,
                MAX_VISIBLE_RECENT_APPS,
                &resolve_launchable_desktop_app_config,
            )
        })
    } else {
        Vec::new()
    };

    sync_recent_apps_section(
        recent_apps_revealer,
        recent_apps_box,
        recent_apps_state,
        window,
        dock_root,
        dock_bar,
        &config,
        recent_closed,
        running_cache,
        active_app_cache,
        minimized_cache,
        dock_config,
        on_refresh,
        animate_recent,
    );
}

const MAX_STORED_RECENT_APPS: usize = 8;
const MAX_VISIBLE_RECENT_APPS: usize = 3;

thread_local! {
    static RECENT_UNPINNED_APPS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static OPEN_WINDOWS_CACHE: RefCell<Vec<malus_de_common::ipc::AppSwitcherItem>> =
        const { RefCell::new(Vec::new()) };
    static ACTIVE_WINDOW_ID: Cell<Option<u64>> = const { Cell::new(None) };
}

fn resolve_dock_app_config(identifier: &str) -> DockAppConfig {
    let (name, icon, command, matchers) = resolve_desktop_app_info(identifier);
    DockAppConfig {
        name,
        icon,
        command,
        matchers,
        icon_appearance: DockIconAppearance::Auto,
    }
}

fn normalized_command_basename(command: &str) -> Option<String> {
    let first = command.split_whitespace().next()?;
    let base = std::path::Path::new(first)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(first)
        .trim()
        .to_lowercase();
    const GENERIC_WRAPPERS: &[&str] = &[
        "",
        "env",
        "sh",
        "bash",
        "zsh",
        "dash",
        "flatpak",
        "snap",
        "python",
        "python3",
        "perl",
        "ruby",
        "node",
        "electron",
        "java",
        "javaw",
        "gtk-launch",
        "gio",
        "xdg-open",
        "pkexec",
        "sudo",
        "wine",
        "steam-runtime",
    ];
    if GENERIC_WRAPPERS.contains(&base.as_str()) {
        None
    } else {
        Some(base)
    }
}

fn is_generic_identity_token(token: &str) -> bool {
    matches!(
        token,
        "" | "app"
            | "bin"
            | "usr"
            | "org"
            | "com"
            | "net"
            | "dev"
            | "gtk"
            | "kde"
            | "gnome"
            | "linux"
            | "desktop"
            | "client"
            | "main"
            | "gui"
            | "malus"
            | "system"
    )
}

fn normalize_identity_str(raw: &str) -> String {
    raw.trim()
        .trim_end_matches(".desktop")
        .trim()
        .to_lowercase()
}

fn identity_matches_token(haystack_raw: &str, needle_raw: &str) -> bool {
    let haystack = normalize_identity_str(haystack_raw);
    let needle = normalize_identity_str(needle_raw);
    if haystack.is_empty() || needle.is_empty() {
        return false;
    }
    if haystack == needle {
        return true;
    }
    if needle.len() < 3 || is_generic_identity_token(&needle) {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel_idx) = haystack[start..].find(&needle) {
        let idx = start + rel_idx;
        let end = idx + needle.len();
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn normalized_app_tokens(app: &DockAppConfig) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut push_unique = |val: String| {
        let norm = normalize_identity_str(&val);
        if !norm.is_empty() && !tokens.iter().any(|t: &String| t == &norm) {
            tokens.push(norm);
        }
    };
    push_unique(app.name.clone());
    for m in &app.matchers {
        push_unique(m.clone());
    }
    if let Some(exe) = normalized_command_basename(&app.command) {
        push_unique(exe);
    }
    tokens
}

fn dock_apps_represent_same_app(a: &DockAppConfig, b: &DockAppConfig) -> bool {
    let name_a = normalize_identity_str(&a.name);
    let name_b = normalize_identity_str(&b.name);
    if !name_a.is_empty() && name_a == name_b {
        return true;
    }
    if let (Some(exe_a), Some(exe_b)) = (
        normalized_command_basename(&a.command),
        normalized_command_basename(&b.command),
    ) {
        if exe_a == exe_b {
            return true;
        }
    }
    let tokens_a = normalized_app_tokens(a);
    let tokens_b = normalized_app_tokens(b);
    for ta in &tokens_a {
        for tb in &tokens_b {
            if ta == tb && !is_generic_identity_token(ta) {
                return true;
            }
            if identity_matches_token(ta, tb) || identity_matches_token(tb, ta) {
                return true;
            }
        }
    }
    false
}

fn dock_app_matches_running(
    app: &DockAppConfig,
    raw_id: &str,
    running: &[String],
    running_resolved: &[DockAppConfig],
) -> bool {
    if running.iter().any(|r| {
        r.eq_ignore_ascii_case(raw_id)
            || app.matches(r)
            || identity_matches_token(r, raw_id)
            || identity_matches_token(raw_id, r)
    }) {
        return true;
    }
    running_resolved
        .iter()
        .any(|running_cfg| dock_apps_represent_same_app(app, running_cfg))
}

fn recent_apps_file_path() -> PathBuf {
    DockConfig::config_path().with_file_name("dock_recent_apps.json")
}

fn load_recent_unpinned_apps_from_disk() -> Vec<String> {
    let path = recent_apps_file_path();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) {
            return parsed;
        }
    }
    // Migración automática si se guardó en la ruta anidada anterior `malus-de/malus-de/dock_recent_apps.json`
    if let Some(legacy_nested) = path
        .parent()
        .map(|p| p.join("malus-de").join("dock_recent_apps.json"))
    {
        if let Ok(raw) = std::fs::read_to_string(&legacy_nested) {
            if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) {
                let _ = std::fs::remove_file(&legacy_nested);
                return parsed;
            }
        }
    }
    Vec::new()
}

fn save_recent_unpinned_apps_to_disk(recent: &[String]) {
    let path = recent_apps_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(recent) {
        let _ = std::fs::write(path, json);
    }
}

fn update_recent_unpinned_history_with(
    recent: &mut Vec<String>,
    running: &[String],
    pinned: &[DockAppConfig],
    max_stored: usize,
    resolve: &impl Fn(&str) -> Option<DockAppConfig>,
) -> bool {
    let before = recent.clone();
    let mut cleaned: Vec<(String, DockAppConfig)> = Vec::new();
    for entry in recent.iter() {
        if should_ignore_app(entry) || pinned.iter().any(|p| p.matches(entry)) {
            continue;
        }
        let Some(entry_cfg) = resolve(entry) else {
            continue;
        };
        if pinned
            .iter()
            .any(|p| dock_apps_represent_same_app(p, &entry_cfg))
        {
            continue;
        }
        if cleaned.iter().any(|(existing_id, existing_cfg)| {
            existing_id.eq_ignore_ascii_case(entry)
                || dock_apps_represent_same_app(existing_cfg, &entry_cfg)
        }) {
            continue;
        }
        cleaned.push((entry.clone(), entry_cfg));
    }

    for app_id in running {
        if should_ignore_app(app_id) || pinned.iter().any(|p| p.matches(app_id)) {
            continue;
        }
        let Some(running_cfg) = resolve(app_id) else {
            continue;
        };
        if pinned
            .iter()
            .any(|p| dock_apps_represent_same_app(p, &running_cfg))
        {
            continue;
        }
        cleaned.retain(|(existing_id, existing_cfg)| {
            !existing_id.eq_ignore_ascii_case(app_id)
                && !dock_apps_represent_same_app(existing_cfg, &running_cfg)
                && !running_cfg.matches(existing_id)
                && !existing_cfg.matches(app_id)
        });
        cleaned.insert(0, (app_id.clone(), running_cfg));
    }

    cleaned.truncate(max_stored);
    *recent = cleaned.into_iter().map(|(id, _)| id).collect();
    *recent != before
}

fn update_recent_unpinned_history(
    recent: &mut Vec<String>,
    running: &[String],
    pinned: &[DockAppConfig],
    max_stored: usize,
) -> bool {
    update_recent_unpinned_history_with(
        recent,
        running,
        pinned,
        max_stored,
        &resolve_launchable_desktop_app_config,
    )
}

fn select_visible_recent_closed_apps_with(
    recent: &[String],
    running: &[String],
    running_resolved: &[DockAppConfig],
    pinned: &[DockAppConfig],
    max_visible: usize,
    resolve: &impl Fn(&str) -> Option<DockAppConfig>,
) -> Vec<DockAppConfig> {
    let mut out: Vec<DockAppConfig> = Vec::new();
    for entry in recent {
        if should_ignore_app(entry) || pinned.iter().any(|p| p.matches(entry)) {
            continue;
        }
        let Some(entry_cfg) = resolve(entry) else {
            continue;
        };
        if pinned
            .iter()
            .any(|p| dock_apps_represent_same_app(p, &entry_cfg))
        {
            continue;
        }
        if dock_app_matches_running(&entry_cfg, entry, running, running_resolved) {
            continue;
        }
        if out
            .iter()
            .any(|existing| dock_apps_represent_same_app(existing, &entry_cfg))
        {
            continue;
        }
        out.push(entry_cfg);
        if out.len() >= max_visible {
            break;
        }
    }
    out
}

fn record_recent_unpinned_apps_from_running(running: &[String], pinned: &[DockAppConfig]) {
    RECENT_UNPINNED_APPS.with(|cell| {
        let mut recent = cell.borrow_mut();
        if recent.is_empty() {
            *recent = load_recent_unpinned_apps_from_disk();
        }
        if update_recent_unpinned_history(&mut recent, running, pinned, MAX_STORED_RECENT_APPS) {
            save_recent_unpinned_apps_to_disk(&recent);
        }
    });
}

fn update_icon_size_recursive(
    widget: &gtk4::Widget,
    size: i32,
    base_size: i32,
    position: DockPosition,
) -> bool {
    if widget.is::<Popover>() {
        return false;
    }
    let mut changed = false;
    let clamped_size = size.clamp(1, 512);
    let clamped_base = base_size.clamp(1, 512);
    let is_horizontal = position == DockPosition::Bottom;
    let (slot_w, slot_h) = if is_horizontal {
        (clamped_size, clamped_base)
    } else {
        (clamped_base, clamped_size)
    };
    if (widget.has_css_class("dock-icon-placeholder")
        || widget.has_css_class("dock-min-thumb-slot"))
        && (widget.width_request() != slot_w || widget.height_request() != slot_h)
    {
        widget.set_size_request(slot_w, slot_h);
        changed = true;
    }
    if let Ok(overlay) = widget.clone().downcast::<Overlay>() {
        let (target_w, target_h) = if overlay.has_css_class("dock-window-card") {
            if is_horizontal {
                (clamped_size, -1)
            } else {
                (-1, clamped_size)
            }
        } else {
            (slot_w, slot_h)
        };
        if overlay.width_request() != target_w || overlay.height_request() != target_h {
            overlay.set_size_request(target_w, target_h);
            changed = true;
        }
    }
    if let Ok(picture) = widget.clone().downcast::<Picture>() {
        let current_width = picture.width_request().max(1);
        let current_height = picture.height_request().max(1);
        let (target_w, target_h) = if is_horizontal {
            let w = clamped_size;
            let h = ((w as f64 * current_height as f64) / current_width as f64)
                .round()
                .clamp(1.0, 512.0) as i32;
            (w, h)
        } else {
            let h = clamped_size;
            let w = ((h as f64 * current_width as f64) / current_height as f64)
                .round()
                .clamp(1.0, 512.0) as i32;
            (w, h)
        };
        if picture.width_request() != target_w || picture.height_request() != target_h {
            picture.set_size_request(target_w, target_h);
            changed = true;
        }
    }
    if (widget.has_css_class("dock-icon-shadow")
        || widget.has_css_class("dock-folder-open-chevron"))
        && (widget.width_request() != size || widget.height_request() != size)
    {
        widget.set_size_request(size, size);
        changed = true;
    }
    if widget.has_css_class("dock-progress-overlay") {
        let overlay_size = size + progress::OVERLAY_BLEED_PX * 2;
        if widget.width_request() != overlay_size || widget.height_request() != overlay_size {
            widget.set_size_request(overlay_size, overlay_size);
            changed = true;
        }
    }
    if let Ok(img) = widget.clone().downcast::<Image>() {
        // Solo ajustar iconos principales del dock, preservando insignias secundarias
        if img.has_css_class("dock-folder-stack-front-icon") {
            let target_size = ((size as f64) * 0.56).round().max(20.0) as i32;
            if img.pixel_size() != target_size {
                img.set_pixel_size(target_size);
                changed = true;
            }
        } else if img.has_css_class("dock-primary-icon") || img.pixel_size() >= (base_size - 10) {
            let target_size = (size
                + if img.has_css_class("dock-icon-inset") {
                    -10
                } else {
                    0
                })
            .max(1);
            if img.pixel_size() != target_size {
                img.set_pixel_size(target_size);
                changed = true;
            }
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        changed |= update_icon_size_recursive(&c, size, base_size, position);
        child = c.next_sibling();
    }
    changed
}

struct IconSizeAnimation {
    widget: gtk4::Widget,
    current_size: f64,
    target_size: f64,
    base_size: i32,
}

fn update_icon_size_animation_targets(
    animations: &Rc<RefCell<Vec<IconSizeAnimation>>>,
    targets: Vec<(gtk4::Widget, f64, i32)>,
) {
    let mut animations = animations.borrow_mut();
    animations.retain(|animation| animation.widget.parent().is_some());

    for (widget, target_size, base_size) in targets {
        if let Some(animation) = animations
            .iter_mut()
            .find(|animation| animation.widget == widget)
        {
            if (target_size - animation.target_size).abs() >= 0.45
                || (target_size - base_size as f64).abs() < 0.25
            {
                animation.target_size = target_size;
            }
            animation.base_size = base_size;
        } else {
            animations.push(IconSizeAnimation {
                widget,
                current_size: base_size as f64,
                target_size,
                base_size,
            });
        }
    }
}

fn start_icon_size_animation(
    animations: &Rc<RefCell<Vec<IconSizeAnimation>>>,
    animation_running: &Rc<Cell<bool>>,
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    apps_box: &GtkBox,
    apps_placeholder: &GtkBox,
) {
    if animation_running.replace(true) {
        return;
    }

    let animations = animations.clone();
    let animation_running = animation_running.clone();
    let window = window.clone();
    let dock_root = dock_root.clone();
    let dock_bar = dock_bar.clone();
    let apps_box = apps_box.clone();
    let apps_placeholder = apps_placeholder.clone();
    glib::timeout_add_local(Duration::from_millis(16), move || {
        let mut layout_changed = false;
        let mut settled = true;
        let mut animations = animations.borrow_mut();
        animations.retain_mut(|animation| {
            if animation.widget.parent().is_none()
                || animation.widget.opacity() <= 0.01
                || animation
                    .widget
                    .clone()
                    .downcast::<gtk4::Revealer>()
                    .is_ok_and(|r| !r.reveals_child())
            {
                return false;
            }

            let difference = animation.target_size - animation.current_size;
            if difference.abs() < 0.5 {
                animation.current_size = animation.target_size;
            } else {
                animation.current_size += difference * 0.22;
                settled = false;
            }
            layout_changed |= update_icon_size_recursive(
                &animation.widget,
                animation.current_size.round() as i32,
                animation.base_size,
                DOCK_CURRENT_POSITION.get(),
            );
            true
        });
        drop(animations);

        if layout_changed {
            sync_dock_apps_placeholder(&apps_box, &apps_placeholder);
            queue_dock_resize(&window, &dock_root, &dock_bar);
        }
        if settled {
            animation_running.set(false);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

enum DockIconRenderMode {
    /// Icono con canal alfa / forma libre (ej. Antigravity, Brave, VS Code):
    /// se dibuja el contenedor squircle del Dock y el icono reducido (`icon_size - 10`) centrado dentro.
    ContainerBackdrop,
    /// Icono que ya posee un bloque con relleno sólido cuadrado/redondeado:
    /// se rellenan los márgenes/esquinas con el color del borde del propio icono y se recorta con la curvatura squircle del Dock.
    FilledSquircle(gtk4::cairo::ImageSurface),
    /// Modo nativo sin contenedor ni recorte (`icon_appearance = "native"`).
    RawNative,
}

fn resolve_dock_icon_render_mode(
    appearance: DockIconAppearance,
    icon_name: &str,
    icon: &Image,
    icon_size: i32,
) -> DockIconRenderMode {
    match appearance {
        DockIconAppearance::DockBackground => DockIconRenderMode::ContainerBackdrop,
        DockIconAppearance::Native => DockIconRenderMode::RawNative,
        DockIconAppearance::Auto => match inspect_filled_icon_surface(icon_name, icon, icon_size) {
            Some(filled_surface) => DockIconRenderMode::FilledSquircle(filled_surface),
            None => DockIconRenderMode::ContainerBackdrop,
        },
    }
}

fn resolve_icon_file_path(
    icon_name: &str,
    icon: &Image,
    icon_size: i32,
) -> Option<std::path::PathBuf> {
    if icon_name.starts_with('/') {
        let p = std::path::PathBuf::from(icon_name);
        if p.is_file() {
            return Some(p);
        }
    }

    let icon_theme = gtk4::IconTheme::for_display(&icon.display());
    if icon_theme.has_icon(icon_name) {
        if let Some(path) = icon_theme
            .lookup_icon(
                icon_name,
                &[],
                icon_size.max(64),
                1,
                icon.direction(),
                gtk4::IconLookupFlags::empty(),
            )
            .file()
            .and_then(|file| file.path())
            .filter(|p| p.is_file())
        {
            return Some(path);
        }
    }

    let mut bases = vec![
        std::path::PathBuf::from("/usr/share/icons/hicolor"),
        std::path::PathBuf::from("/usr/share/icons/Adwaita"),
        std::path::PathBuf::from("/var/lib/flatpak/exports/share/icons/hicolor"),
        std::path::PathBuf::from("/usr/local/share/icons/hicolor"),
    ];
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        bases.insert(0, home.join(".local/share/icons/hicolor"));
        bases.insert(
            1,
            home.join(".local/share/flatpak/exports/share/icons/hicolor"),
        );
    }

    let subdirs = [
        "scalable/apps",
        "256x256/apps",
        "128x128/apps",
        "64x64/apps",
        "48x48/apps",
    ];
    for base in &bases {
        for sub in &subdirs {
            for ext in ["svg", "png"] {
                let candidate = base.join(sub).join(format!("{icon_name}.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    for ext in ["svg", "png"] {
        let pixmap = std::path::PathBuf::from(format!("/usr/share/pixmaps/{icon_name}.{ext}"));
        if pixmap.is_file() {
            return Some(pixmap);
        }
    }

    None
}

fn inspect_filled_icon_surface(
    icon_name: &str,
    icon: &Image,
    icon_size: i32,
) -> Option<gtk4::cairo::ImageSurface> {
    let icon_path = resolve_icon_file_path(icon_name, icon, icon_size)?;
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(&icon_path, 128, 128, true).ok()?;
    let bytes = pixbuf.read_pixel_bytes();
    let pixels = bytes.as_ref();
    let channels = pixbuf.n_channels() as usize;
    let rowstride = pixbuf.rowstride() as usize;
    let width = pixbuf.width() as usize;
    let height = pixbuf.height() as usize;

    analyze_dock_icon_pixels(
        pixels,
        width,
        height,
        channels,
        rowstride,
        pixbuf.has_alpha(),
    )
}

/// Analiza los píxeles de un icono para determinar si ya es una baldosa cuadrada/squircle con relleno sólido.
/// - Si es un símbolo con canal alfa, círculo o logo con forma libre (como Antigravity), devuelve `None`
///   para que el Dock le cree el contenedor squircle estándar y reduzca su tamaño.
/// - Si ya es un icono con relleno sólido, recorta el margen exterior transparente, rellena el resto de las
///   esquinas extrapolando los colores del borde de cada fila y devuelve la superficie lista para recortar con `squircle_path`.
fn analyze_dock_icon_pixels(
    pixels: &[u8],
    width: usize,
    height: usize,
    channels: usize,
    rowstride: usize,
    has_alpha: bool,
) -> Option<gtk4::cairo::ImageSurface> {
    if channels < 3 || width < 16 || height < 16 {
        return None;
    }

    let sample_rgba = |x: usize, y: usize| -> (u8, u8, u8, u8) {
        let idx = y * rowstride + x * channels;
        let r = pixels.get(idx).copied().unwrap_or(0);
        let g = pixels.get(idx + 1).copied().unwrap_or(0);
        let b = pixels.get(idx + 2).copied().unwrap_or(0);
        let a = if has_alpha && channels >= 4 {
            pixels.get(idx + 3).copied().unwrap_or(0)
        } else {
            255
        };
        (r, g, b, a)
    };

    // 1. Hallar el bounding box de los píxeles opacos (alpha >= 225)
    let mut min_x = width;
    let mut max_x = 0usize;
    let mut min_y = height;
    let mut max_y = 0usize;
    let mut opaque_count = 0usize;

    for y in 0..height {
        for x in 0..width {
            let (_, _, _, a) = sample_rgba(x, y);
            if a >= 225 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                opaque_count += 1;
            }
        }
    }

    if min_x >= max_x || min_y >= max_y || opaque_count == 0 {
        return None;
    }

    let bw = max_x - min_x + 1;
    let bh = max_y - min_y + 1;

    // La baldosa rellena debe tener proporción prácticamente cuadrada (1:1) y cubrir una fracción significativa del lienzo
    let aspect = bw as f64 / bh as f64;
    if bw < width * 55 / 100 || bh < height * 55 / 100 || !(0.85..=1.18).contains(&aspect) {
        return None;
    }

    // 2. Relación de relleno dentro de su propio bounding box:
    // Un círculo inscrito tiene pi/4 ≈ 0.785 (78.5%) y un logo en forma de 'A' o triángulo tiene < 75%.
    // Un bloque cuadrado o squircle relleno supera siempre el 86% de su bounding box.
    let mut bbox_opaque = 0usize;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if sample_rgba(x, y).3 >= 225 {
                bbox_opaque += 1;
            }
        }
    }
    let bbox_fill_ratio = bbox_opaque as f64 / (bw * bh) as f64;
    if bbox_fill_ratio < 0.86 {
        return None;
    }

    // 3. El núcleo central (20%..80%) debe ser completamente sólido sin huecos internos transparentes (>= 98.5%)
    let core_x0 = min_x + bw * 20 / 100;
    let core_x1 = max_x.saturating_sub(bw * 20 / 100).max(core_x0);
    let core_y0 = min_y + bh * 20 / 100;
    let core_y1 = max_y.saturating_sub(bh * 20 / 100).max(core_y0);
    let mut core_total = 0usize;
    let mut core_opaque = 0usize;
    for y in core_y0..=core_y1 {
        for x in core_x0..=core_x1 {
            core_total += 1;
            if sample_rgba(x, y).3 >= 240 {
                core_opaque += 1;
            }
        }
    }
    if core_total == 0 || (core_opaque as f64 / core_total as f64) < 0.985 {
        return None;
    }

    // 4. Los 4 «hombros» diagonales del squircle (u, v en {0.13, 0.87}) deben ser opacos:
    // En un círculo o logo libre, (0.13, 0.13) está a distancia sqrt(0.37^2 + 0.37^2) = 0.523 > 0.50 del centro (transparente),
    // mientras que en un icono cuadrado o squircle está dentro del cuerpo sólido.
    for (u, v) in [(0.13, 0.13), (0.87, 0.13), (0.13, 0.87), (0.87, 0.87)] {
        let sx = min_x + ((bw - 1) as f64 * u).round() as usize;
        let sy = min_y + ((bh - 1) as f64 * v).round() as usize;
        if sample_rgba(sx, sy).3 < 225 {
            return None;
        }
    }

    // 5. Las 4 bandas rectas cardinales (arriba, abajo, izquierda, derecha, a 6% del borde entre 28%..72%) deben ser opacas
    let edge_inset_x = (bw * 6 / 100).max(1);
    let edge_inset_y = (bh * 6 / 100).max(1);
    let span_x0 = min_x + bw * 28 / 100;
    let span_x1 = min_x + bw * 72 / 100;
    let span_y0 = min_y + bh * 28 / 100;
    let span_y1 = min_y + bh * 72 / 100;

    let mut cardinal_total = 0usize;
    let mut cardinal_opaque = 0usize;
    for x in span_x0..=span_x1 {
        cardinal_total += 2;
        if sample_rgba(x, min_y + edge_inset_y).3 >= 225 {
            cardinal_opaque += 1;
        }
        if sample_rgba(x, max_y - edge_inset_y).3 >= 225 {
            cardinal_opaque += 1;
        }
    }
    for y in span_y0..=span_y1 {
        cardinal_total += 2;
        if sample_rgba(min_x + edge_inset_x, y).3 >= 225 {
            cardinal_opaque += 1;
        }
        if sample_rgba(max_x - edge_inset_x, y).3 >= 225 {
            cardinal_opaque += 1;
        }
    }
    if cardinal_total == 0 || (cardinal_opaque as f64 / cardinal_total as f64) < 0.95 {
        return None;
    }

    // 6. Construir una superficie Cairo (bw × bh) rellenando cualquier esquina transparente
    // con el color opaco del borde de cada fila para que al aplicar `squircle_path` quede 100% relleno.
    let mut surface =
        gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, bw as i32, bh as i32)
            .ok()?;
    let dst_stride = surface.stride() as usize;
    {
        let mut dst = surface.data().ok()?;
        let mut fallback_left = (48u8, 48u8, 52u8);
        let mut fallback_right = (48u8, 48u8, 52u8);

        // Pre-muestrear la primera fila con píxeles opacos para inicializar el color de respaldo
        for sy in min_y..=max_y {
            let mut first = None;
            let mut last = None;
            for sx in min_x..=max_x {
                let (r, g, b, a) = sample_rgba(sx, sy);
                if a >= 240 {
                    if first.is_none() {
                        first = Some((r, g, b));
                    }
                    last = Some((r, g, b));
                }
            }
            if let (Some(l), Some(r)) = (first, last) {
                fallback_left = l;
                fallback_right = r;
                break;
            }
        }

        for ry in 0..bh {
            let sy = min_y + ry;
            let mut row_left_rgb = None;
            let mut row_right_rgb = None;
            for rx in 0..bw {
                let (r, g, b, a) = sample_rgba(min_x + rx, sy);
                if a >= 240 {
                    if row_left_rgb.is_none() {
                        row_left_rgb = Some((r, g, b));
                    }
                    row_right_rgb = Some((r, g, b));
                }
            }
            let left_fill = row_left_rgb.unwrap_or(fallback_left);
            let right_fill = row_right_rgb.unwrap_or(fallback_right);
            fallback_left = left_fill;
            fallback_right = right_fill;

            let dst_row = &mut dst[ry * dst_stride..];
            for rx in 0..bw {
                let (sr, sg, sb, sa) = sample_rgba(min_x + rx, sy);
                let bg = if rx < bw / 2 { left_fill } else { right_fill };
                let alpha_f = u32::from(sa);
                let inv_a = 255 - alpha_f;
                let out_r = ((u32::from(sr) * alpha_f + u32::from(bg.0) * inv_a + 127) / 255) as u8;
                let out_g = ((u32::from(sg) * alpha_f + u32::from(bg.1) * inv_a + 127) / 255) as u8;
                let out_b = ((u32::from(sb) * alpha_f + u32::from(bg.2) * inv_a + 127) / 255) as u8;

                let di = rx * 4;
                dst_row[di] = out_b;
                dst_row[di + 1] = out_g;
                dst_row[di + 2] = out_r;
                dst_row[di + 3] = 255;
            }
        }
    }
    surface.flush();
    Some(surface)
}

fn create_magnifiable_icon(
    icon: &Image,
    icon_size: i32,
    render_mode: DockIconRenderMode,
) -> Overlay {
    let placeholder = GtkBox::new(Orientation::Horizontal, 0);
    placeholder.add_css_class("dock-icon-placeholder");
    placeholder.set_size_request(icon_size, icon_size);

    let overlay = Overlay::new();
    overlay.set_child(Some(&placeholder));
    match render_mode {
        DockIconRenderMode::ContainerBackdrop => {
            let shadow = DrawingArea::new();
            shadow.add_css_class("dock-icon-shadow");
            shadow.set_size_request(icon_size, icon_size);
            shadow.set_halign(gtk4::Align::Center);
            shadow.set_valign(gtk4::Align::End);
            shadow.set_can_target(false);
            shadow.set_overflow(gtk4::Overflow::Visible);
            shadow.set_draw_func(|_, context, width, height| {
                draw_squircle(context, width as f64, height as f64);
            });
            overlay.add_overlay(&shadow);
            overlay.set_measure_overlay(&shadow, false);

            overlay.add_overlay(icon);
            overlay.set_measure_overlay(icon, false);
        }
        DockIconRenderMode::FilledSquircle(filled_surface) => {
            let filled_area = DrawingArea::new();
            filled_area.add_css_class("dock-icon-shadow");
            filled_area.set_size_request(icon_size, icon_size);
            filled_area.set_halign(gtk4::Align::Center);
            filled_area.set_valign(gtk4::Align::End);
            filled_area.set_can_target(false);
            filled_area.set_overflow(gtk4::Overflow::Visible);
            filled_area.set_draw_func(move |_, context, width, height| {
                draw_filled_squircle_icon(context, &filled_surface, width as f64, height as f64);
            });
            overlay.add_overlay(&filled_area);
            overlay.set_measure_overlay(&filled_area, false);
        }
        DockIconRenderMode::RawNative => {
            overlay.add_overlay(icon);
            overlay.set_measure_overlay(icon, false);
        }
    }
    overlay.set_overflow(gtk4::Overflow::Visible);

    icon.set_halign(gtk4::Align::Center);
    icon.set_valign(gtk4::Align::End);
    icon.set_overflow(gtk4::Overflow::Visible);

    overlay
}

fn queue_dock_icon_backgrounds(widget: &gtk4::Widget) {
    if widget.is::<Popover>() {
        return;
    }
    if let Ok(area) = widget.clone().downcast::<DrawingArea>() {
        if area.has_css_class("dock-icon-shadow")
            || area.has_css_class("dock-progress-overlay")
            || area.has_css_class("dock-folder-stack-canvas")
        {
            area.queue_draw();
        }
    }

    let mut child = widget.first_child();
    while let Some(current) = child {
        child = current.next_sibling();
        queue_dock_icon_backgrounds(&current);
    }
}

fn dock_squircle_radius(width: f64, height: f64) -> f64 {
    let side = width.min(height).max(1.0);
    (side * (22.0 / 48.0)).min(side * 0.5)
}

fn draw_squircle(context: &gtk4::cairo::Context, width: f64, height: f64) {
    let style_idx = malus_de_common::config::load_icon_widget_style_index();
    let is_dark = adw::StyleManager::default().is_dark();
    let radius = dock_squircle_radius(width, height);

    match style_idx {
        // 1 = Obscuro: baldosa oscura estilo macOS incluso en modo claro
        1 => {
            squircle_path(context, width, height, radius);
            let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
            grad.add_color_stop_rgb(0.0, 0.15, 0.16, 0.19);
            grad.add_color_stop_rgb(1.0, 0.07, 0.08, 0.10);
            let _ = context.set_source(&grad);
            let _ = context.fill_preserve();
            context.set_source_rgba(1.0, 1.0, 1.0, 0.12);
            context.set_line_width(1.0);
            let _ = context.stroke();
        }
        // 2 = Transparente: cristal translúcido Liquid Glass (o gris sólido si Reducir transparencia está activo)
        2 => {
            squircle_path(context, width, height, radius);
            if malus_de_common::config::load_reduce_transparency() {
                if is_dark {
                    context.set_source_rgb(0.24, 0.25, 0.28);
                } else {
                    context.set_source_rgb(0.56, 0.58, 0.62);
                }
                let _ = context.fill_preserve();
                context.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                context.set_line_width(1.0);
                let _ = context.stroke();
            } else {
                let glass_scale = malus_de_common::config::current_liquid_glass_scale();
                let base_alpha = malus_de_common::config::scaled_liquid_glass_alpha(
                    if is_dark { 0.44 } else { 0.36 },
                    glass_scale,
                    0.16,
                    0.88,
                );
                if is_dark {
                    context.set_source_rgba(0.14, 0.15, 0.19, base_alpha);
                } else {
                    context.set_source_rgba(0.95, 0.96, 0.99, base_alpha);
                }
                let _ = context.fill_preserve();

                let sheen = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
                sheen.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, if is_dark { 0.20 } else { 0.34 });
                sheen.add_color_stop_rgba(0.5, 1.0, 1.0, 1.0, 0.04);
                sheen.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
                let _ = context.set_source(&sheen);
                let _ = context.fill_preserve();

                context.set_source_rgba(1.0, 1.0, 1.0, if is_dark { 0.26 } else { 0.52 });
                context.set_line_width(1.0);
                let _ = context.stroke();
            }
        }
        // 3 = Teñido: fondo teñido con el color de énfasis activo
        3 => {
            let (r, g, b) = malus_de_common::config::load_accent_color();
            squircle_path(context, width, height, radius);
            let grad = gtk4::cairo::LinearGradient::new(0.0, 0.0, 0.0, height);
            grad.add_color_stop_rgb(
                0.0,
                (r * 1.12).min(1.0),
                (g * 1.12).min(1.0),
                (b * 1.12).min(1.0),
            );
            grad.add_color_stop_rgb(1.0, r * 0.80, g * 0.80, b * 0.80);
            let _ = context.set_source(&grad);
            let _ = context.fill_preserve();

            context.set_source_rgba(1.0, 1.0, 1.0, 0.26);
            context.set_line_width(1.0);
            let _ = context.stroke();
        }
        // 0 = Predeterminado: blanco en modo claro, oscuro en modo oscuro
        _ => {
            squircle_path(context, width, height, radius);
            if is_dark {
                context.set_source_rgb(0.06, 0.06, 0.07);
            } else {
                context.set_source_rgb(1.0, 1.0, 1.0);
            }
            let _ = context.fill();
        }
    }
}

fn draw_filled_squircle_icon(
    context: &gtk4::cairo::Context,
    surface: &gtk4::cairo::ImageSurface,
    width: f64,
    height: f64,
) {
    let sw = surface.width() as f64;
    let sh = surface.height() as f64;
    if sw <= 0.0 || sh <= 0.0 || width <= 0.0 || height <= 0.0 {
        return;
    }

    let _ = context.save();
    squircle_path(context, width, height, dock_squircle_radius(width, height));
    context.clip();

    context.scale(width / sw, height / sh);
    let _ = context.set_source_surface(surface, 0.0, 0.0);
    let _ = context.paint();
    let _ = context.restore();
}

fn draw_switcher_squircle(
    area: &DrawingArea,
    context: &gtk4::cairo::Context,
    width: f64,
    height: f64,
    radius: f64,
    selected: bool,
    container: bool,
) {
    let background_color = theme_color(
        area,
        if container {
            "window_bg_color"
        } else if selected {
            "accent_bg_color"
        } else {
            "window_fg_color"
        },
    );
    let foreground = theme_color(area, "window_fg_color");
    let accent_color = theme_color(area, "accent_bg_color");

    squircle_path(context, width, height, radius);
    let fill_color = if container {
        background_color
    } else if selected {
        accent_color
    } else {
        foreground
    };
    let glass_scale = malus_de_common::config::current_liquid_glass_scale();
    let container_alpha =
        malus_de_common::config::scaled_liquid_glass_alpha(0.42, glass_scale, 0.10, 0.92) as f32;
    let fill_alpha = if container {
        container_alpha
    } else if selected {
        0.22
    } else {
        0.055
    };
    context.set_source_rgba(
        fill_color.red() as f64,
        fill_color.green() as f64,
        fill_color.blue() as f64,
        (fill_color.alpha() * fill_alpha) as f64,
    );
    let _ = context.fill_preserve();

    let border_color = if selected { accent_color } else { foreground };
    let border_alpha = if container {
        0.18
    } else if selected {
        0.95
    } else {
        0.14
    };
    context.set_source_rgba(
        border_color.red() as f64,
        border_color.green() as f64,
        border_color.blue() as f64,
        (border_color.alpha() * border_alpha) as f64,
    );
    context.set_line_width(if selected { 1.5 } else { 1.0 });
    let _ = context.stroke();
}

#[allow(deprecated)]
fn theme_color(area: &DrawingArea, name: &str) -> gtk4::gdk::RGBA {
    area.style_context()
        .lookup_color(name)
        .unwrap_or_else(|| area.color())
}

fn squircle_path(context: &gtk4::cairo::Context, width: f64, height: f64, radius: f64) {
    squircle_path_with_exponent(context, 0.0, 0.0, width, height, radius, SQUIRCLE_EXPONENT);
}

fn squircle_path_with_top_bottom_radii(
    context: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius_top: f64,
    radius_bottom: f64,
    exponent: f64,
) {
    let max_r = (width / 2.0).min(height / 2.0);
    let r_top = radius_top.clamp(0.0, max_r);
    let r_bot = radius_bottom.clamp(0.0, max_r);
    let power = 2.0 / exponent;
    let quarter_turn = std::f64::consts::FRAC_PI_2;
    let segments = SQUIRCLE_SEGMENTS.max(36);

    context.new_sub_path();
    context.move_to(x + r_top, y);
    context.line_to(x + width - r_top, y);

    if r_top > 0.5 {
        for step in 1..=segments {
            let angle = quarter_turn * step as f64 / segments as f64;
            context.line_to(
                x + width - r_top + r_top * angle.sin().powf(power),
                y + r_top - r_top * angle.cos().powf(power),
            );
        }
    }
    context.line_to(x + width, y + height - r_bot);

    if r_bot > 0.5 {
        for step in 1..=segments {
            let angle = quarter_turn * step as f64 / segments as f64;
            context.line_to(
                x + width - r_bot + r_bot * angle.cos().powf(power),
                y + height - r_bot + r_bot * angle.sin().powf(power),
            );
        }
    }
    context.line_to(x + r_bot, y + height);

    if r_bot > 0.5 {
        for step in 1..=segments {
            let angle = quarter_turn * step as f64 / segments as f64;
            context.line_to(
                x + r_bot - r_bot * angle.sin().powf(power),
                y + height - r_bot + r_bot * angle.cos().powf(power),
            );
        }
    }
    context.line_to(x, y + r_top);

    if r_top > 0.5 {
        for step in 1..=segments {
            let angle = quarter_turn * step as f64 / segments as f64;
            context.line_to(
                x + r_top - r_top * angle.cos().powf(power),
                y + r_top - r_top * angle.sin().powf(power),
            );
        }
    }
    context.close_path();
}

fn squircle_path_with_exponent(
    context: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
    exponent: f64,
) {
    let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0);
    let power = 2.0 / exponent;
    let quarter_turn = std::f64::consts::FRAC_PI_2;
    let segments = SQUIRCLE_SEGMENTS.max(36);

    context.new_sub_path();
    context.move_to(x + radius, y);
    context.line_to(x + width - radius, y);

    for step in 1..=segments {
        let angle = quarter_turn * step as f64 / segments as f64;
        context.line_to(
            x + width - radius + radius * angle.sin().powf(power),
            y + radius - radius * angle.cos().powf(power),
        );
    }
    context.line_to(x + width, y + height - radius);

    for step in 1..=segments {
        let angle = quarter_turn * step as f64 / segments as f64;
        context.line_to(
            x + width - radius + radius * angle.cos().powf(power),
            y + height - radius + radius * angle.sin().powf(power),
        );
    }
    context.line_to(x + radius, y + height);

    for step in 1..=segments {
        let angle = quarter_turn * step as f64 / segments as f64;
        context.line_to(
            x + radius - radius * angle.sin().powf(power),
            y + height - radius + radius * angle.cos().powf(power),
        );
    }
    context.line_to(x, y + radius);

    for step in 1..=segments {
        let angle = quarter_turn * step as f64 / segments as f64;
        context.line_to(
            x + radius - radius * angle.cos().powf(power),
            y + radius - radius * angle.sin().powf(power),
        );
    }

    context.close_path();
}

fn make_dock_menu_button(label: &str, danger: bool) -> Button {
    make_dock_menu_button_with_gutter(None, label, danger, false)
}

fn make_dock_menu_button_with_gutter(
    gutter_glyph: Option<&str>,
    label: &str,
    danger: bool,
    reserve_gutter: bool,
) -> Button {
    let classes: &[&str] = if danger {
        &[
            "popover-menu-item",
            "popover-menu-item-danger",
            "malus-squircle-menu-item",
        ]
    } else {
        &["popover-menu-item", "malus-squircle-menu-item"]
    };
    let btn = Button::builder()
        .has_frame(false)
        .css_classes(classes)
        .build();
    let content_widget: gtk4::Widget = if reserve_gutter || gutter_glyph.is_some() {
        let row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(5)
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(6)
            .margin_end(12)
            .build();
        let glyph = Label::builder()
            .label(gutter_glyph.unwrap_or(""))
            .xalign(0.5)
            .width_request(14)
            .build();
        let lbl = Label::builder()
            .label(label)
            .xalign(0.0)
            .hexpand(true)
            .build();
        row.append(&glyph);
        row.append(&lbl);
        row.upcast()
    } else {
        Label::builder()
            .label(label)
            .xalign(0.0)
            .hexpand(true)
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(8)
            .margin_end(8)
            .build()
            .upcast()
    };

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(b) = btn_weak.upgrade() else {
            return;
        };
        let flags = b.state_flags();
        if flags.contains(gtk4::StateFlags::INSENSITIVE) {
            return;
        }
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let kbd_selected = b.has_css_class("dock-menu-kbd-selected");
        if !hovered && !active && !kbd_selected {
            return;
        }
        let _ = cr.save();
        squircle_path(cr, width, height, 14.0);
        let (red, green, blue) = malus_de_common::config::load_accent_color();
        if active {
            cr.set_source_rgb(red * 0.82, green * 0.82, blue * 0.82);
        } else {
            cr.set_source_rgb(red, green, blue);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder()
        .hexpand(true)
        .vexpand(false)
        .valign(gtk4::Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&content_widget);
    overlay.set_measure_overlay(&content_widget, true);
    btn.set_vexpand(false);
    btn.set_valign(gtk4::Align::Start);
    btn.set_child(Some(&overlay));
    btn
}

fn attach_squircle_menu_hover_for_folder(btn: &Button) {
    let Some(content_widget) = btn.child() else {
        return;
    };
    btn.set_child(None::<&gtk4::Widget>);

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);

    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(b) = btn_weak.upgrade() else {
            return;
        };
        let flags = b.state_flags();
        if flags.contains(gtk4::StateFlags::INSENSITIVE) {
            return;
        }
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let kbd_selected = b.has_css_class("dock-menu-kbd-selected");
        if !hovered && !active && !kbd_selected {
            return;
        }
        let _ = cr.save();
        squircle_path(cr, width, height, 14.0);
        let (red, green, blue) = malus_de_common::config::load_accent_color();
        if active {
            cr.set_source_rgb(red * 0.82, green * 0.82, blue * 0.82);
        } else {
            cr.set_source_rgb(red, green, blue);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    btn.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder()
        .hexpand(true)
        .vexpand(false)
        .valign(gtk4::Align::Center)
        .build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&content_widget);
    overlay.set_measure_overlay(&content_widget, true);
    btn.set_vexpand(false);
    btn.set_valign(gtk4::Align::Start);
    btn.set_child(Some(&overlay));
}

fn create_minimized_window_item(info: &MinimizedWindowInfo, icon_size: i32) -> (gtk4::Widget, u64) {
    let window_id = info.window_id;

    // Mini ventana: captura real cuando está disponible, con la tarjeta simulada como respaldo.
    let mini_win = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-mini-window"])
        .valign(gtk4::Align::Center)
        .build();

    let has_thumbnail = info.thumbnail_path.as_deref().is_some_and(|path| {
        match gdk_pixbuf::Pixbuf::from_file_at_scale(path, icon_size.max(1), icon_size.max(1), true)
        {
            Ok(pixbuf) => {
                let texture = gtk4::gdk::Texture::for_pixbuf(&pixbuf);
                let preview_height = ((icon_size as f64 * pixbuf.height() as f64)
                    / pixbuf.width().max(1) as f64)
                    .round()
                    .max(1.0) as i32;
                let image = Picture::for_paintable(&texture);
                image.set_content_fit(gtk4::ContentFit::Contain);
                image.set_can_shrink(true);
                image.set_size_request(icon_size, preview_height);
                image.set_hexpand(true);
                image.add_css_class("dock-window-thumbnail");
                mini_win.add_css_class("has-thumbnail");
                mini_win.append(&image);
                true
            }
            Err(error) => {
                warn!("No se pudo cargar la miniatura de '{}': {error}", path);
                false
            }
        }
    });

    if !has_thumbnail {
        mini_win.set_size_request(icon_size.max(1), -1);

        // Barra superior simulada, visible solo mientras no haya una captura real.
        let titlebar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["dock-mini-window-titlebar"])
            .spacing(2)
            .build();

        let dot_red = Label::builder()
            .label("●")
            .css_classes(["dock-mini-dot", "dot-red"])
            .build();
        let dot_yellow = Label::builder()
            .label("●")
            .css_classes(["dock-mini-dot", "dot-yellow"])
            .build();
        let dot_green = Label::builder()
            .label("●")
            .css_classes(["dock-mini-dot", "dot-green"])
            .build();

        titlebar.append(&dot_red);
        titlebar.append(&dot_yellow);
        titlebar.append(&dot_green);
        mini_win.append(&titlebar);

        let body = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["dock-mini-window-body"])
            .valign(gtk4::Align::Center)
            .build();

        let line1 = GtkBox::builder()
            .css_classes(["dock-mini-content-line"])
            .build();
        let line2 = GtkBox::builder()
            .css_classes(["dock-mini-content-line-short"])
            .build();
        body.append(&line1);
        body.append(&line2);
        mini_win.append(&body);
    }

    // 3. Insignia circular de la app en la esquina inferior derecha (macOS style)
    let icon_name = info
        .icon_name
        .as_deref()
        .unwrap_or("application-x-executable");
    let badge_img = Image::builder().icon_name(icon_name).pixel_size(18).build();

    let badge_box = GtkBox::builder()
        .css_classes(["dock-mini-badge"])
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::End)
        .build();
    badge_box.append(&badge_img);

    // Contenedor Overlay para superponer la insignia sobre la mini ventana
    let overlay = Overlay::builder()
        .child(&mini_win)
        .css_classes(["dock-window-card"])
        .tooltip_text(&info.title)
        .focusable(false)
        .halign(gtk4::Align::Center)
        .valign(gtk4::Align::End)
        .build();
    overlay.set_overflow(gtk4::Overflow::Visible);
    if has_thumbnail {
        overlay.add_css_class("dock-window-card-thumbnail");
    }
    overlay.add_overlay(&badge_box);

    // Banda vertical de la altura fija de los iconos + banda inferior de indicadores.
    // `slot_spacer` fija la altura en `icon_size` (nunca empuja el alto del Dock al magnificar),
    // mientras `overlay` crece libremente hacia arriba como overlay no medido igual que los iconos.
    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box"])
        .spacing(0)
        .valign(gtk4::Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);

    let slot_spacer = GtkBox::new(Orientation::Horizontal, 0);
    slot_spacer.add_css_class("dock-min-thumb-slot");
    slot_spacer.set_size_request(icon_size.max(1), icon_size.max(1));

    let icon_band = Overlay::new();
    icon_band.set_overflow(gtk4::Overflow::Visible);
    icon_band.set_valign(gtk4::Align::End);
    icon_band.set_size_request(icon_size.max(1), icon_size.max(1));
    icon_band.set_child(Some(&slot_spacer));
    icon_band.add_overlay(&overlay);
    icon_band.set_measure_overlay(&overlay, false);
    icon_band.set_clip_overlay(&overlay, false);

    let spacer = Label::builder()
        .label("●")
        .css_classes(["dock-indicator"])
        .opacity(0.0)
        .valign(gtk4::Align::End)
        .build();

    item_container.append(&icon_band);
    item_container.append(&spacer);
    apply_dock_item_geometry(&item_container, DOCK_CURRENT_POSITION.get());

    // Clic para restaurar la ventana vía animación inversa desde el Dock
    let gesture = GestureClick::new();
    let id = window_id;
    let item_for_click = item_container.clone();
    gesture.connect_pressed(move |_, _, _, _| {
        info!(
            "✨ Clic en miniatura de Dock: restaurando ventana id={}",
            id
        );
        // Ocultar la tarjeta en el instante del clic para que no quede encimada ni se aplaste
        // mientras el compositor expande la captura real desde este slot.
        if let Some(revealer) = item_for_click.parent() {
            revealer.set_opacity(0.0);
            revealer.set_sensitive(false);
        } else {
            item_for_click.set_opacity(0.0);
            item_for_click.set_sensitive(false);
        }
        if let Err(err) = send_ipc_message(&IpcMessage::AnimateRestore { window_id: id }) {
            warn!(
                "No se pudo enviar AnimateRestore (id={}) por IPC: {}",
                id, err
            );
        }
    });
    overlay.add_controller(gesture);

    (item_container.upcast::<gtk4::Widget>(), window_id)
}

fn find_dock_widget_with_class(widget: &gtk4::Widget, class_name: &str) -> Option<gtk4::Widget> {
    if widget.has_css_class(class_name) {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_dock_widget_with_class(&c, class_name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn create_dock_item_revealer(child: &gtk4::Widget) -> gtk4::Revealer {
    let revealer = gtk4::Revealer::new();
    revealer.set_transition_type(gtk4::RevealerTransitionType::SlideLeft);
    revealer.set_transition_duration(180);
    revealer.set_child(Some(child));
    revealer
}

fn register_minimized_dock_slot(
    card: &gtk4::Widget,
    dock_window: &ApplicationWindow,
    window_id: u64,
) {
    let target = find_dock_widget_with_class(card, "dock-window-card")
        .or_else(|| find_dock_widget_with_class(card, "dock-bounce-target"))
        .unwrap_or_else(|| card.clone());
    if !target.is_mapped() || !target.is_visible() || target.width() <= 1 || target.height() <= 1
    {
        return;
    }
    if let Some(point) = target.compute_point(dock_window, &gtk4::graphene::Point::zero()) {
        let x = point.x().round() as i32;
        let y = point.y().round() as i32;
        let width = target.width().max(1) as u32;
        let height = target.height().max(1) as u32;

        info!(
            "📍 Registrando slot de miniatura en Dock: id={}, pos=({}, {}, {}, {})",
            window_id, x, y, width, height
        );
        if let Err(err) = send_ipc_message(&IpcMessage::RegisterDockSlot {
            window_id,
            x,
            y,
            width,
            height,
            dock_output: dock_secondary_output().map(str::to_string),
        }) {
            warn!(
                "No se pudo enviar RegisterDockSlot (id={}) por IPC: {}",
                window_id, err
            );
        }
    }
}

fn resolve_graft_app_icon_and_name(app_id: &str) -> (String, String) {
    match app_id.trim() {
        "dev.malus.Branches" => ("dev.malus.Branches".to_string(), "Branches".to_string()),
        "dev.malus.Terminal" => ("dev.malus.Terminal".to_string(), "Terminal".to_string()),
        "dev.malus.Settings" => (
            "dev.malus.Settings".to_string(),
            t("dock.app_system_settings").to_string(),
        ),
        "dev.malus.Passwords" => ("dev.malus.Passwords".to_string(), "Passwords".to_string()),
        "firefox" => ("firefox".to_string(), "Firefox".to_string()),
        "chromium" | "google-chrome" | "web-browser" => {
            ("web-browser".to_string(), "Web".to_string())
        }
        other => {
            let short = other
                .rsplit('.')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("App");
            (other.to_string(), short.to_string())
        }
    }
}

fn render_graft_offer_in_dock(
    graft_revealer: &gtk4::Revealer,
    graft_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    window: &ApplicationWindow,
    dock_root: &GtkBox,
    dock_bar: &Overlay,
    offer: Option<malus_de_common::graft::RemoteGraftOffer>,
) {
    while let Some(child) = graft_box.first_child() {
        graft_box.remove(&child);
    }

    let Some(offer) = offer else {
        graft_revealer.set_reveal_child(false);
        graft_revealer.set_visible(false);
        queue_dock_resize(window, dock_root, dock_bar);
        return;
    };

    let cfg = dock_config.borrow();
    let icon_size = cfg.icon_size as i32;
    let pos = cfg.position;
    let is_horizontal = pos == DockPosition::Bottom;
    drop(cfg);

    let sep = Separator::new(if is_horizontal {
        Orientation::Vertical
    } else {
        Orientation::Horizontal
    });
    sep.add_css_class("dock-separator");
    sep.set_halign(gtk4::Align::Fill);
    sep.set_valign(if is_horizontal {
        gtk4::Align::End
    } else {
        gtk4::Align::Center
    });
    graft_box.append(&sep);

    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box"])
        .spacing(0)
        .valign(gtk4::Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);

    let btn = Button::builder()
        .css_classes(["dock-item-btn", "dock-graft-btn"])
        .focusable(false)
        .valign(gtk4::Align::End)
        .build();

    let (icon_name, app_display) = resolve_graft_app_icon_and_name(&offer.activity.app_id);
    let img = Image::builder()
        .icon_name(&icon_name)
        .pixel_size(icon_size)
        .css_classes(["dock-primary-icon"])
        .valign(gtk4::Align::End)
        .build();
    let icon_overlay = create_magnifiable_icon(&img, icon_size, DockIconRenderMode::RawNative);

    // Distintivo de dispositivo origen en la esquina inferior derecha.
    let badge_icon = if offer.device_type.eq_ignore_ascii_case("mobile") {
        "phone-symbolic"
    } else {
        "computer-symbolic"
    };
    let badge = Image::builder()
        .icon_name(badge_icon)
        .pixel_size(13)
        .css_classes(["dock-graft-badge"])
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::End)
        .margin_end(2)
        .margin_bottom(2)
        .build();
    icon_overlay.add_overlay(&badge);
    btn.set_child(Some(&icon_overlay));

    let label_with_title = if offer.activity.title.trim().is_empty() {
        app_display
    } else {
        let short_title: String = offer.activity.title.chars().take(36).collect();
        format!("{app_display} · {short_title}")
    };
    let tooltip_text = malus_de_common::i18n::tf(
        "dock.graft_from_fmt",
        &[("app", &label_with_title), ("device", &offer.device_alias)],
    );
    let tip = attach_dock_hover_tooltip(&btn, &tooltip_text);
    let fp = offer.device_fingerprint.clone();
    btn.connect_clicked(move |_| {
        tip.popdown();
        let fp_call = fp.clone();
        std::thread::spawn(move || {
            if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
                let _ = conn.call_sync(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    "org.malus_de.Link",
                    "ActivateRemoteGraft",
                    Some(&(fp_call,).to_variant()),
                    Some(glib::VariantTy::new("(bs)").unwrap()),
                    gio::DBusCallFlags::NONE,
                    15_000,
                    gio::Cancellable::NONE,
                );
            }
        });
    });

    item_container.append(&btn);
    apply_dock_item_geometry(&item_container, pos);
    graft_box.append(&item_container);

    graft_revealer.set_visible(true);
    graft_revealer.set_reveal_child(true);
    queue_dock_resize(window, dock_root, dock_bar);
}

fn start_graft_offer_listener(
    graft_revealer: gtk4::Revealer,
    graft_box: GtkBox,
    dock_config: Rc<RefCell<DockConfig>>,
    window: ApplicationWindow,
    dock_root: GtkBox,
    dock_bar: Overlay,
) {
    let parse_offer = |json: &str| -> Option<malus_de_common::graft::RemoteGraftOffer> {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return None;
        }
        let offer: malus_de_common::graft::RemoteGraftOffer = serde_json::from_str(trimmed).ok()?;
        offer.activity.validate().ok()?;
        Some(offer)
    };

    // 1. Consulta inicial sin bloquear el arranque del Dock.
    {
        let (tx, rx) = async_channel::bounded::<String>(1);
        std::thread::spawn(move || {
            let json = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
                .ok()
                .and_then(|conn| {
                    conn.call_sync(
                        Some("org.malus_de.Link"),
                        "/org/malus_de/Link",
                        "org.malus_de.Link",
                        "GetRemoteGraftOfferJson",
                        None,
                        Some(glib::VariantTy::new("(s)").unwrap()),
                        gio::DBusCallFlags::NONE,
                        2000,
                        gio::Cancellable::NONE,
                    )
                    .ok()
                })
                .and_then(|v| v.get::<(String,)>())
                .map(|(s,)| s)
                .unwrap_or_default();
            let _ = tx.send_blocking(json);
        });
        let (rev, gbox, cfg, win, root, bar) = (
            graft_revealer.clone(),
            graft_box.clone(),
            dock_config.clone(),
            window.clone(),
            dock_root.clone(),
            dock_bar.clone(),
        );
        glib::spawn_future_local(async move {
            if let Ok(json) = rx.recv().await {
                if let Some(offer) = parse_offer(&json) {
                    render_graft_offer_in_dock(&rev, &gbox, &cfg, &win, &root, &bar, Some(offer));
                }
            }
        });
    }

    // 2. Suscripción reactiva a la señal D-Bus `GraftOfferChanged` sobre el bucle principal GLib.
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let sub = conn.signal_subscribe(
            Some("org.malus_de.Link"),
            Some("org.malus_de.Link"),
            Some("GraftOfferChanged"),
            Some("/org/malus_de/Link"),
            None,
            gio::DBusSignalFlags::NONE,
            move |_conn, _sender, _path, _iface, _signal, params| {
                let json = params.get::<(String,)>().map(|(s,)| s).unwrap_or_default();
                let offer = parse_offer(&json);
                render_graft_offer_in_dock(
                    &graft_revealer,
                    &graft_box,
                    &dock_config,
                    &window,
                    &dock_root,
                    &dock_bar,
                    offer,
                );
            },
        );
        // Mantener viva la suscripción durante toda la sesión del Dock.
        std::mem::forget(sub);
    }
}

fn create_trash_item(icon_size: i32) -> (GtkBox, Image) {
    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box"])
        .spacing(0)
        .valign(gtk4::Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);

    let btn = Button::builder()
        .css_classes(["dock-item-btn", "dock-trash-btn"])
        .focusable(false)
        .valign(gtk4::Align::End)
        .build();

    let trash_icon_name = if check_trash_full() {
        "user-trash-full"
    } else {
        "user-trash"
    };

    let trash_img = Image::builder()
        .icon_name(trash_icon_name)
        .pixel_size(icon_size)
        .css_classes(["dock-trash-icon", "dock-primary-icon"])
        .valign(gtk4::Align::End)
        .build();
    let trash_overlay =
        create_magnifiable_icon(&trash_img, icon_size, DockIconRenderMode::RawNative);
    btn.set_child(Some(&trash_overlay));

    let trash_tooltip = attach_dock_hover_tooltip(&btn, t("dock.trash"));
    let tip_click = trash_tooltip.clone();
    btn.connect_clicked(move |_| {
        tip_click.popdown();
        spawn_dock_app("Branches", "malus-de-branches", &["trash:///"]);
    });

    // Menú Popover de Clic Derecho para la Papelera (estilo macOS Tahoe)
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Top)
        .build();
    apply_popover_dock_placement(&popover, DOCK_CURRENT_POSITION.get());

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();

    let btn_open = make_dock_menu_button(t("dock.trash_open"), false);
    let p_open = popover.clone();
    btn_open.connect_clicked(move |_| {
        p_open.popdown();
        spawn_dock_app("Branches", "malus-de-branches", &["trash:///"]);
    });

    let btn_empty = make_dock_menu_button(t("dock.trash_empty"), false);
    let img_clone = trash_img.clone();
    let popover_clone = popover.clone();
    btn_empty.connect_clicked(move |_| {
        info!("🗑️ Vaciando papelera...");
        let _ = Command::new("gio").args(["trash", "--empty"]).status();
        img_clone.set_icon_name(Some("user-trash"));
        popover_clone.popdown();
    });

    menu_box.append(&btn_open);
    append_dock_menu_separator(&menu_box);
    menu_box.append(&btn_empty);
    let tail_anchor_cell = Rc::new(Cell::new(DockPopoverTailAnchor::Center));
    let popover_surface = create_popover_surface(
        &menu_box,
        Some(btn.upcast_ref()),
        Some(tail_anchor_cell.clone()),
    );
    popover.set_child(Some(&popover_surface));
    attach_popover_to_anchor(&btn, &popover);
    apply_dock_popover_body_input_region(&popover);
    attach_dock_menu_keyboard_nav(&popover, &menu_box);
    let btn_show = btn.clone();
    let surf_show = popover_surface.clone();
    let menu_box_show = menu_box.clone();
    popover.connect_show(move |_| {
        DOCK_CONTEXT_MENU_OPEN.set(true);
        hide_active_hover_tooltip();
        btn_show.add_css_class("dock-menu-open");
        if DOCK_KBD_NAV_ACTIVE.get() {
            focus_first_item_in_menu_box(&menu_box_show);
        }
        let surf_idle = surf_show.clone();
        glib::idle_add_local_once(move || {
            queue_dock_icon_backgrounds(surf_idle.upcast_ref());
            surf_idle.queue_draw();
        });
    });
    let btn_closed = btn.clone();
    popover.connect_closed(move |_| {
        DOCK_CONTEXT_MENU_OPEN.set(false);
        btn_closed.remove_css_class("dock-menu-open");
        notify_dock_context_menu_closed();
    });

    let open_trash_menu: Rc<dyn Fn()> = {
        let p = popover.clone();
        let tip_rc = trash_tooltip.clone();
        let btn_rc = btn.clone();
        let tail_rc = tail_anchor_cell.clone();
        Rc::new(move || {
            tip_rc.popdown();
            hide_active_hover_tooltip();
            DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = DOCK_CURRENT_POSITION.get();
            let extra_px = dock_button_zoom_extra_px(&btn_rc, pos);
            apply_dock_popover_placement(
                &p,
                &tail_rc,
                pos,
                DockPopoverEdgeAlign::End,
                extra_px,
                &btn_rc,
            );
            p.popup();
        })
    };
    register_dock_context_menu_opener(&btn, open_trash_menu.clone());

    let right_click = GestureClick::new();
    right_click.set_button(3);
    let open_trash_rc = open_trash_menu.clone();
    right_click.connect_pressed(move |_, _, _, _| {
        open_trash_rc();
    });
    btn.add_controller(right_click);

    item_container.append(&btn);

    let spacer = Label::builder()
        .label("●")
        .css_classes(["dock-indicator"])
        .opacity(0.0)
        .valign(gtk4::Align::End)
        .build();
    item_container.append(&spacer);
    apply_dock_item_geometry(&item_container, DOCK_CURRENT_POSITION.get());

    (item_container, trash_img)
}

fn is_dock_item_running(running_cache: &Rc<RefCell<Vec<String>>>, app_cfg: &DockAppConfig) -> bool {
    find_matching_running_app(&running_cache.borrow(), &app_cfg.matchers, &app_cfg.name).is_some()
}

fn is_branches_dock_app(app_cfg: &DockAppConfig) -> bool {
    app_cfg.command.contains("malus-de-branches")
        || app_cfg.name.eq_ignore_ascii_case("branches")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.branches")
                || m.eq_ignore_ascii_case("malus-de-branches")
        })
}

fn resolve_dock_user_dir(
    home: &std::path::Path,
    xdg_key: &str,
    es_name: &str,
    en_name: &str,
) -> std::path::PathBuf {
    let config_file = home.join(".config/user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(config_file) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix(xdg_key) {
                if let Some(val) = rest.trim().strip_prefix('=') {
                    let unquoted = val.trim().trim_matches('"');
                    let expanded = unquoted.replace("$HOME", &home.to_string_lossy());
                    let path = std::path::PathBuf::from(expanded);
                    if path.is_dir() {
                        return path;
                    }
                }
            }
        }
    }
    let es = home.join(es_name);
    if es.is_dir() {
        return es;
    }
    let en = home.join(en_name);
    if en.is_dir() {
        return en;
    }
    es
}

fn collect_branches_dock_places() -> Vec<(String, String)> {
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/"));
    let username = home
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "home".to_string());

    let mut places: Vec<(String, String)> = vec![
        (
            t("dock.branches_applications").to_string(),
            "applications://".to_string(),
        ),
        (username, home.to_string_lossy().into_owned()),
        (
            t("dock.branches_this_computer").to_string(),
            "/".to_string(),
        ),
        (
            t("dock.branches_recents").to_string(),
            "recents://".to_string(),
        ),
    ];

    for (label_key, xdg_key, es_name, en_name) in [
        ("dock.branches_downloads", "XDG_DOWNLOAD_DIR", "Descargas", "Downloads"),
        ("dock.branches_documents", "XDG_DOCUMENTS_DIR", "Documentos", "Documents"),
        ("dock.branches_desktop", "XDG_DESKTOP_DIR", "Escritorio", "Desktop"),
        ("dock.branches_pictures", "XDG_PICTURES_DIR", "Imágenes", "Pictures"),
    ] {
        let dir = resolve_dock_user_dir(&home, xdg_key, es_name, en_name);
        if dir.is_dir() {
            places.push((t(label_key).to_string(), dir.to_string_lossy().into_owned()));
        }
    }

    places.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    places
}

fn make_dock_submenu_trigger_button(label: &str) -> Button {
    let btn = Button::builder()
        .has_frame(false)
        .css_classes(["popover-menu-item", "malus-squircle-menu-item"])
        .build();
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_top(3)
        .margin_bottom(3)
        .margin_start(8)
        .margin_end(8)
        .build();
    let lbl = Label::builder()
        .label(label)
        .xalign(0.0)
        .hexpand(true)
        .build();
    let chev = Label::builder()
        .label("›")
        .css_classes(["dock-submenu-chevron"])
        .build();
    row.append(&lbl);
    row.append(&chev);
    btn.set_child(Some(&row));
    attach_squircle_menu_hover_for_folder(&btn);
    btn
}

/// Adjunta al separador del Dock el menú contextual estilo macOS Tahoe:
/// Activar/Desactivar ocultación, Activar/Desactivar ampliación, submenús laterales
/// «Posición en la pantalla ›» y «Minimizar usando ›», y «Configuración del Dock…».
fn attach_dock_separator_context_menu(
    sep_hit: &GtkBox,
    dock_config: Rc<RefCell<DockConfig>>,
) {
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Top)
        .build();
    apply_popover_dock_placement(&popover, DOCK_CURRENT_POSITION.get());

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    let tail_anchor_cell = Rc::new(Cell::new(DockPopoverTailAnchor::Center));
    let popover_surface = create_popover_surface(
        &menu_box,
        Some(sep_hit.upcast_ref()),
        Some(tail_anchor_cell.clone()),
    );
    popover.set_child(Some(&popover_surface));
    attach_popover_to_anchor(sep_hit, &popover);
    apply_dock_popover_body_input_region(&popover);
    attach_dock_menu_keyboard_nav(&popover, &menu_box);

    let active_submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));

    let rebuild_menu: Rc<dyn Fn()> = {
        let menu_box_c = menu_box.clone();
        let pop_c = popover.clone();
        let _cfg_c = dock_config;
        let subs_c = active_submenus.clone();
        Rc::new(move || {
            for sub in subs_c.borrow_mut().drain(..) {
                if sub.is_visible() {
                    sub.popdown();
                }
                sub.unparent();
            }
            while let Some(child) = menu_box_c.first_child() {
                menu_box_c.remove(&child);
            }
            menu_box_c.set_size_request(214, -1);

            let snapshot = DockConfig::load_or_create_default();

            let close_all_submenus = {
                let subs_hide = subs_c.clone();
                Rc::new(move |keep: Option<&Popover>| {
                    for sub in subs_hide.borrow().iter() {
                        if keep.is_some_and(|k| k == sub) {
                            continue;
                        }
                        if sub.is_visible() {
                            sub.popdown();
                        }
                    }
                })
            };

            let persist_and_reload = {
                let pop_close = pop_c.clone();
                let close_subs = close_all_submenus.clone();
                Rc::new(move |mutate: Box<dyn FnOnce(&mut DockConfig)>| {
                    let mut updated = DockConfig::load_or_create_default();
                    mutate(&mut updated);
                    let _ = updated.save();
                    // No sobreescribir `dock_config` en memoria antes de enviar `ReloadDockConfig`:
                    // el receptor IPC compara `old_cfg` con `new_cfg` para aplicar posición,
                    // auto-ocultación y ampliación exactamente igual que desde Ajustes.
                    let _ = send_ipc_message(&IpcMessage::ReloadDockConfig);
                    close_subs(None);
                    pop_close.popdown();
                })
            };

            // 1. Activar / Desactivar ocultación
            let hide_lbl = if snapshot.auto_hide {
                t("dock.sep_hide_off")
            } else {
                t("dock.sep_hide_on")
            };
            let hide_btn = make_dock_menu_button(hide_lbl, false);
            {
                let save_fn = persist_and_reload.clone();
                let next_val = !snapshot.auto_hide;
                hide_btn.connect_clicked(move |_| {
                    save_fn(Box::new(move |c| c.auto_hide = next_val));
                });
                let mot = EventControllerMotion::new();
                let close_s = close_all_submenus.clone();
                mot.connect_enter(move |_, _, _| close_s(None));
                hide_btn.add_controller(mot);
            }
            menu_box_c.append(&hide_btn);

            // 2. Activar / Desactivar ampliación
            let mag_lbl = if snapshot.magnification_enabled {
                t("dock.sep_mag_off")
            } else {
                t("dock.sep_mag_on")
            };
            let mag_btn = make_dock_menu_button(mag_lbl, false);
            {
                let save_fn = persist_and_reload.clone();
                let next_val = !snapshot.magnification_enabled;
                mag_btn.connect_clicked(move |_| {
                    save_fn(Box::new(move |c| c.magnification_enabled = next_val));
                });
                let mot = EventControllerMotion::new();
                let close_s = close_all_submenus.clone();
                mot.connect_enter(move |_, _, _| close_s(None));
                mag_btn.add_controller(mot);
            }
            menu_box_c.append(&mag_btn);

            let sub_side = if DOCK_CURRENT_POSITION.get() == DockPosition::Right {
                gtk4::PositionType::Left
            } else {
                gtk4::PositionType::Right
            };
            let sub_offset_x = if sub_side == gtk4::PositionType::Left {
                14
            } else {
                -14
            };

            // 3. Posición en la pantalla › (Izquierda / Abajo / Derecha)
            let pos_btn = make_dock_submenu_trigger_button(t("dock.sep_position"));
            let pos_sub = Popover::builder()
                .css_classes(["malus-popover-menu", "malus-dock-popover"])
                .has_arrow(false)
                .autohide(false)
                .position(sub_side)
                .build();
            pos_sub.set_offset(sub_offset_x, 0);
            let pos_sub_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .build();
            for (pos_val, key) in [
                (DockPosition::Left, "dock.sep_pos_left"),
                (DockPosition::Bottom, "dock.sep_pos_bottom"),
                (DockPosition::Right, "dock.sep_pos_right"),
            ] {
                let glyph = if snapshot.position == pos_val {
                    Some("✓")
                } else {
                    None
                };
                let item_btn = make_dock_menu_button_with_gutter(glyph, t(key), false, true);
                let save_fn = persist_and_reload.clone();
                item_btn.connect_clicked(move |_| {
                    save_fn(Box::new(move |c| c.position = pos_val));
                });
                pos_sub_box.append(&item_btn);
            }
            let pos_sub_surf = create_dock_submenu_surface(&pos_sub_box);
            pos_sub.set_child(Some(&pos_sub_surf));
            pos_sub.set_parent(&pos_btn);
            apply_dock_popover_input_region(&pos_sub, POPOVER_SUBMENU_SHADOW_GUTTER, 0);
            register_dock_submenu_for_trigger(&pos_btn, &pos_sub, &pos_sub_box);
            subs_c.borrow_mut().push(pos_sub.clone());
            {
                let open_pos_sub = {
                    let s = pos_sub.clone();
                    let close_other = close_all_submenus.clone();
                    Rc::new(move || {
                        close_other(Some(&s));
                        if !s.is_visible() {
                            s.popup();
                        }
                    })
                };
                let mot = EventControllerMotion::new();
                let open_h = open_pos_sub.clone();
                mot.connect_enter(move |_, _, _| open_h());
                pos_btn.add_controller(mot);
                pos_btn.connect_clicked(move |_| open_pos_sub());
            }
            menu_box_c.append(&pos_btn);

            // 4. Minimizar usando › (Efecto Aladino / Efecto Escala)
            let min_btn = make_dock_submenu_trigger_button(t("dock.sep_minimize_using"));
            let min_sub = Popover::builder()
                .css_classes(["malus-popover-menu", "malus-dock-popover"])
                .has_arrow(false)
                .autohide(false)
                .position(sub_side)
                .build();
            min_sub.set_offset(sub_offset_x, 0);
            let min_sub_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(1)
                .build();
            for (is_genie, key) in [
                (true, "dock.sep_minimize_genie"),
                (false, "dock.sep_minimize_scale"),
            ] {
                let glyph = if snapshot.genie_effect == is_genie {
                    Some("✓")
                } else {
                    None
                };
                let item_btn = make_dock_menu_button_with_gutter(glyph, t(key), false, true);
                let save_fn = persist_and_reload.clone();
                item_btn.connect_clicked(move |_| {
                    save_fn(Box::new(move |c| c.genie_effect = is_genie));
                });
                min_sub_box.append(&item_btn);
            }
            let min_sub_surf = create_dock_submenu_surface(&min_sub_box);
            min_sub.set_child(Some(&min_sub_surf));
            min_sub.set_parent(&min_btn);
            apply_dock_popover_input_region(&min_sub, POPOVER_SUBMENU_SHADOW_GUTTER, 0);
            register_dock_submenu_for_trigger(&min_btn, &min_sub, &min_sub_box);
            subs_c.borrow_mut().push(min_sub.clone());
            {
                let open_min_sub = {
                    let s = min_sub.clone();
                    let close_other = close_all_submenus.clone();
                    Rc::new(move || {
                        close_other(Some(&s));
                        if !s.is_visible() {
                            s.popup();
                        }
                    })
                };
                let mot = EventControllerMotion::new();
                let open_h = open_min_sub.clone();
                mot.connect_enter(move |_, _, _| open_h());
                min_btn.add_controller(mot);
                min_btn.connect_clicked(move |_| open_min_sub());
            }
            menu_box_c.append(&min_btn);

            // 5. Mostrar el Dock en la pantalla secundaria (la misma opción que en Ajustes)
            // Como «Activar/Desactivar ocultación»: el texto dice lo que hará.
            let secondary_lbl = if snapshot.show_on_secondary_displays {
                t("dock.sep_secondary_off")
            } else {
                t("dock.sep_secondary_on")
            };
            let secondary_btn = make_dock_menu_button(secondary_lbl, false);
            {
                let save_fn = persist_and_reload.clone();
                let next_val = !snapshot.show_on_secondary_displays;
                secondary_btn.connect_clicked(move |_| {
                    save_fn(Box::new(move |c| c.show_on_secondary_displays = next_val));
                });
                let mot = EventControllerMotion::new();
                let close_s = close_all_submenus.clone();
                mot.connect_enter(move |_, _, _| close_s(None));
                secondary_btn.add_controller(mot);
            }
            menu_box_c.append(&secondary_btn);

            // Separador y «Configuración del Dock…»
            append_dock_menu_separator(&menu_box_c);
            let settings_btn = make_dock_menu_button(t("dock.sep_dock_settings"), false);
            {
                let pop_s = pop_c.clone();
                let close_s = close_all_submenus.clone();
                settings_btn.connect_clicked(move |_| {
                    close_s(None);
                    pop_s.popdown();
                    let mut cmd = Command::new("malus-de-settings");
                    cmd.arg("--panel").arg("dock");
                    malus_de_common::config::apply_isolated_environment(&mut cmd);
                    let _ = cmd.spawn();
                });
                let mot = EventControllerMotion::new();
                let close_h = close_all_submenus;
                mot.connect_enter(move |_, _, _| close_h(None));
                settings_btn.add_controller(mot);
            }
            menu_box_c.append(&settings_btn);
        })
    };

    let surf_show = popover_surface.clone();
    popover.connect_show(move |_| {
        DOCK_CONTEXT_MENU_OPEN.set(true);
        hide_active_hover_tooltip();
        let surf_idle = surf_show.clone();
        glib::idle_add_local_once(move || {
            queue_dock_icon_backgrounds(surf_idle.upcast_ref());
            surf_idle.queue_draw();
        });
    });
    {
        let subs_closed = active_submenus.clone();
        popover.connect_closed(move |_| {
            for sub in subs_closed.borrow().iter() {
                if sub.is_visible() {
                    sub.popdown();
                }
            }
            DOCK_CONTEXT_MENU_OPEN.set(false);
            notify_dock_context_menu_closed();
        });
    }
    {
        let subs_unroot = active_submenus;
        sep_hit.connect_unrealize(move |_| {
            for sub in subs_unroot.borrow_mut().drain(..) {
                sub.unparent();
            }
        });
    }

    let right_click = GestureClick::new();
    right_click.set_button(3);
    {
        let pop_r = popover;
        let tail_r = tail_anchor_cell;
        let anchor_r = sep_hit.clone();
        right_click.connect_pressed(move |_, _, _, _| {
            folders::close_open_folder_stack_animated();
            hide_active_hover_tooltip();
            rebuild_menu();
            DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = DOCK_CURRENT_POSITION.get();
            apply_dock_popover_placement_for_widget(
                &pop_r,
                &tail_r,
                pos,
                DockPopoverEdgeAlign::Center,
                0,
                anchor_r.upcast_ref(),
            );
            pop_r.popup();
        });
    }
    sep_hit.add_controller(right_click);
}

fn append_dock_menu_separator(menu_box: &GtkBox) {
    let sep = Separator::new(Orientation::Horizontal);
    sep.add_css_class("popover-separator");
    menu_box.append(&sep);
}

fn should_app_icon_accept_dropped_paths(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let all_desktop = paths.iter().all(|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("desktop"))
    });
    !all_desktop
}

fn build_open_file_args_for_command(cmd: &str, paths: &[PathBuf]) -> Vec<String> {
    let parts = split_command_args(cmd);
    let base_exe = parts
        .first()
        .and_then(|exe| Path::new(exe).file_name().and_then(|n| n.to_str()))
        .unwrap_or("");
    if base_exe.eq_ignore_ascii_case("ptyxis") {
        if let Some(first) = paths.first() {
            let dir = if first.is_dir() {
                Some(first.as_path())
            } else {
                first.parent().filter(|p| !p.as_os_str().is_empty())
            };
            if let Some(dir) = dir {
                return vec!["-d".to_string(), dir.to_string_lossy().into_owned()];
            }
        }
        return Vec::new();
    }
    paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

fn open_files_with_dock_app(app_cfg: &DockAppConfig, paths: &[PathBuf]) -> bool {
    if !should_app_icon_accept_dropped_paths(paths) {
        return false;
    }
    let string_args = build_open_file_args_for_command(&app_cfg.command, paths);
    let arg_refs: Vec<&str> = string_args.iter().map(String::as_str).collect();
    info!(
        "📂 Abriendo {} archivo(s) con {} (`{}`)",
        paths.len(),
        app_cfg.name,
        app_cfg.command
    );
    spawn_dock_app(&app_cfg.name, &app_cfg.command, &arg_refs);
    true
}

fn autostart_slug_for_app(app_cfg: &DockAppConfig) -> String {
    let raw = app_cfg
        .matchers
        .first()
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            split_command_args(&app_cfg.command)
                .into_iter()
                .next()
                .and_then(|exe| {
                    Path::new(&exe)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                })
                .map(|_| app_cfg.name.as_str())
        })
        .unwrap_or(app_cfg.name.as_str());
    let mut slug = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "app".to_string()
    } else {
        trimmed.to_string()
    }
}

fn default_autostart_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("autostart");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config").join("autostart")
}

fn autostart_desktop_path_in_dir(autostart_dir: &Path, app_cfg: &DockAppConfig) -> PathBuf {
    let slug = autostart_slug_for_app(app_cfg);
    autostart_dir.join(format!("malus-dock-{slug}.desktop"))
}

fn is_app_open_at_login_in_dir(autostart_dir: &Path, app_cfg: &DockAppConfig) -> bool {
    autostart_desktop_path_in_dir(autostart_dir, app_cfg).is_file()
}

fn set_app_open_at_login_in_dir(
    autostart_dir: &Path,
    app_cfg: &DockAppConfig,
    enabled: bool,
) -> std::io::Result<()> {
    let path = autostart_desktop_path_in_dir(autostart_dir, app_cfg);
    if !enabled {
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        return Ok(());
    }
    std::fs::create_dir_all(autostart_dir)?;
    let icon_name = resolve_dock_app_icon_name(app_cfg);
    let content = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\nX-Malus-Dock-Autostart=true\n",
        app_cfg.name.replace('\n', " "),
        app_cfg.command.replace('\n', " "),
        icon_name.replace('\n', " "),
    );
    std::fs::write(&path, content)
}

fn is_app_open_at_login(app_cfg: &DockAppConfig) -> bool {
    is_app_open_at_login_in_dir(&default_autostart_dir(), app_cfg)
}

fn set_app_open_at_login(app_cfg: &DockAppConfig, enabled: bool) -> std::io::Result<()> {
    set_app_open_at_login_in_dir(&default_autostart_dir(), app_cfg, enabled)
}

fn resolve_app_show_in_branches_dir(app_cfg: &DockAppConfig) -> PathBuf {
    let mut id_candidates: Vec<String> = Vec::new();
    for matcher in &app_cfg.matchers {
        let trimmed = matcher.trim();
        if !trimmed.is_empty() {
            id_candidates.push(format!("{trimmed}.desktop"));
            id_candidates.push(format!("{}.desktop", trimmed.to_ascii_lowercase()));
        }
    }
    if !app_cfg.icon.trim().is_empty() && !app_cfg.icon.starts_with('/') {
        id_candidates.push(format!("{}.desktop", app_cfg.icon.trim()));
    }
    for cand in &id_candidates {
        if let Some(info) = gtk4::gio::DesktopAppInfo::new(cand) {
            if let Some(file) = info.filename() {
                if let Some(parent) = file.parent() {
                    if parent.is_dir() {
                        return parent.to_path_buf();
                    }
                }
            }
        }
    }

    let parts = split_command_args(&app_cfg.command);
    if let Some((exe, _)) = parts.split_first() {
        let exe_path = Path::new(exe);
        if exe_path.is_absolute() && exe_path.exists() {
            if let Some(parent) = exe_path.parent() {
                return parent.to_path_buf();
            }
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let cand = dir.join(exe);
                if cand.is_file() {
                    return dir;
                }
            }
        }
    }

    let apps_dir = PathBuf::from("/usr/share/applications");
    if apps_dir.is_dir() {
        apps_dir
    } else {
        PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".to_string()))
    }
}

fn open_windows_for_dock_app(
    app_cfg: &DockAppConfig,
    minimized_cache: &Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
) -> Vec<malus_de_common::ipc::AppSwitcherItem> {
    let mut windows: Vec<malus_de_common::ipc::AppSwitcherItem> = OPEN_WINDOWS_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .filter(|w| {
                matches_dock_app(&app_cfg.matchers, &app_cfg.name, &w.app_id)
                    || matches_dock_app(&app_cfg.matchers, &app_cfg.name, &w.title)
            })
            .cloned()
            .collect()
    });

    for min in minimized_cache.borrow().iter() {
        if window_matches_app(&app_cfg.matchers, &app_cfg.name, min)
            && !windows.iter().any(|w| w.window_id == min.window_id)
        {
            windows.push(malus_de_common::ipc::AppSwitcherItem {
                window_id: min.window_id,
                app_id: min.app_id.clone(),
                title: min.title.clone(),
                icon_name: None,
                is_minimized: true,
            });
        }
    }
    windows
}

fn resolve_app_ipc_target_id(
    app_cfg: &DockAppConfig,
    running_cache: &Rc<RefCell<Vec<String>>>,
) -> String {
    if let Some(running) =
        find_matching_running_app(&running_cache.borrow(), &app_cfg.matchers, &app_cfg.name)
    {
        return running;
    }
    if let Some(open_id) = OPEN_WINDOWS_CACHE.with(|cell| {
        cell.borrow()
            .iter()
            .find(|w| {
                matches_dock_app(&app_cfg.matchers, &app_cfg.name, &w.app_id)
                    || matches_dock_app(&app_cfg.matchers, &app_cfg.name, &w.title)
            })
            .map(|w| w.app_id.clone())
    }) {
        return open_id;
    }
    app_cfg
        .matchers
        .first()
        .cloned()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| app_cfg.name.clone())
}

#[allow(clippy::too_many_arguments)]
fn populate_branches_dock_menu_box(
    menu_box: &GtkBox,
    popover: &Popover,
    app_cfg: &DockAppConfig,
    is_running: bool,
    activate_or_spawn: &Rc<dyn Fn()>,
    minimized_cache: &Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
) {
    menu_box.set_size_request(224, -1);

    // 1. Ventanas abiertas y minimizadas de Branches
    let app_windows = open_windows_for_dock_app(app_cfg, minimized_cache);
    let active_win_id = ACTIVE_WINDOW_ID.with(Cell::get);
    if !app_windows.is_empty() {
        for win in &app_windows {
            let title = if win.title.trim().is_empty() {
                t("dock.branches_recents").to_string()
            } else {
                win.title.clone()
            };
            let glyph = if win.is_minimized {
                Some("◇")
            } else if active_win_id == Some(win.window_id) {
                Some("✓")
            } else {
                None
            };
            let btn_win = make_dock_menu_button_with_gutter(glyph, &title, false, true);
            let p_win = popover.clone();
            let win_id = win.window_id;
            let is_min = win.is_minimized;
            btn_win.connect_clicked(move |_| {
                p_win.popdown();
                if is_min {
                    let _ = send_ipc_message(&IpcMessage::AnimateRestore { window_id: win_id });
                } else {
                    let _ = send_ipc_message(&IpcMessage::SwitchToWindow { window_id: win_id });
                }
            });
            menu_box.append(&btn_win);
        }
        append_dock_menu_separator(menu_box);
    }

    // 2. Acciones principales de Branches
    for (label_key, arg) in [
        ("dock.branches_new_window", "--new-window"),
        ("dock.branches_new_smart_folder", "branches-action://smart-folder"),
        ("dock.branches_search", "branches-action://search"),
    ] {
        let btn = make_dock_menu_button_with_gutter(None, t(label_key), false, true);
        let p = popover.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            spawn_dock_app("Branches", "malus-de-branches", &[arg]);
        });
        menu_box.append(&btn);
    }

    append_dock_menu_separator(menu_box);

    // 3. Ir a la carpeta / Conectarse al servidor
    for (label_key, arg) in [
        ("dock.branches_go_to_folder", "branches-action://go-to-folder"),
        ("dock.branches_connect_server", "branches-action://connect-server"),
    ] {
        let btn = make_dock_menu_button_with_gutter(None, t(label_key), false, true);
        let p = popover.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            spawn_dock_app("Branches", "malus-de-branches", &[arg]);
        });
        menu_box.append(&btn);
    }

    append_dock_menu_separator(menu_box);

    // 4. Lugares / Carpetas favoritas (orden alfabético estilo Finder)
    for (place_label, target) in collect_branches_dock_places() {
        let btn = make_dock_menu_button_with_gutter(None, &place_label, false, true);
        let p = popover.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            spawn_dock_app("Branches", "malus-de-branches", &[target.as_str()]);
        });
        menu_box.append(&btn);
    }

    append_dock_menu_separator(menu_box);

    // 5. Mostrar todas las ventanas / Ocultar
    let btn_show_all = make_dock_menu_button_with_gutter(
        None,
        t("dock.branches_show_all_windows"),
        false,
        true,
    );
    {
        let p = popover.clone();
        let min_ids: Vec<u64> = app_windows
            .iter()
            .filter(|w| w.is_minimized)
            .map(|w| w.window_id)
            .collect();
        let act = activate_or_spawn.clone();
        btn_show_all.connect_clicked(move |_| {
            p.popdown();
            for win_id in &min_ids {
                let _ = send_ipc_message(&IpcMessage::AnimateRestore { window_id: *win_id });
            }
            if min_ids.is_empty() || is_running {
                act();
            }
        });
    }
    menu_box.append(&btn_show_all);

    let btn_hide = make_dock_menu_button_with_gutter(None, t("dock.branches_hide"), false, true);
    {
        let p = popover.clone();
        btn_hide.connect_clicked(move |_| {
            p.popdown();
            let _ = send_ipc_message(&IpcMessage::HideApp {
                app_id: "dev.malus.Branches".to_string(),
            });
        });
    }
    menu_box.append(&btn_hide);
}

#[allow(clippy::too_many_arguments)]
fn populate_dock_app_menu_box(
    menu_box: &GtkBox,
    popover: &Popover,
    active_submenus: &Rc<RefCell<Vec<Popover>>>,
    app_cfg: &DockAppConfig,
    is_pinned: bool,
    idx: usize,
    total_pinned: usize,
    is_running: bool,
    activate_or_spawn: &Rc<dyn Fn()>,
    running_cache: &Rc<RefCell<Vec<String>>>,
    minimized_cache: &Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    for sub in active_submenus.borrow_mut().drain(..) {
        if sub.is_visible() {
            sub.popdown();
        }
        sub.unparent();
    }
    while let Some(child) = menu_box.first_child() {
        menu_box.remove(&child);
    }

    if is_branches_dock_app(app_cfg) {
        populate_branches_dock_menu_box(
            menu_box,
            popover,
            app_cfg,
            is_running,
            activate_or_spawn,
            minimized_cache,
        );
        return;
    }

    let close_all_submenus: Rc<dyn Fn(Option<&Popover>)> = {
        let subs_hide = active_submenus.clone();
        Rc::new(move |keep: Option<&Popover>| {
            for sub in subs_hide.borrow().iter() {
                if keep.is_some_and(|k| k == sub) {
                    continue;
                }
                if sub.is_visible() {
                    sub.popdown();
                }
            }
        })
    };
    let attach_hover_close = |btn: &Button| {
        let mot = EventControllerMotion::new();
        let close_s = close_all_submenus.clone();
        mot.connect_enter(move |_, _, _| close_s(None));
        btn.add_controller(mot);
    };

    // 1. Ventanas abiertas y minimizadas de esta app
    let app_windows = open_windows_for_dock_app(app_cfg, minimized_cache);
    let active_win_id = ACTIVE_WINDOW_ID.with(Cell::get);
    if !app_windows.is_empty() {
        for win in &app_windows {
            let title = if win.title.trim().is_empty() {
                dock_app_display_name(app_cfg).to_string()
            } else {
                win.title.clone()
            };
            let glyph = if win.is_minimized {
                Some("◇")
            } else if active_win_id == Some(win.window_id) {
                Some("✓")
            } else {
                None
            };
            let btn_win = make_dock_menu_button_with_gutter(glyph, &title, false, true);
            let p_win = popover.clone();
            let close_win = close_all_submenus.clone();
            let win_id = win.window_id;
            let is_min = win.is_minimized;
            btn_win.connect_clicked(move |_| {
                close_win(None);
                p_win.popdown();
                if is_min {
                    let _ = send_ipc_message(&IpcMessage::AnimateRestore { window_id: win_id });
                } else {
                    let _ = send_ipc_message(&IpcMessage::SwitchToWindow { window_id: win_id });
                }
            });
            attach_hover_close(&btn_win);
            menu_box.append(&btn_win);
        }
        append_dock_menu_separator(menu_box);
    }

    // 2. Acción Abrir / Traer al frente + acciones propias de la app
    let btn_open = make_dock_menu_button(
        if is_running {
            t("dock.menu_bring_to_front")
        } else {
            t("dock.menu_open")
        },
        false,
    );
    {
        let p_open = popover.clone();
        let close_open = close_all_submenus.clone();
        let act_open = activate_or_spawn.clone();
        btn_open.connect_clicked(move |_| {
            close_open(None);
            p_open.popdown();
            act_open();
        });
        attach_hover_close(&btn_open);
    }
    menu_box.append(&btn_open);

    for (label, args) in dock_app_context_actions(app_cfg, is_running) {
        let btn_action = make_dock_menu_button(label, false);
        let p_action = popover.clone();
        let close_act = close_all_submenus.clone();
        let action_name = app_cfg.name.clone();
        let action_command = app_cfg.command.clone();
        btn_action.connect_clicked(move |_| {
            close_act(None);
            p_action.popdown();
            spawn_dock_app(&action_name, &action_command, args);
        });
        attach_hover_close(&btn_action);
        menu_box.append(&btn_action);
    }

    // 3. Submenú «Opciones ›» estilo macOS Tahoe
    append_dock_menu_separator(menu_box);

    let sub_side = if DOCK_CURRENT_POSITION.get() == DockPosition::Right {
        gtk4::PositionType::Left
    } else {
        gtk4::PositionType::Right
    };
    let sub_offset_x = if sub_side == gtk4::PositionType::Left {
        14
    } else {
        -14
    };

    let options_btn = make_dock_submenu_trigger_button(t("dock.menu_options"));
    let options_sub = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .autohide(false)
        .position(sub_side)
        .build();
    options_sub.set_offset(sub_offset_x, 0);
    let options_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();

    // 3a. Mantener en el Dock / Eliminar del Dock
    if is_pinned {
        let btn_unpin =
            make_dock_menu_button_with_gutter(None, t("dock.menu_remove_from_dock"), false, true);
        let p_unpin = popover.clone();
        let close_u = close_all_submenus.clone();
        let cfg_unpin = dock_config.clone();
        let name_unpin = app_cfg.name.clone();
        let cmd_unpin = app_cfg.command.clone();
        let on_rf_unpin = on_refresh.clone();
        btn_unpin.connect_clicked(move |_| {
            close_u(None);
            p_unpin.popdown();
            let mut cfg = cfg_unpin.borrow_mut();
            if cfg.unpin_app_entry(&name_unpin, &cmd_unpin) {
                let _ = cfg.save();
                drop(cfg);
                on_rf_unpin();
            }
        });
        options_box.append(&btn_unpin);
    } else {
        let btn_pin =
            make_dock_menu_button_with_gutter(None, t("dock.menu_keep_in_dock"), false, true);
        let p_pin = popover.clone();
        let close_p = close_all_submenus.clone();
        let cfg_pin = dock_config.clone();
        let app_to_pin = app_cfg.clone();
        let on_rf_pin = on_refresh.clone();
        btn_pin.connect_clicked(move |_| {
            close_p(None);
            p_pin.popdown();
            let mut cfg = cfg_pin.borrow_mut();
            if cfg.pin_app(app_to_pin.clone()) {
                let _ = cfg.save();
                drop(cfg);
                on_rf_pin();
            }
        });
        options_box.append(&btn_pin);
    }

    // 3b. Abrir al iniciar sesión (XDG autostart)
    let open_at_login_enabled = is_app_open_at_login(app_cfg);
    let btn_autostart = make_dock_menu_button_with_gutter(
        if open_at_login_enabled { Some("✓") } else { None },
        t("dock.menu_open_at_login"),
        false,
        true,
    );
    {
        let p_auto = popover.clone();
        let close_a = close_all_submenus.clone();
        let app_auto = app_cfg.clone();
        let next_enabled = !open_at_login_enabled;
        btn_autostart.connect_clicked(move |_| {
            close_a(None);
            p_auto.popdown();
            if let Err(err) = set_app_open_at_login(&app_auto, next_enabled) {
                warn!(
                    "No se pudo actualizar autostart para {}: {}",
                    app_auto.name, err
                );
            }
        });
    }
    options_box.append(&btn_autostart);

    // 3c. Mostrar en Branches
    let btn_show_branches =
        make_dock_menu_button_with_gutter(None, t("dock.menu_show_in_branches"), false, true);
    {
        let p_br = popover.clone();
        let close_b = close_all_submenus.clone();
        let app_br = app_cfg.clone();
        btn_show_branches.connect_clicked(move |_| {
            close_b(None);
            p_br.popdown();
            let target_dir = resolve_app_show_in_branches_dir(&app_br);
            let arg = target_dir.to_string_lossy().into_owned();
            spawn_dock_app("Branches", "malus-de-branches", &[arg.as_str()]);
        });
    }
    options_box.append(&btn_show_branches);

    // 3d. Reordenar dentro del Dock si está fijada
    if is_pinned && (idx > 0 || idx + 1 < total_pinned) {
        append_dock_menu_separator(&options_box);
        if idx > 0 {
            let btn_move_left =
                make_dock_menu_button_with_gutter(None, t("dock.menu_move_left"), false, true);
            let p_mv_l = popover.clone();
            let close_l = close_all_submenus.clone();
            let cfg_mv_l = dock_config.clone();
            let on_rf_mv_l = on_refresh.clone();
            btn_move_left.connect_clicked(move |_| {
                close_l(None);
                p_mv_l.popdown();
                let mut cfg = cfg_mv_l.borrow_mut();
                if cfg.move_app(idx, idx - 1) {
                    let _ = cfg.save();
                    drop(cfg);
                    on_rf_mv_l();
                }
            });
            options_box.append(&btn_move_left);
        }
        if idx + 1 < total_pinned {
            let btn_move_right =
                make_dock_menu_button_with_gutter(None, t("dock.menu_move_right"), false, true);
            let p_mv_r = popover.clone();
            let close_r = close_all_submenus.clone();
            let cfg_mv_r = dock_config.clone();
            let on_rf_mv_r = on_refresh.clone();
            btn_move_right.connect_clicked(move |_| {
                close_r(None);
                p_mv_r.popdown();
                let mut cfg = cfg_mv_r.borrow_mut();
                if cfg.move_app(idx, idx + 1) {
                    let _ = cfg.save();
                    drop(cfg);
                    on_rf_mv_r();
                }
            });
            options_box.append(&btn_move_right);
        }
    }

    let options_sub_surf = create_dock_submenu_surface(&options_box);
    options_sub.set_child(Some(&options_sub_surf));
    options_sub.set_parent(&options_btn);
    apply_dock_popover_input_region(&options_sub, POPOVER_SUBMENU_SHADOW_GUTTER, 0);
    register_dock_submenu_for_trigger(&options_btn, &options_sub, &options_box);
    active_submenus.borrow_mut().push(options_sub.clone());
    {
        let open_opt_sub = {
            let s = options_sub.clone();
            let close_other = close_all_submenus.clone();
            Rc::new(move || {
                close_other(Some(&s));
                if !s.is_visible() {
                    s.popup();
                }
            })
        };
        let mot = EventControllerMotion::new();
        let open_h = open_opt_sub.clone();
        mot.connect_enter(move |_, _, _| open_h());
        options_btn.add_controller(mot);
        options_btn.connect_clicked(move |_| open_opt_sub());
    }
    menu_box.append(&options_btn);

    // 3.5. Limpiar globo de notificaciones push si la app tiene contador activo
    if progress::badge_count_for_dock_app(app_cfg) > 0 {
        let btn_clear_badge = make_dock_menu_button(t("dock.menu_clear_badge"), false);
        let p_cb = popover.clone();
        let close_cb = close_all_submenus.clone();
        let app_cb = app_cfg.clone();
        btn_clear_badge.connect_clicked(move |_| {
            close_cb(None);
            p_cb.popdown();
            progress::clear_push_badges_for_dock_app(&app_cb);
        });
        attach_hover_close(&btn_clear_badge);
        menu_box.append(&btn_clear_badge);
    }

    // 4. Ocultar, Salir y Forzar salida si está en ejecución
    if is_running {
        append_dock_menu_separator(menu_box);
        let ipc_target_id = resolve_app_ipc_target_id(app_cfg, running_cache);

        let btn_hide = make_dock_menu_button(t("dock.menu_hide"), false);
        {
            let p_hide = popover.clone();
            let close_h = close_all_submenus.clone();
            let target_hide = ipc_target_id.clone();
            btn_hide.connect_clicked(move |_| {
                close_h(None);
                p_hide.popdown();
                let _ = send_ipc_message(&IpcMessage::HideApp {
                    app_id: target_hide.clone(),
                });
            });
            attach_hover_close(&btn_hide);
        }
        menu_box.append(&btn_hide);

        let btn_quit = make_dock_menu_button(t("dock.menu_quit"), false);
        {
            let p_quit = popover.clone();
            let close_q = close_all_submenus.clone();
            let target_quit = ipc_target_id;
            btn_quit.connect_clicked(move |_| {
                close_q(None);
                p_quit.popdown();
                let _ = send_ipc_message(&IpcMessage::QuitApp {
                    app_id: target_quit.clone(),
                });
            });
            attach_hover_close(&btn_quit);
        }
        menu_box.append(&btn_quit);

        let btn_force_quit = make_dock_menu_button(t("dock.menu_force_quit"), true);
        let p_fq = popover.clone();
        let close_fq = close_all_submenus;
        let matchers_fq = app_cfg.matchers.clone();
        let cmd_fq = app_cfg.command.clone();
        let app_name_fq = app_cfg.name.clone();
        btn_force_quit.connect_clicked(move |_| {
            close_fq(None);
            p_fq.popdown();
            info!("🛑 Forzando salida de {}", app_name_fq);
            for m in &matchers_fq {
                let pattern = m.trim();
                if pattern.len() < 3
                    || pattern.starts_with('-')
                    || !pattern
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                {
                    continue;
                }
                let _ = Command::new("pkill").args(["-x", "--", pattern]).status();
            }
            let parts = split_command_args(&cmd_fq);
            if let Some((exe, _)) = parts.split_first() {
                if let Some(base) = std::path::Path::new(exe).file_name().and_then(|n| n.to_str())
                {
                    if !base.is_empty() && !base.starts_with('-') {
                        let _ = Command::new("killall").args(["--", base]).status();
                    }
                }
            }
        });
        {
            let mot = EventControllerMotion::new();
            let subs_fq = active_submenus.clone();
            mot.connect_enter(move |_, _, _| {
                for sub in subs_fq.borrow().iter() {
                    if sub.is_visible() {
                        sub.popdown();
                    }
                }
            });
            btn_force_quit.add_controller(mot);
        }
        menu_box.append(&btn_force_quit);
    }
}

fn resolve_dock_app_icon_name(app_cfg: &DockAppConfig) -> &str {
    let is_branches = app_cfg.command.contains("malus-de-branches")
        || app_cfg.name.eq_ignore_ascii_case("branches")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.branches")
                || m.eq_ignore_ascii_case("malus-de-branches")
        });
    let is_malus_terminal = app_cfg.command.contains("malus-de-terminal")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.terminal")
                || m.eq_ignore_ascii_case("malus-de-terminal")
        });
    let is_malus_clipboard = app_cfg.command.contains("malus-de-clipboard")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.clipboard")
                || m.eq_ignore_ascii_case("malus-de-clipboard")
        });
    let is_malus_settings = app_cfg.command.contains("malus-de-settings")
        || app_cfg.matchers.iter().any(|m| {
            m.eq_ignore_ascii_case("dev.malus.settings")
                || m.eq_ignore_ascii_case("malus-de-settings")
        });
    match app_cfg.icon.as_str() {
        "system-file-manager" => "dev.malus.Branches",
        "org.gnome.Nautilus" if is_branches => "dev.malus.Branches",
        "utilities-terminal" | "org.gnome.Ptyxis" | "" if is_malus_terminal => "dev.malus.Terminal",
        "edit-paste" | "" if is_malus_clipboard => "dev.malus.Clipboard",
        "preferences-system" | "" if is_malus_settings => "dev.malus.Settings",
        "utilities-terminal" => "org.gnome.Ptyxis",
        "accessories-text-editor" => "org.gnome.TextEditor",
        "" => "application-x-executable",
        icon_name => icon_name,
    }
}

fn create_dock_item(
    app_cfg: &DockAppConfig,
    is_pinned: bool,
    idx: usize,
    total_pinned: usize,
    icon_size: i32,
    is_running: bool,
    running_cache: Rc<RefCell<Vec<String>>>,
    active_app_cache: Rc<RefCell<Vec<String>>>,
    minimized_cache: Rc<RefCell<Vec<malus_de_common::ipc::MinimizedWindowInfo>>>,
    dock_config: Rc<RefCell<DockConfig>>,
    on_refresh: Rc<dyn Fn()>,
) -> (GtkBox, Label) {
    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box"])
        .spacing(0)
        .valign(gtk4::Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);

    let btn = Button::builder()
        .css_classes(["dock-item-btn"])
        .focusable(false)
        .valign(gtk4::Align::End)
        .build();
    btn.set_overflow(gtk4::Overflow::Visible);

    let icon_name = resolve_dock_app_icon_name(app_cfg);
    let icon = if icon_name.starts_with('/') && std::path::Path::new(icon_name).is_file() {
        Image::builder()
            .file(icon_name)
            .pixel_size(icon_size)
            .css_classes(["dock-primary-icon"])
            .valign(gtk4::Align::End)
            .build()
    } else {
        let probe = Image::builder()
            .icon_name(icon_name)
            .pixel_size(icon_size)
            .css_classes(["dock-primary-icon"])
            .valign(gtk4::Align::End)
            .build();
        let prefer_direct_file = icon_name.starts_with("dev.malus.");
        let has_themed = !prefer_direct_file
            && gtk4::IconTheme::for_display(&probe.display()).has_icon(icon_name);
        if has_themed {
            probe
        } else if let Some(path) = resolve_icon_file_path(icon_name, &probe, icon_size) {
            Image::builder()
                .file(path.to_string_lossy().as_ref())
                .pixel_size(icon_size)
                .css_classes(["dock-primary-icon"])
                .valign(gtk4::Align::End)
                .build()
        } else if gtk4::IconTheme::for_display(&probe.display()).has_icon(icon_name) {
            probe
        } else {
            probe.set_icon_name(Some("application-x-executable"));
            probe
        }
    };
    let render_mode =
        resolve_dock_icon_render_mode(app_cfg.icon_appearance, icon_name, &icon, icon_size);
    if matches!(render_mode, DockIconRenderMode::ContainerBackdrop) {
        icon.add_css_class("dock-icon-inset");
        icon.set_pixel_size((icon_size - 10).max(1));
        icon.set_margin_bottom(5);
    }
    let icon_container = create_magnifiable_icon(&icon, icon_size, render_mode);
    progress::attach_download_progress_overlay(&icon_container, app_cfg, icon_size);
    btn.set_child(Some(&icon_container));
    icon_container.add_css_class("dock-bounce-target");
    let animation_id = Rc::new(Cell::new(0_u64));
    let cmd = app_cfg.command.clone();
    let name = app_cfg.name.clone();
    let matchers = app_cfg.matchers.clone();
    let cache = running_cache;

    let activate_or_spawn: Rc<dyn Fn()> = {
        let cmd = cmd.clone();
        let name = name.clone();
        let matchers = matchers.clone();
        let app_cfg_click = app_cfg.clone();
        let cache = cache.clone();
        let active_app_cache = active_app_cache.clone();
        let minimized_cache = minimized_cache.clone();
        let icon_container = icon_container.clone().upcast::<gtk4::Widget>();
        let animation_id = animation_id.clone();
        let dock_config_click = dock_config.clone();
        Rc::new(move || {
            progress::clear_push_badges_for_dock_app(&app_cfg_click);
            let has_minimized_for_app = minimized_cache
                .borrow()
                .iter()
                .any(|w| window_matches_app(&matchers, &name, w));

            let active_app_matches = active_app_cache
                .borrow()
                .iter()
                .any(|identity| matches_dock_app(&matchers, &name, identity));
            if active_app_matches && !has_minimized_for_app {
                info!("{} ya tiene el foco; no se envía acción de dock", name);
                return;
            }

            let running = cache.borrow();
            let matched_running = find_matching_running_app(&running, &matchers, &name);
            drop(running);

            if let Some(running_id) = matched_running.or_else(|| has_minimized_for_app.then(|| name.clone())) {
                info!(
                    "App ya en ejecución, enviando IPC ActivateApp para {}",
                    name
                );
                let _ = send_ipc_message(&IpcMessage::ActivateApp { app_id: running_id });
                return;
            }

            if dock_config_click.borrow().animate_opening {
                bounce_dock_icon(
                    &icon_container,
                    animation_id.clone(),
                    Some(cache.clone()),
                    matchers.clone(),
                );
            }
            info!("Lanzando aplicación desde Dock: {} (`{}`)", name, cmd);
            spawn_dock_app(&name, &cmd, &[]);
        })
    };

    // Popover píldora con cola curva al pasar el cursor (nombre de la app estilo macOS Tahoe)
    let hover_tooltip = attach_dock_hover_tooltip(&btn, dock_app_display_name(app_cfg));

    let act_click = activate_or_spawn.clone();
    let tip_click = hover_tooltip.clone();
    btn.connect_clicked(move |_| {
        tip_click.popdown();
        act_click();
    });

    // Menú Popover de Clic Derecho (macOS Tahoe Context Menu)
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu", "malus-dock-popover"])
        .has_arrow(false)
        .position(gtk4::PositionType::Top)
        .build();
    apply_popover_dock_placement(&popover, DOCK_CURRENT_POSITION.get());

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();

    let active_submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));
    let app_cfg_menu = app_cfg.clone();
    populate_dock_app_menu_box(
        &menu_box,
        &popover,
        &active_submenus,
        &app_cfg_menu,
        is_pinned,
        idx,
        total_pinned,
        is_running,
        &activate_or_spawn,
        &cache,
        &minimized_cache,
        &dock_config,
        &on_refresh,
    );

    let tail_anchor_cell = Rc::new(Cell::new(DockPopoverTailAnchor::Center));
    let popover_surface = create_popover_surface(
        &menu_box,
        Some(btn.upcast_ref()),
        Some(tail_anchor_cell.clone()),
    );
    popover.set_child(Some(&popover_surface));
    attach_popover_to_anchor(&btn, &popover);
    apply_dock_popover_body_input_region(&popover);
    attach_dock_menu_keyboard_nav(&popover, &menu_box);
    let btn_show = btn.clone();
    let surf_show = popover_surface.clone();
    let menu_box_show = menu_box.clone();
    popover.connect_show(move |_| {
        DOCK_CONTEXT_MENU_OPEN.set(true);
        hide_active_hover_tooltip();
        btn_show.add_css_class("dock-menu-open");
        if DOCK_KBD_NAV_ACTIVE.get() {
            focus_first_item_in_menu_box(&menu_box_show);
        }
        let surf_idle = surf_show.clone();
        glib::idle_add_local_once(move || {
            queue_dock_icon_backgrounds(surf_idle.upcast_ref());
            surf_idle.queue_draw();
        });
    });
    let btn_closed = btn.clone();
    let subs_closed = active_submenus.clone();
    popover.connect_closed(move |_| {
        for sub in subs_closed.borrow().iter() {
            if sub.is_visible() {
                sub.popdown();
            }
        }
        DOCK_CONTEXT_MENU_OPEN.set(false);
        btn_closed.remove_css_class("dock-menu-open");
        notify_dock_context_menu_closed();
    });
    let subs_unroot = active_submenus.clone();
    btn.connect_unrealize(move |_| {
        for sub in subs_unroot.borrow_mut().drain(..) {
            if sub.is_visible() {
                sub.popdown();
            }
            sub.unparent();
        }
    });

    let open_app_menu: Rc<dyn Fn()> = {
        let p_rc = popover.clone();
        let subs_rc = active_submenus;
        let tip_rc = hover_tooltip.clone();
        let btn_rc = btn.clone();
        let menu_box_rc = menu_box.clone();
        let tail_rc = tail_anchor_cell.clone();
        let cache_rc = cache.clone();
        let min_rc = minimized_cache.clone();
        let cfg_rc = dock_config.clone();
        let on_rf_rc = on_refresh.clone();
        let act_rc = activate_or_spawn.clone();
        let app_cfg_open = app_cfg_menu.clone();
        Rc::new(move || {
            tip_rc.popdown();
            hide_active_hover_tooltip();
            DOCK_CONTEXT_MENU_OPEN.set(true);
            let live_running = is_dock_item_running(&cache_rc, &app_cfg_open);
            populate_dock_app_menu_box(
                &menu_box_rc,
                &p_rc,
                &subs_rc,
                &app_cfg_open,
                is_pinned,
                idx,
                total_pinned,
                live_running,
                &act_rc,
                &cache_rc,
                &min_rc,
                &cfg_rc,
                &on_rf_rc,
            );
            let pos = DOCK_CURRENT_POSITION.get();
            let extra_px = dock_button_zoom_extra_px(&btn_rc, pos);
            let edge_align = if is_first_dock_item(&btn_rc, is_pinned, idx) {
                DockPopoverEdgeAlign::Start
            } else {
                DockPopoverEdgeAlign::Center
            };
            apply_dock_popover_placement(&p_rc, &tail_rc, pos, edge_align, extra_px, &btn_rc);
            p_rc.popup();
        })
    };
    register_dock_context_menu_opener(&btn, open_app_menu.clone());

    // Registrar el destino de drop del botón de la app para el despacho centralizado en dock_root
    // (los lanzadores `.desktop` se dejan pasar al DropTarget de la barra para anclar apps).
    register_dock_button_drop_target(&btn, DockButtonDropTarget::App(app_cfg_menu));

    let right_click = GestureClick::new();
    right_click.set_button(3); // Clic derecho
    let open_app_rc = open_app_menu.clone();
    right_click.connect_pressed(move |_, _, _, _| {
        open_app_rc();
    });
    btn.add_controller(right_click);

    item_container.append(&btn);

    // Indicador de app en ejecución (Punto iluminado `●`)
    let show_indicator = is_running && dock_config.borrow().show_indicators;
    let indicator = Label::builder()
        .label("●")
        .css_classes(["dock-indicator"])
        .opacity(if show_indicator { 1.0 } else { 0.0 })
        .valign(gtk4::Align::End)
        .build();
    item_container.append(&indicator);
    apply_dock_item_geometry(&item_container, DOCK_CURRENT_POSITION.get());

    (item_container, indicator)
}

fn spawn_dock_app(name: &str, cmd: &str, extra_args: &[&str]) {
    let parts = split_command_args(cmd);
    if let Some((exe, args)) = parts.split_first() {
        let target_path_buf;
        let mut wrapped_target_bin: Option<&str> = None;
        let target_exe = if exe == "gnome-control-center" {
            "malus-de-settings"
        } else if let Some(wrapper) = malus_de_common::config::resolve_electron_ide_wrapper(exe) {
            wrapped_target_bin = Some(exe.as_str());
            target_path_buf = wrapper.to_string_lossy().to_string();
            &target_path_buf
        } else {
            exe.as_str()
        };
        let resolved_exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(target_exe)))
            .filter(|p| p.exists())
            .unwrap_or_else(|| std::path::PathBuf::from(target_exe));
        let mut command = Command::new(&resolved_exe);
        let filtered_args: Vec<&str> = args
            .iter()
            .map(String::as_str)
            .filter(|arg| !matches!(*arg, "%u" | "%U" | "%f" | "%F"))
            .collect();
        command.args(filtered_args).args(extra_args);
        malus_de_common::config::apply_isolated_environment(&mut command);
        if let Some(orig_exe) = wrapped_target_bin {
            command.env("MALUS_IDE_BIN", orig_exe);
        }
        match command.spawn() {
            Ok(mut child) => {
                let pid = child.id();
                info!("🚀 Proceso iniciado para {}: PID={}", name, pid);
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(err) => {
                error!(
                    "❌ Error al lanzar aplicación {} desde Dock: {:?}",
                    name, err
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::i18n::{set_language, Language};
    use std::sync::Mutex;

    static I18N_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn app(name: &str, command: &str) -> DockAppConfig {
        DockAppConfig {
            name: name.to_string(),
            icon: String::new(),
            command: command.to_string(),
            matchers: Vec::new(),
            icon_appearance: DockIconAppearance::Auto,
        }
    }

    #[test]
    fn brave_has_incognito_action() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        set_language(Language::Es);
        assert_eq!(
            dock_app_context_actions(&app("Brave", "brave-browser"), false),
            vec![("Abrir en modo incógnito", &["--incognito"][..])]
        );
        set_language(Language::En);
        assert_eq!(
            dock_app_context_actions(&app("Brave", "brave-browser"), false),
            vec![("New Incognito Window", &["--incognito"][..])]
        );
    }

    #[test]
    fn code_editors_have_empty_window_action() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        for app_item in [
            app("Visual Studio Code", "code"),
            app("Antigravity", "antigravity"),
        ] {
            set_language(Language::Es);
            assert_eq!(
                dock_app_context_actions(&app_item, false),
                vec![("Abrir nueva ventana vacía", &["--new-window"][..])]
            );
            set_language(Language::En);
            assert_eq!(
                dock_app_context_actions(&app_item, false),
                vec![("New Empty Window", &["--new-window"][..])]
            );
        }
    }

    #[test]
    fn nautilus_has_new_window_action() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        set_language(Language::Es);
        assert_eq!(
            dock_app_context_actions(&app("Archivos", "nautilus"), false),
            vec![("Abrir nueva ventana", &["--new-window"][..])]
        );
        set_language(Language::En);
        assert_eq!(
            dock_app_context_actions(&app("Archivos", "nautilus"), false),
            vec![("New Window", &["--new-window"][..])]
        );
    }

    #[test]
    fn branches_has_new_window_action_when_running() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        let branches = app("Branches", "malus-de-branches");
        assert!(dock_app_context_actions(&branches, false).is_empty());
        set_language(Language::Es);
        assert_eq!(
            dock_app_context_actions(&branches, true),
            vec![("Abrir nueva ventana", &["--new-window"][..])]
        );
        set_language(Language::En);
        assert_eq!(
            dock_app_context_actions(&branches, true),
            vec![("New Window", &["--new-window"][..])]
        );
    }

    #[test]
    fn is_dock_item_running_tracks_live_running_cache() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        set_language(Language::Es);
        let branches = DockAppConfig {
            name: "Branches".to_string(),
            icon: "system-file-manager".to_string(),
            command: "malus-de-branches".to_string(),
            matchers: vec!["dev.malus.Branches".to_string()],
            icon_appearance: DockIconAppearance::Auto,
        };
        let running_cache = Rc::new(RefCell::new(Vec::new()));

        assert!(!is_dock_item_running(&running_cache, &branches));
        assert!(dock_app_context_actions(
            &branches,
            is_dock_item_running(&running_cache, &branches)
        )
        .is_empty());

        running_cache
            .borrow_mut()
            .push("dev.malus.Branches".to_string());
        let live_running = is_dock_item_running(&running_cache, &branches);
        assert!(live_running);
        assert_eq!(
            dock_app_context_actions(&branches, live_running),
            vec![("Abrir nueva ventana", &["--new-window"][..])]
        );
    }

    #[test]
    fn dock_app_display_name_localizes_default_apps() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        let settings = app("Ajustes del Sistema", "malus-de-settings");
        let files = app("Archivos", "nautilus --new-window");
        let editor = app("Editor de Texto", "gnome-text-editor -s");
        let calc = app("Calculadora", "gnome-calculator");
        let custom = app("Firefox", "firefox");

        set_language(Language::Es);
        assert_eq!(dock_app_display_name(&settings), "Ajustes del Sistema");
        assert_eq!(dock_app_display_name(&files), "Archivos");
        assert_eq!(dock_app_display_name(&editor), "Editor de Texto");
        assert_eq!(dock_app_display_name(&calc), "Calculadora");
        assert_eq!(dock_app_display_name(&custom), "Firefox");

        set_language(Language::En);
        assert_eq!(dock_app_display_name(&settings), "System Settings");
        assert_eq!(dock_app_display_name(&files), "Files");
        assert_eq!(dock_app_display_name(&editor), "Text Editor");
        assert_eq!(dock_app_display_name(&calc), "Calculator");
        assert_eq!(dock_app_display_name(&custom), "Firefox");
    }

    #[test]
    fn active_app_identity_matches_dock_matchers_case_insensitively() {
        assert!(matches_dock_app(
            &["org.gnome.nautilus".to_string()],
            "Archivos",
            "org.gnome.Nautilus"
        ));
        assert!(!matches_dock_app(
            &["org.gnome.nautilus".to_string()],
            "Archivos",
            "org.gnome.Calculator"
        ));
    }

    #[test]
    fn resolves_actual_running_identity_for_branches_activation() {
        let (_name, _icon, _cmd, matchers) = resolve_desktop_app_info("dev.malus.Branches");
        let running = vec![
            "org.gnome.Ptyxis".to_string(),
            "dev.malus.Branches".to_string(),
        ];
        assert_eq!(
            find_matching_running_app(&running, &matchers, "Branches").as_deref(),
            Some("dev.malus.Branches")
        );
    }

    #[test]
    fn circular_or_freeform_alpha_icon_requires_container_backdrop() {
        let size = 64usize;
        let stride = size * 4;
        let mut pixels = vec![0u8; size * stride];
        let center = (size as f64 - 1.0) * 0.5;
        let radius = size as f64 * 0.49;

        for y in 0..size {
            for x in 0..size {
                let dx = x as f64 - center;
                let dy = y as f64 - center;
                if dx * dx + dy * dy <= radius * radius {
                    let offset = y * stride + x * 4;
                    pixels[offset] = 52;
                    pixels[offset + 1] = 120;
                    pixels[offset + 2] = 246;
                    pixels[offset + 3] = 255;
                }
            }
        }

        // Although a circle covers ~75% of the canvas (>72%), its shoulders are transparent
        // so it must NOT be treated as a pre-filled dock tile.
        assert!(
            analyze_dock_icon_pixels(&pixels, size, size, stride, 4, true).is_none(),
            "Un icono circular o con canal alfa libre debe recibir el contenedor del Dock"
        );
    }

    #[test]
    fn hollow_symbol_icon_requires_container_backdrop() {
        let size = 64usize;
        let stride = size * 4;
        let mut pixels = vec![0u8; size * stride];

        for y in 4..(size - 4) {
            for x in 4..(size - 4) {
                // Agujero transparente en el centro (como un símbolo o letra calada)
                if (24..40).contains(&x) && (24..40).contains(&y) {
                    continue;
                }
                let offset = y * stride + x * 4;
                pixels[offset] = 240;
                pixels[offset + 1] = 90;
                pixels[offset + 2] = 40;
                pixels[offset + 3] = 255;
            }
        }

        assert!(
            analyze_dock_icon_pixels(&pixels, size, size, stride, 4, true).is_none(),
            "Un icono con huecos internos transparentes debe recibir el contenedor del Dock"
        );
    }

    #[test]
    fn solid_rounded_tile_is_detected_and_corner_padded_for_squircle_clip() {
        let size = 64usize;
        let stride = size * 4;
        let mut pixels = vec![0u8; size * stride];
        let margin = 4isize;
        let corner_r = 10isize;
        let min_c = margin + corner_r;
        let max_c = (size as isize - 1 - margin) - corner_r;

        for y in margin..(size as isize - margin) {
            for x in margin..(size as isize - margin) {
                let dx = if x < min_c {
                    min_c - x
                } else if x > max_c {
                    x - max_c
                } else {
                    0
                };
                let dy = if y < min_c {
                    min_c - y
                } else if y > max_c {
                    y - max_c
                } else {
                    0
                };
                if dx * dx + dy * dy <= corner_r * corner_r {
                    let offset = (y as usize) * stride + (x as usize) * 4;
                    pixels[offset] = 38;
                    pixels[offset + 1] = 162;
                    pixels[offset + 2] = 105;
                    pixels[offset + 3] = 255;
                }
            }
        }

        let mut surface = analyze_dock_icon_pixels(&pixels, size, size, stride, 4, true)
            .expect("Un tile sólido cuadrado/redondeado debe detectarse como icono con relleno");
        assert_eq!(surface.width(), 56);
        assert_eq!(surface.height(), 56);

        let dst_stride = surface.stride() as usize;
        let data = surface.data().expect("surface data");
        // Verificamos que las 4 esquinas del bounding box hayan sido rellenadas con alfa 255
        for (cx, cy) in [(0usize, 0usize), (55, 0), (0, 55), (55, 55)] {
            let idx = cy * dst_stride + cx * 4;
            let pixel =
                u32::from_ne_bytes([data[idx], data[idx + 1], data[idx + 2], data[idx + 3]]);
            let alpha = (pixel >> 24) & 0xff;
            assert_eq!(
                alpha, 255,
                "La esquina ({cx}, {cy}) debe quedar rellena para el recorte squircle"
            );
        }
    }

    #[test]
    fn resolve_desktop_app_info_maps_malus_settings() {
        let _guard = I18N_TEST_LOCK.lock().unwrap();
        set_language(Language::Es);
        let (name, icon, exec, matchers) = resolve_desktop_app_info("dev.malus.Settings");
        assert_eq!(name, "Ajustes del Sistema");
        assert_eq!(icon, "dev.malus.Settings");
        assert_eq!(exec, "malus-de-settings");
        assert!(matchers.iter().any(|m| m.contains("malus")));

        set_language(Language::En);
        let (name_en, _, _, _) = resolve_desktop_app_info("dev.malus.Settings");
        assert_eq!(name_en, "System Settings");
    }

    #[test]
    fn resolve_desktop_app_info_does_not_crash_on_unknown_app_with_null_executables() {
        // En Linux/GNOME existen archivos desktop (como qemu.desktop) sin clave Exec
        // donde g_app_info_get_executable devuelve NULL. La función debe manejarlo
        // de forma segura sin provocar un segfault en strlen().
        let (name, icon, exec, _) = resolve_desktop_app_info("nonexistent-unpinned-app-test");
        assert_eq!(name, "Nonexistent-unpinned-app-test");
        assert_eq!(icon, "nonexistent-unpinned-app-test");
        assert_eq!(exec, "nonexistent-unpinned-app-test");
    }

    #[test]
    fn pin_desktop_apps_from_branches_drop_inserts_into_dock_config() {
        const DATA_HOME_ENV: &str = "MALUS_DOCK_DROP_TEST_DATA_HOME";
        // El Dock solo ancla lanzadores de confianza (ADR 0024, M5), como los de una carpeta de
        // aplicaciones. La prueba se relanza en otro proceso con una temporal en `XDG_DATA_HOME`:
        // cambiar esa variable aquí afectaría a las pruebas que corren en paralelo.
        let Some(data_home) = std::env::var_os(DATA_HOME_ENV).map(PathBuf::from) else {
            let data_home = std::env::temp_dir()
                .join(format!("malus_dock_drop_test_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&data_home);
            std::fs::create_dir_all(&data_home).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::pin_desktop_apps_from_branches_drop_inserts_into_dock_config",
                ])
                .env("XDG_DATA_HOME", &data_home)
                .env(DATA_HOME_ENV, &data_home)
                .output()
                .unwrap();
            let _ = std::fs::remove_dir_all(&data_home);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        };

        let write_launcher = |dir: &str| {
            let dir = data_home.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("org.example.BranchesDrop.desktop");
            std::fs::write(
                &path,
                "[Desktop Entry]\nType=Application\nName=Drop App\nExec=drop-app %u\nIcon=drop-app-icon\n",
            )
            .unwrap();
            gio::File::for_path(&path)
        };
        let installed = write_launcher("applications");
        let downloaded = write_launcher("Descargas");

        let file_list = gdk::FileList::from_array(&[downloaded]);
        assert!(
            extract_dropped_desktop_apps(&file_list).is_empty(),
            "Un lanzador descargado sin confianza no se debe anclar"
        );
        let file_list = gdk::FileList::from_array(&[installed]);
        let apps = extract_dropped_desktop_apps(&file_list);
        assert_eq!(apps.len(), 1);

        let mut cfg = DockConfig {
            apps: vec![DockAppConfig {
                name: "Existing".to_string(),
                icon: "existing".to_string(),
                command: "existing".to_string(),
                matchers: vec!["existing".to_string()],
                icon_appearance: DockIconAppearance::Auto,
            }],
            ..DockConfig::default()
        };

        assert!(pin_desktop_apps_at(&mut cfg, apps, 0));
        assert_eq!(cfg.apps.len(), 2);
        assert_eq!(cfg.apps[0].name, "Drop App");
        assert_eq!(cfg.apps[0].command, "drop-app");
        assert_eq!(cfg.apps[0].icon, "drop-app-icon");
    }

    #[test]
    fn dock_css_suppresses_gtk_drop_active_outline_and_border() {
        assert!(DOCK_CSS.contains(".dock-root:drop(active)"));
        let block = DOCK_CSS
            .split(".dock-root:drop(active)")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir regla :drop(active) en dock.css");
        assert!(block.contains("border: none;"));
        assert!(block.contains("outline: none;"));
        assert!(block.contains("box-shadow: none;"));
    }

    #[test]
    fn dock_popover_css_clears_grid_item_hover_background() {
        assert!(DOCK_POPOVER_CSS.contains("popover.malus-popover-menu button.dock-stack-grid-item:hover:not(:disabled)"));
        assert!(DOCK_POPOVER_CSS.contains("popover.malus-popover-menu button.dock-stack-grid-item.flat:hover:not(:disabled)"));
        assert!(DOCK_POPOVER_CSS.contains("background-color: transparent;"));
        assert!(DOCK_POPOVER_CSS.contains("dock-stack-grid-kbd-selected"));
        assert!(DOCK_POPOVER_CSS.contains("dock-stack-list-kbd-selected"));
    }

    #[test]
    fn dock_keyboard_linear_and_grid_navigation_helpers_wrap_cleanly() {
        assert_eq!(step_linear_index(None, 0, 1), None);
        assert_eq!(step_linear_index(None, 5, 1), Some(0));
        assert_eq!(step_linear_index(None, 5, -1), Some(4));
        assert_eq!(step_linear_index(Some(4), 5, 1), Some(0));
        assert_eq!(step_linear_index(Some(0), 5, -1), Some(4));

        // Cuadrícula de 10 elementos en 4 columnas (filas: 0..3, 4..7, 8..9)
        assert_eq!(step_grid_index(None, 10, 4, 1, 0), Some(0));
        assert_eq!(step_grid_index(Some(1), 10, 4, 0, 1), Some(5));
        assert_eq!(step_grid_index(Some(5), 10, 4, 0, 1), Some(9));
        // Bajar desde columna 3 de fila 1 (idx=7) hacia fila incompleta (8..9) aterriza en el último (9)
        assert_eq!(step_grid_index(Some(7), 10, 4, 0, 1), Some(9));
        // Bajar desde la última fila envuelve a la primera fila manteniendo la columna
        assert_eq!(step_grid_index(Some(9), 10, 4, 0, 1), Some(1));
        // Subir desde la primera fila envuelve hacia abajo manteniendo la columna cuando existe
        assert_eq!(step_grid_index(Some(1), 10, 4, 0, -1), Some(9));
        assert_eq!(step_grid_index(Some(3), 10, 4, 0, -1), Some(7));
    }

    #[test]
    fn dock_keyboard_typeahead_prefers_prefix_and_cycles_single_letter() {
        let labels = ["Branches", "Brave Origin", "Descargas", "Terminal", "Papelera"];
        assert_eq!(find_typeahead_index(&labels, "b", None), Some(0));
        assert_eq!(find_typeahead_index(&labels, "b", Some(0)), Some(1));
        assert_eq!(find_typeahead_index(&labels, "bra", None), Some(0));
        assert_eq!(find_typeahead_index(&labels, "brav", None), Some(1));
        assert_eq!(find_typeahead_index(&labels, "origin", None), Some(1));
        assert_eq!(find_typeahead_index(&labels, "zzz", None), None);
    }

    #[test]
    fn extract_trashable_paths_filters_root_home_and_trash_and_keeps_regular_files() {
        let temp_dir = std::env::temp_dir().join("malus_dock_trash_extract_test");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let file_path = temp_dir.join("borrar.txt");
        let folder_path = temp_dir.join("carpeta");
        std::fs::write(&file_path, "hola").unwrap();
        std::fs::create_dir_all(&folder_path).unwrap();

        assert!(!is_trashable_path(Path::new("/")));
        assert!(!is_trashable_path(Path::new(
            "/home/user/.local/share/Trash/files/a"
        )));
        assert!(is_trashable_path(&file_path));
        assert!(is_trashable_path(&folder_path));

        let file_list = gdk::FileList::from_array(&[
            gio::File::for_path(Path::new("/")),
            gio::File::for_path(&file_path),
            gio::File::for_path(&folder_path),
        ]);
        let extracted = extract_trashable_paths(&file_list);
        assert_eq!(extracted, vec![file_path, folder_path]);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn finds_app_icon_matcher_for_minimized_window_preferring_app_id() {
        let groups = vec![
            vec!["malus-de-branches".to_string(), "branches".to_string()],
            vec!["ptyxis".to_string(), "org.gnome.ptyxis".to_string()],
            vec!["antigravity".to_string()],
        ];
        // Aunque el título mencione otra app ("Antigravity"), debe coincidir primero por app_id.
        assert_eq!(
            find_matching_app_index_for_window(&groups, "org.gnome.Ptyxis", "nvim Antigravity"),
            Some(1)
        );
        assert_eq!(
            find_matching_app_index_for_window(&groups, "", "Branches"),
            Some(0)
        );
        assert_eq!(
            find_matching_app_index_for_window(&groups, "org.gnome.Calculator", "Calculadora"),
            None
        );
    }

    #[test]
    fn recent_unpinned_apps_excludes_pinned_and_currently_running_and_caps_at_three() {
        let pinned = vec![DockAppConfig {
            name: "Firefox".to_string(),
            icon: "firefox".to_string(),
            command: "firefox".to_string(),
            matchers: vec!["firefox".to_string()],
            icon_appearance: DockIconAppearance::Auto,
        }];
        let mock_resolve = |id: &str| {
            Some(DockAppConfig {
                name: capitalize(id),
                icon: id.to_string(),
                command: id.to_string(),
                matchers: vec![id.to_lowercase()],
                icon_appearance: DockIconAppearance::Auto,
            })
        };
        let mut recent = Vec::new();
        update_recent_unpinned_history_with(
            &mut recent,
            &[
                "firefox".to_string(),
                "gimp".to_string(),
                "vlc".to_string(),
                "discord".to_string(),
                "spotify".to_string(),
            ],
            &pinned,
            MAX_STORED_RECENT_APPS,
            &mock_resolve,
        );
        // Firefox está anclada, no entra al historial de recientes
        assert!(!recent.iter().any(|r| r == "firefox"));

        // Mientras "spotify" siga abierta, NO aparece duplicada en la sección de recientes cerradas
        let running = vec!["spotify".to_string()];
        let running_resolved: Vec<DockAppConfig> =
            running.iter().filter_map(|r| mock_resolve(r)).collect();
        let visible_recent = select_visible_recent_closed_apps_with(
            &recent,
            &running,
            &running_resolved,
            &pinned,
            MAX_VISIBLE_RECENT_APPS,
            &mock_resolve,
        );
        assert_eq!(visible_recent.len(), 3);
        let names: Vec<String> = visible_recent
            .iter()
            .map(|a| a.name.to_lowercase())
            .collect();
        assert!(!names.contains(&"spotify".to_string()));
        assert!(names.contains(&"discord".to_string()));
        assert!(names.contains(&"vlc".to_string()));
        assert!(names.contains(&"gimp".to_string()));
    }

    #[test]
    fn recent_app_disappears_from_recents_when_opened_under_alternate_app_id_or_title() {
        let pinned = Vec::new();
        let mock_resolve = |id: &str| match id.to_lowercase().as_str() {
            "org.gnome.calculator" | "gnome-calculator" | "calculadora" => Some(DockAppConfig {
                name: "Calculadora".to_string(),
                icon: "org.gnome.Calculator".to_string(),
                command: "/usr/bin/gnome-calculator".to_string(),
                matchers: vec![
                    id.to_lowercase(),
                    "org.gnome.calculator".to_string(),
                    "gnome-calculator".to_string(),
                    "calculadora".to_string(),
                ],
                icon_appearance: DockIconAppearance::Auto,
            }),
            "code" | "visual studio code" => Some(DockAppConfig {
                name: "Visual Studio Code".to_string(),
                icon: "vscode".to_string(),
                command: "/usr/bin/code".to_string(),
                matchers: vec![
                    id.to_lowercase(),
                    "code".to_string(),
                    "visual studio code".to_string(),
                ],
                icon_appearance: DockIconAppearance::Auto,
            }),
            "antigravity" | "antigravity - sound_pane.rs" => Some(DockAppConfig {
                name: "Antigravity".to_string(),
                icon: "antigravity".to_string(),
                command: "antigravity".to_string(),
                matchers: vec!["antigravity".to_string()],
                icon_appearance: DockIconAppearance::Auto,
            }),
            _ => None,
        };

        // Simula historial con alias duplicados + diálogos del sistema no lanzables
        let mut recent = vec![
            "Calculadora".to_string(),
            "org.gnome.Calculator".to_string(),
            "Visual Studio Code".to_string(),
            "Antigravity - sound_pane.rs".to_string(),
            "polkit-mate-authentication-agent-1".to_string(),
            "Autenticar".to_string(),
        ];

        // Al abrir Calculadora como "gnome-calculator" y Antigravity como "antigravity":
        let running = vec!["gnome-calculator".to_string(), "antigravity".to_string()];
        update_recent_unpinned_history_with(
            &mut recent,
            &running,
            &pinned,
            MAX_STORED_RECENT_APPS,
            &mock_resolve,
        );
        // No deben quedar alias viejos duplicados ni agentes polkit/diálogos en el historial
        assert_eq!(recent.len(), 3);
        assert!(!recent.iter().any(|r| r == "Calculadora"));
        assert!(!recent.iter().any(|r| r == "org.gnome.Calculator"));
        assert!(!recent.iter().any(|r| r == "Antigravity - sound_pane.rs"));
        assert!(!recent.iter().any(|r| r.contains("polkit")));
        assert!(!recent.iter().any(|r| r == "Autenticar"));

        // Al seleccionar apps recientes cerradas mientras "gnome-calculator" y "antigravity" están abiertas,
        // NINGUNA de las dos debe quedar en la sección de recientes; solo Visual Studio Code.
        let running_resolved: Vec<DockAppConfig> =
            running.iter().filter_map(|r| mock_resolve(r)).collect();
        let visible_recent = select_visible_recent_closed_apps_with(
            &recent,
            &running,
            &running_resolved,
            &pinned,
            MAX_VISIBLE_RECENT_APPS,
            &mock_resolve,
        );
        assert_eq!(visible_recent.len(), 1);
        assert_eq!(visible_recent[0].name, "Visual Studio Code");

        // Incluso si el disco traía alias heredados antes de limpiar, select_visible_recent_closed_apps_with
        // tampoco los muestra duplicados ni los deja visibles mientras la app está abierta.
        let legacy_disk_recent = vec![
            "Calculadora".to_string(),
            "org.gnome.Calculator".to_string(),
            "Visual Studio Code".to_string(),
            "code".to_string(),
            "polkit-mate-authentication-agent-1".to_string(),
            "Autenticar".to_string(),
        ];
        let visible_from_legacy = select_visible_recent_closed_apps_with(
            &legacy_disk_recent,
            &["gnome-calculator".to_string()],
            &[mock_resolve("gnome-calculator").unwrap()],
            &pinned,
            MAX_VISIBLE_RECENT_APPS,
            &mock_resolve,
        );
        assert_eq!(visible_from_legacy.len(), 1);
        assert_eq!(visible_from_legacy[0].name, "Visual Studio Code");
    }

    #[test]
    fn desktop_icon_and_commandline_extraction_handles_themed_icons_and_flatpak() {
        let themed = gio::ThemedIcon::with_default_fallbacks("org.gnome.Calculator");
        assert_eq!(
            extract_gio_icon_name(themed.upcast_ref()).as_deref(),
            Some("org.gnome.Calculator")
        );
        assert_eq!(
            clean_desktop_commandline(
                "/usr/bin/flatpak run --branch=stable --file-forwarding com.spotify.Client @@u %U @@"
            )
            .as_deref(),
            Some("/usr/bin/flatpak run --branch=stable com.spotify.Client")
        );
        assert_eq!(
            clean_desktop_commandline("firefox %u").as_deref(),
            Some("firefox")
        );
    }

    #[test]
    fn dock_edge_popovers_align_bubbles_flush_with_dock_start_and_end() {
        // Primera app (Branches) alineada al borde inicial izquierdo del Dock inferior
        let start = compute_dock_popover_placement(
            DockPosition::Bottom,
            DockPopoverEdgeAlign::Start,
            0,
            56.0,
            56.0,
            Some((-12.0, -6.0, 620.0, 74.0)),
        );
        assert_eq!(start.position, gtk4::PositionType::Top);
        assert_eq!(start.halign, gtk4::Align::Start);
        assert_eq!(start.offset_x + POPOVER_SHADOW_GUTTER, -12);
        // La cola mide 11 px (como la flecha de Branches): el cuerpo sube para que la punta
        // siga cayendo justo sobre el Dock.
        assert_eq!(start.offset_y, 48);
        assert_eq!(
            start.tail_anchor,
            DockPopoverTailAnchor::FromStart(28.0 - (-44.0))
        );

        // Papelera alineada al borde final derecho del Dock inferior (`dock_right = 56 + 12 = 68`)
        let end = compute_dock_popover_placement(
            DockPosition::Bottom,
            DockPopoverEdgeAlign::End,
            0,
            56.0,
            56.0,
            Some((-552.0, -6.0, 620.0, 74.0)),
        );
        assert_eq!(end.position, gtk4::PositionType::Top);
        assert_eq!(end.halign, gtk4::Align::End);
        // Borde visible derecho de la burbuja: `btn_w + offset_x - POPOVER_SHADOW_GUTTER == dock_right (68)`
        assert_eq!(56 + end.offset_x - POPOVER_SHADOW_GUTTER, 68);
        assert_eq!(end.offset_y, 48);
        assert_eq!(
            end.tail_anchor,
            DockPopoverTailAnchor::FromEnd(28.0 + 44.0)
        );

        // Apps intermedias centradas sobre su icono
        let centered = compute_dock_popover_placement(
            DockPosition::Bottom,
            DockPopoverEdgeAlign::Center,
            0,
            56.0,
            56.0,
            Some((-120.0, -6.0, 620.0, 74.0)),
        );
        assert_eq!(centered.halign, gtk4::Align::Fill);
        assert_eq!(centered.offset_x, 0);
        assert_eq!(centered.tail_anchor, DockPopoverTailAnchor::Center);

        // Dock lateral izquierdo: primera app arriba y papelera abajo
        let left_start = compute_dock_popover_placement(
            DockPosition::Left,
            DockPopoverEdgeAlign::Start,
            0,
            56.0,
            56.0,
            Some((-6.0, -12.0, 74.0, 620.0)),
        );
        assert_eq!(left_start.position, gtk4::PositionType::Right);
        assert_eq!(left_start.valign, gtk4::Align::Start);
        assert_eq!(left_start.offset_y + POPOVER_SHADOW_GUTTER, -12);
        assert_eq!(
            left_start.tail_anchor,
            DockPopoverTailAnchor::FromStart(28.0 - (-44.0))
        );

        let left_end = compute_dock_popover_placement(
            DockPosition::Left,
            DockPopoverEdgeAlign::End,
            0,
            56.0,
            56.0,
            Some((-6.0, -552.0, 74.0, 620.0)),
        );
        assert_eq!(left_end.position, gtk4::PositionType::Right);
        assert_eq!(left_end.valign, gtk4::Align::End);
        let left_end_bubble_bottom = 56.0 + f64::from(left_end.offset_y)
            - (f64::from(POPOVER_SHADOW_GUTTER) + POPOVER_BODY_BOTTOM_INSET);
        assert!((left_end_bubble_bottom - 68.0).abs() <= 0.5);
        assert_eq!(
            left_end.tail_anchor,
            DockPopoverTailAnchor::FromEnd(28.0 + f64::from(left_end.offset_y))
        );
    }

    #[test]
    fn app_icon_drop_accepts_regular_files_but_bubbles_desktop_launchers() {
        assert!(!should_app_icon_accept_dropped_paths(&[]));
        assert!(!should_app_icon_accept_dropped_paths(&[PathBuf::from(
            "/usr/share/applications/org.gnome.Ptyxis.desktop"
        )]));
        assert!(should_app_icon_accept_dropped_paths(&[PathBuf::from(
            "/home/cristian/Descargas/captura.png"
        )]));
        assert!(should_app_icon_accept_dropped_paths(&[
            PathBuf::from("/usr/share/applications/foo.desktop"),
            PathBuf::from("/home/cristian/nota.txt"),
        ]));
    }

    #[test]
    fn build_open_file_args_adapts_terminal_and_regular_apps() {
        let dir = std::env::temp_dir().join(format!(
            "malus_dock_open_args_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file_a = dir.join("uno.txt");
        let file_b = dir.join("dos.md");
        std::fs::write(&file_a, b"a").unwrap();
        std::fs::write(&file_b, b"b").unwrap();

        assert_eq!(
            build_open_file_args_for_command(
                "/usr/share/code/code",
                &[file_a.clone(), file_b.clone()]
            ),
            vec![
                file_a.to_string_lossy().into_owned(),
                file_b.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(
            build_open_file_args_for_command("ptyxis -s", std::slice::from_ref(&dir)),
            vec!["-d".to_string(), dir.to_string_lossy().into_owned()]
        );
        assert_eq!(
            build_open_file_args_for_command("ptyxis -s", std::slice::from_ref(&file_a)),
            vec!["-d".to_string(), dir.to_string_lossy().into_owned()]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn choose_drag_action_respects_preference_and_source_capabilities() {
        assert_eq!(
            choose_drag_action(gdk::DragAction::COPY | gdk::DragAction::MOVE, false),
            gdk::DragAction::COPY
        );
        assert_eq!(
            choose_drag_action(gdk::DragAction::COPY | gdk::DragAction::MOVE, true),
            gdk::DragAction::MOVE
        );
        assert_eq!(
            choose_drag_action(gdk::DragAction::MOVE, false),
            gdk::DragAction::MOVE
        );
        assert_eq!(
            choose_drag_action(gdk::DragAction::COPY, true),
            gdk::DragAction::COPY
        );
        assert_eq!(
            choose_drag_action(gdk::DragAction::LINK, false),
            gdk::DragAction::LINK
        );
    }

    #[test]
    fn autostart_open_at_login_writes_and_removes_xdg_desktop_entry() {
        let dir = std::env::temp_dir().join(format!(
            "malus_dock_autostart_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let app = DockAppConfig {
            name: "Terminal".to_string(),
            icon: "org.gnome.Ptyxis".to_string(),
            command: "ptyxis --new-window".to_string(),
            matchers: vec!["org.gnome.Ptyxis".to_string()],
            icon_appearance: DockIconAppearance::Auto,
        };

        assert!(!is_app_open_at_login_in_dir(&dir, &app));
        set_app_open_at_login_in_dir(&dir, &app, true).unwrap();
        assert!(is_app_open_at_login_in_dir(&dir, &app));
        let content =
            std::fs::read_to_string(autostart_desktop_path_in_dir(&dir, &app)).unwrap();
        assert!(content.contains("Exec=ptyxis --new-window"));
        assert!(content.contains("X-GNOME-Autostart-enabled=true"));

        set_app_open_at_login_in_dir(&dir, &app, false).unwrap();
        assert!(!is_app_open_at_login_in_dir(&dir, &app));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dock_auto_hide_slide_animation_converges_and_keeps_solid_body_opacity() {
        let cfg = DockConfig::default();
        let shown = cfg.floating_gap as f64;
        let hidden = dock_auto_hide_hidden_margin(&cfg);
        assert!(hidden < -60.0);

        // Deslizamiento de salida converge suavemente al margen oculto
        let mut cur = shown;
        for _ in 0..45 {
            cur = step_dock_auto_hide_margin(cur, hidden, 0.016, DOCK_AUTO_HIDE_ANIM_SPEED_OUT);
        }
        assert!((cur - hidden).abs() <= DOCK_AUTO_HIDE_EPSILON_PX);

        // Deslizamiento de entrada converge suavemente al margen visible
        for _ in 0..45 {
            cur = step_dock_auto_hide_margin(cur, shown, 0.016, DOCK_AUTO_HIDE_ANIM_SPEED_IN);
        }
        assert!((cur - shown).abs() <= DOCK_AUTO_HIDE_EPSILON_PX);

        // La opacidad se mantiene sólida (1.0) durante el recorrido visible y cae a 0.0 al ocultarse
        assert_eq!(dock_auto_hide_opacity(shown, shown, hidden), 1.0);
        assert_eq!(
            dock_auto_hide_opacity((shown + hidden) * 0.5, shown, hidden),
            1.0
        );
        assert_eq!(dock_auto_hide_opacity(hidden, shown, hidden), 0.0);
    }

    fn run_pending_gtk_events() {
        let until = std::time::Instant::now() + Duration::from_millis(250);
        while std::time::Instant::now() < until {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Al apagarse o cambiar una pantalla, gtk4-layer-shell recrea la ventana del Dock con los mismos
    /// botones: sus globos y menús tienen que seguir enganchados (mostrarlos sueltos tira la shell).
    ///
    /// Necesita una pantalla: `gtk4-broadwayd :9 &` y luego
    /// `GTK_THEME=Adwaita GDK_BACKEND=broadway BROADWAY_DISPLAY=:9 cargo test -p malus-de-dock -- --ignored recreating`.
    #[test]
    #[ignore = "necesita una pantalla de GTK (vale gtk4-broadwayd)"]
    fn recreating_the_dock_window_keeps_popovers_attached() {
        gtk4::init().expect("GTK sin pantalla");
        let folder = std::env::temp_dir().join(format!("malus-dock-folder-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("nota.txt"), b"hola").unwrap();

        let config = Rc::new(RefCell::new(DockConfig::default()));
        let on_refresh: Rc<dyn Fn()> = Rc::new(|| {});
        let (trash, _) = create_trash_item(48);
        let folder_item = folders::create_folder_dock_item(
            &malus_de_common::config::DockFolderConfig::new(folder.to_string_lossy()),
            48,
            &config,
            &on_refresh,
        );
        let row = GtkBox::new(Orientation::Horizontal, 0);
        row.append(&trash);
        row.append(&folder_item);
        let window = Window::builder().child(&row).build();
        window.present();
        run_pending_gtk_events();

        for _ in 0..2 {
            window.set_visible(false);
            gtk4::prelude::WidgetExt::unrealize(&window);
            window.set_visible(true);
            run_pending_gtk_events();

            for item in [&trash, &folder_item] {
                let btn = find_dock_widget_with_class(item.upcast_ref(), "dock-item-btn")
                    .and_downcast::<Button>()
                    .unwrap();
                DOCK_CONTEXT_MENU_OPEN.set(false);
                show_hover_tooltip_for_button(&btn);
                run_pending_gtk_events();
                let tooltip = ACTIVE_HOVER_TOOLTIP
                    .with(|cell| cell.borrow().as_ref().and_then(|w| w.upgrade()))
                    .expect("sin globo activo");
                assert_eq!(tooltip.parent().as_ref(), Some(btn.upcast_ref()));

                // El menú contextual queda abierto: la siguiente vuelta recrea la ventana con él.
                assert!(open_context_menu_for_button(&btn));
                run_pending_gtk_events();
                assert!(DOCK_CONTEXT_MENU_OPEN.get());
            }
        }
        window.set_visible(false);
        gtk4::prelude::WidgetExt::unrealize(&window);
        assert!(!DOCK_CONTEXT_MENU_OPEN.get(), "el menú soltado no avisó de su cierre");
        let _ = std::fs::remove_dir_all(&folder);
    }
}

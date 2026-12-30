use crate::db::{self, LayoutMode};
use crate::fs_backend::{open_file, FileItem};
use crate::views::{show_item_context_menu, NavigateCallback, SelectionCallback};
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Fixed, GestureClick, GestureDrag, Image, Label, Orientation, PolicyType,
    ScrolledWindow,
};
use malus_de_common::config::{BranchesConfig, IconGridMetrics};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

const MARGIN_LEFT: i32 = 24;
const MARGIN_TOP: i32 = 24;
const FALLBACK_VIEWPORT_WIDTH: i32 = 760;
const GRID_REORDER_ANIM_MS: i64 = 240;
const ICON_INITIAL_BATCH: usize = 160;
const ICON_SYNC_FIRST_PAINT: usize = 48;
const ICON_IDLE_CHUNK: usize = 48;
const ICON_SCROLL_CHUNK: usize = 160;
const ITEM_INFO_EXTRA_HEIGHT: i32 = 18;

#[inline]
fn icon_metrics_with_info(
    icon_size: i32,
    grid_spacing: i32,
    show_item_info: bool,
    label_right: bool,
) -> IconGridMetrics {
    let mut m = IconGridMetrics::from_icon_size(icon_size, grid_spacing);
    if label_right {
        m.box_width = (icon_size + 124).max(176);
        m.box_height = (icon_size + if show_item_info { 24 } else { 16 }).max(52);
    } else if show_item_info {
        m.box_height += ITEM_INFO_EXTRA_HEIGHT;
    }
    m
}

fn parse_hex_rgb(hex: &str) -> (f64, f64, f64) {
    let cleaned = hex.trim().trim_start_matches('#');
    if cleaned.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&cleaned[0..2], 16),
            u8::from_str_radix(&cleaned[2..4], 16),
            u8::from_str_radix(&cleaned[4..6], 16),
        ) {
            return (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        }
    }
    (1.0, 1.0, 1.0)
}

#[inline]
pub(crate) fn ease_out_cubic(t: f64) -> f64 {
    let p = t.clamp(0.0, 1.0);
    1.0 - (1.0 - p).powi(3)
}

#[inline]
pub(crate) fn interpolate_point(start: (f64, f64), target: (f64, f64), eased: f64) -> (f64, f64) {
    (
        start.0 + (target.0 - start.0) * eased,
        start.1 + (target.1 - start.1) * eased,
    )
}

#[inline]
fn build_icon_group_header(label: &str, count: usize, width: i32) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .halign(Align::Start)
        .can_target(false)
        .width_request(width)
        .css_classes(["branches-group-header"])
        .build();
    let title_lbl = Label::builder()
        .label(label)
        .halign(Align::Start)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-group-title"])
        .build();
    let count_lbl = Label::builder()
        .label(&count.to_string())
        .halign(Align::End)
        .css_classes(["branches-group-count"])
        .build();
    row.append(&title_lbl);
    row.append(&count_lbl);
    row
}

fn current_canvas_pos(
    fixed: &Fixed,
    widget: &GtkBox,
    fallback: (i32, i32),
    is_animating: bool,
) -> (f64, f64) {
    if !is_animating {
        return (fallback.0 as f64, fallback.1 as f64);
    }
    let (cx, cy) = fixed.child_position(widget);
    if cx < 0.0 || cy < 0.0 {
        (fallback.0 as f64, fallback.1 as f64)
    } else {
        (cx, cy)
    }
}

fn animate_grid_moves(
    fixed: &Fixed,
    anim_gen: &Rc<Cell<u64>>,
    is_animating: &Rc<Cell<bool>>,
    moves: Vec<(GtkBox, (f64, f64), (f64, f64))>,
    final_size_request: (i32, i32),
    duration_ms: i64,
) {
    let next_gen = anim_gen.get().wrapping_add(1);
    anim_gen.set(next_gen);

    if moves.is_empty() || fixed.root().is_none() || duration_ms <= 0 {
        is_animating.set(false);
        for (widget, _, target) in &moves {
            fixed.move_(widget, target.0, target.1);
        }
        fixed.set_size_request(final_size_request.0, final_size_request.1);
        return;
    }

    let mut anim_max_y = final_size_request.1;
    for (_, start, target) in &moves {
        anim_max_y = anim_max_y
            .max(start.1.ceil() as i32 + 120)
            .max(target.1.ceil() as i32 + 120);
    }
    fixed.set_size_request(final_size_request.0, anim_max_y);
    is_animating.set(true);

    let start_time: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let fixed_clone = fixed.clone();
    let gen_cell = anim_gen.clone();
    let animating_cell = is_animating.clone();

    fixed.add_tick_callback(move |_, frame_clock| {
        if gen_cell.get() != next_gen {
            return glib::ControlFlow::Break;
        }

        let now = frame_clock.frame_time() / 1000;
        let start = match start_time.get() {
            Some(t) => t,
            None => {
                start_time.set(Some(now));
                now
            }
        };

        let elapsed = now - start;
        if elapsed >= duration_ms {
            for (widget, _, target) in &moves {
                fixed_clone.move_(widget, target.0, target.1);
            }
            fixed_clone.set_size_request(final_size_request.0, final_size_request.1);
            animating_cell.set(false);
            glib::ControlFlow::Break
        } else {
            let progress = elapsed as f64 / duration_ms as f64;
            let eased = ease_out_cubic(progress);
            for (widget, start_pos, target) in &moves {
                let (cx, cy) = interpolate_point(*start_pos, *target, eased);
                fixed_clone.move_(widget, cx, cy);
            }
            glib::ControlFlow::Continue
        }
    });
}

#[inline]
fn clamp_branches_icon_size(size: i32) -> i32 {
    size.clamp(
        BranchesConfig::MIN_ICON_SIZE as i32,
        BranchesConfig::MAX_ICON_SIZE as i32,
    )
}

#[inline]
fn clamp_grid_spacing(spacing: i32) -> i32 {
    spacing.clamp(
        BranchesConfig::MIN_GRID_SPACING as i32,
        BranchesConfig::MAX_GRID_SPACING as i32,
    )
}

/// Calcula cuántas columnas caben en el ancho visible del panel según el ancho de celda actual.
#[inline]
pub(crate) fn columns_for_width(available_width: i32, cell_w: i32) -> i32 {
    let cell_w = cell_w.max(1);
    let effective_w = if available_width > 0 {
        available_width
    } else {
        FALLBACK_VIEWPORT_WIDTH
    };
    ((effective_w - MARGIN_LEFT).max(cell_w) / cell_w).max(1)
}

#[inline]
fn exact_drop_position(drop_x: f64, drop_y: f64, grab_offset: (f64, f64)) -> (i32, i32) {
    (
        (drop_x - grab_offset.0).round().max(0.0) as i32,
        (drop_y - grab_offset.1).round().max(0.0) as i32,
    )
}

#[inline]
fn resolve_drop_coords(
    x: f64,
    y: f64,
    offset_idx: f64,
    grab_offset: (f64, f64),
    mode: LayoutMode,
    cell_w: i32,
    cell_h: i32,
) -> (i32, i32) {
    let (raw_x, raw_y) = exact_drop_position(x + offset_idx, y + offset_idx, grab_offset);
    match mode {
        LayoutMode::SnapToGrid => snap_to_grid_cell(raw_x, raw_y, cell_w, cell_h),
        LayoutMode::Auto | LayoutMode::Freeform => (raw_x, raw_y),
    }
}

#[inline]
pub(crate) fn point_in_icon_bounds(
    x: f64,
    y: f64,
    icon_x: f64,
    icon_y: f64,
    icon_w: f64,
    icon_h: f64,
) -> bool {
    x >= icon_x && x <= icon_x + icon_w && y >= icon_y && y <= icon_y + icon_h
}

#[inline]
pub(crate) fn rects_intersect(
    ax1: f64,
    ay1: f64,
    ax2: f64,
    ay2: f64,
    bx1: f64,
    by1: f64,
    bx2: f64,
    by2: f64,
) -> bool {
    ax1 <= bx2 && ax2 >= bx1 && ay1 <= by2 && ay2 >= by1
}

#[inline]
pub(crate) fn has_multi_select_modifier(modifiers: gdk::ModifierType) -> bool {
    modifiers.intersects(
        gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK,
    )
}

#[inline]
pub(crate) fn has_additive_select_modifier(modifiers: gdk::ModifierType) -> bool {
    modifiers.intersects(
        gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::SUPER_MASK
            | gdk::ModifierType::META_MASK
            | gdk::ModifierType::SHIFT_MASK,
    )
}

fn select_single_spatial_item(
    widgets: &HashMap<String, Rc<RefCell<ItemWidgetData>>>,
    selected_items: &RefCell<HashSet<String>>,
    target_name: &str,
    on_selection_changed: &SelectionCallback,
) {
    for (name, data) in widgets.iter() {
        let w = &data.borrow().widget;
        if name == target_name {
            w.add_css_class("selected");
        } else {
            w.remove_css_class("selected");
        }
    }
    let mut sel = selected_items.borrow_mut();
    sel.clear();
    sel.insert(target_name.to_string());
    drop(sel);
    on_selection_changed(1);
}

fn toggle_spatial_item_selection(
    widgets: &HashMap<String, Rc<RefCell<ItemWidgetData>>>,
    selected_items: &RefCell<HashSet<String>>,
    target_name: &str,
    on_selection_changed: &SelectionCallback,
) {
    let mut sel = selected_items.borrow_mut();
    let now_selected = if sel.remove(target_name) {
        false
    } else {
        sel.insert(target_name.to_string());
        true
    };
    if let Some(data) = widgets.get(target_name) {
        let w = &data.borrow().widget;
        if now_selected {
            w.add_css_class("selected");
        } else {
            w.remove_css_class("selected");
        }
    }
    let count = sel.len();
    drop(sel);
    on_selection_changed(count);
}

fn is_point_over_spatial_icon(
    fixed: &Fixed,
    widgets: &HashMap<String, Rc<RefCell<ItemWidgetData>>>,
    x: f64,
    y: f64,
) -> bool {
    if let Some(mut cur) = fixed.pick(x, y, gtk4::PickFlags::DEFAULT) {
        let fixed_widget: gtk4::Widget = fixed.clone().upcast();
        while cur != fixed_widget {
            if cur.has_css_class("branches-icon-item") {
                return true;
            }
            let Some(parent) = cur.parent() else {
                break;
            };
            cur = parent;
        }
    }
    widgets.values().any(|data_rc| {
        let d = data_rc.borrow();
        let (px, py) = fixed.child_position(&d.widget);
        if px < 0.0 || py < 0.0 {
            return false;
        }
        let w = d.widget.width().max(d.widget.width_request()).max(1) as f64;
        let h = d.widget.height().max(d.widget.height_request()).max(1) as f64;
        point_in_icon_bounds(x, y, px, py, w, h)
    })
}

#[inline]
fn snap_to_grid_cell(raw_x: i32, raw_y: i32, cell_w: i32, cell_h: i32) -> (i32, i32) {
    let col = ((raw_x - MARGIN_LEFT + cell_w / 2) / cell_w).max(0);
    let row = ((raw_y - MARGIN_TOP + cell_h / 2) / cell_h).max(0);
    (MARGIN_LEFT + col * cell_w, MARGIN_TOP + row * cell_h)
}

struct ItemWidgetData {
    widget: GtkBox,
    image: Image,
    info_label: Label,
    item: FileItem,
    pos: Rc<Cell<(i32, i32)>>,
}

struct IconPopulateState {
    generation: u64,
    items: Vec<FileItem>,
    groups: Option<Vec<String>>,
    db_positions: HashMap<String, (i32, i32)>,
    occupied_slots: HashSet<(i32, i32)>,
    pending_select: HashSet<String>,
    tags_map: HashMap<PathBuf, Vec<(String, String)>>,
    folder: PathBuf,
    current_mode: LayoutMode,
    metrics: IconGridMetrics,
    viewport_w: i32,
    cols: i32,
    next_col: i32,
    next_row: i32,
    cur_y: i32,
    last_group: Option<String>,
    max_x: i32,
    max_y: i32,
    materialized: usize,
    target_limit: usize,
    pump_scheduled: bool,
    thumb_debounce: Option<glib::SourceId>,
}

impl Default for IconPopulateState {
    fn default() -> Self {
        Self {
            generation: 0,
            items: Vec::new(),
            groups: None,
            db_positions: HashMap::new(),
            occupied_slots: HashSet::new(),
            pending_select: HashSet::new(),
            tags_map: HashMap::new(),
            folder: PathBuf::from("/"),
            current_mode: LayoutMode::Auto,
            metrics: IconGridMetrics::from_icon_size(
                BranchesConfig::default().clamped_icon_size(),
                BranchesConfig::default().clamped_grid_spacing(),
            ),
            viewport_w: FALLBACK_VIEWPORT_WIDTH,
            cols: 6,
            next_col: 0,
            next_row: 0,
            cur_y: MARGIN_TOP,
            last_group: None,
            max_x: 400,
            max_y: 300,
            materialized: 0,
            target_limit: 0,
            pump_scheduled: false,
            thumb_debounce: None,
        }
    }
}

#[derive(Clone, Default)]
struct IconBgState {
    mode: String,
    color_hex: String,
    image_path: String,
    pixbuf: Option<gdk_pixbuf::Pixbuf>,
}

#[derive(Clone)]
pub struct IconView {
    root_overlay: gtk4::Overlay,
    bg_area: gtk4::DrawingArea,
    bg_state: Rc<RefCell<IconBgState>>,
    container: ScrolledWindow,
    fixed_canvas: Fixed,
    current_folder: Rc<RefCell<PathBuf>>,
    is_virtual: Rc<Cell<bool>>,
    can_create_here: Rc<Cell<bool>>,
    layout_mode: Rc<RefCell<LayoutMode>>,
    default_icon_size: Rc<Cell<i32>>,
    active_icon_size: Rc<Cell<i32>>,
    grid_spacing: Rc<Cell<i32>>,
    show_item_info: Rc<Cell<bool>>,
    label_position_right: Rc<Cell<bool>>,
    show_icon_preview: Rc<Cell<bool>>,
    sidebar_inset: Rc<Cell<i32>>,
    folder_icon_override: Rc<Cell<Option<i32>>>,
    last_auto_cols: Rc<Cell<i32>>,
    anim_gen: Rc<Cell<u64>>,
    is_animating: Rc<Cell<bool>>,
    animate_next_layout: Rc<Cell<bool>>,
    active_drag_offset: Rc<RefCell<Option<(PathBuf, (f64, f64))>>>,
    item_order: Rc<RefCell<Vec<String>>>,
    item_group_map: Rc<RefCell<HashMap<String, String>>>,
    group_headers: Rc<RefCell<Vec<gtk4::Widget>>>,
    item_widgets: Rc<RefCell<HashMap<String, Rc<RefCell<ItemWidgetData>>>>>,
    selected_items: Rc<RefCell<HashSet<String>>>,
    pending_select_names: Rc<RefCell<HashSet<String>>>,
    populate: Rc<RefCell<IconPopulateState>>,
    on_navigate: NavigateCallback,
    on_selection_changed: SelectionCallback,
}

impl IconView {
    pub fn new(on_navigate: NavigateCallback, on_selection_changed: SelectionCallback) -> Self {
        let cfg = BranchesConfig::load();
        let initial_icon_size = cfg.clamped_icon_size();
        let initial_spacing = cfg.clamped_grid_spacing();
        let initial_show_item_info = cfg.show_item_info;
        let initial_label_right = cfg.icon_label_position == "right";
        let initial_show_preview = cfg.icon_show_preview;

        let fixed_canvas = Fixed::builder()
            .hexpand(true)
            .vexpand(true)
            .focusable(true)
            .css_classes(["branches-icon-canvas"])
            .build();

        let container = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Automatic)
            .overlay_scrolling(true)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["branches-icon-view"])
            .child(&fixed_canvas)
            .build();
        // Evitar que GtkViewport salte automáticamente a (0, 0) al dar foco por primera vez
        // a `fixed_canvas` tras bajar con el scroll y seleccionar un archivo.
        if let Some(vp) = container
            .child()
            .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
        {
            vp.set_scroll_to_focus(false);
        }

        let bg_state = Rc::new(RefCell::new(IconBgState {
            mode: cfg.icon_bg_mode.clone(),
            color_hex: cfg.icon_bg_color.clone(),
            image_path: cfg.icon_bg_image.clone(),
            pixbuf: if cfg.icon_bg_mode == "image" && !cfg.icon_bg_image.is_empty() {
                gdk_pixbuf::Pixbuf::from_file(&cfg.icon_bg_image).ok()
            } else {
                None
            },
        }));

        let sidebar_inset = Rc::new(Cell::new(0i32));
        let bg_area = gtk4::DrawingArea::new();
        bg_area.set_hexpand(true);
        bg_area.set_vexpand(true);
        bg_area.set_can_target(false);
        {
            let bg_st = bg_state.clone();
            let inset_bg = sidebar_inset.clone();
            bg_area.set_draw_func(move |_, cr, w, h| {
                let st = bg_st.borrow();
                let x0 = inset_bg.get().max(0) as f64;
                let bw = (w as f64 - x0).max(0.0);
                if bw <= 0.0 || h <= 0 {
                    return;
                }
                if st.mode == "color" {
                    let (r, g, b) = parse_hex_rgb(&st.color_hex);
                    cr.set_source_rgb(r, g, b);
                    cr.rectangle(x0, 0.0, bw, h as f64);
                    let _ = cr.fill();
                } else if st.mode == "image" {
                    if let Some(ref pb) = st.pixbuf {
                        let pw = pb.width() as f64;
                        let ph = pb.height() as f64;
                        if pw > 0.0 && ph > 0.0 {
                            let sx = bw / pw;
                            let sy = h as f64 / ph;
                            let scale = sx.max(sy);
                            let dw = pw * scale;
                            let dh = ph * scale;
                            let ox = x0 + (bw - dw) * 0.5;
                            let oy = (h as f64 - dh) * 0.5;
                            let _ = cr.save();
                            cr.rectangle(x0, 0.0, bw, h as f64);
                            cr.clip();
                            cr.translate(ox, oy);
                            cr.scale(scale, scale);
                            gtk4::prelude::GdkCairoContextExt::set_source_pixbuf(cr, pb, 0.0, 0.0);
                            let _ = cr.paint();
                            let _ = cr.restore();
                        }
                    }
                }
            });
        }

        let root_overlay = gtk4::Overlay::new();
        root_overlay.set_hexpand(true);
        root_overlay.set_vexpand(true);
        root_overlay.set_child(Some(&bg_area));
        root_overlay.add_overlay(&container);
        crate::views::apply_text_size_css_class(&root_overlay, cfg.text_size);
        if cfg.icon_bg_mode == "color" || (cfg.icon_bg_mode == "image" && !cfg.icon_bg_image.is_empty()) {
            container.add_css_class("has-custom-bg");
            fixed_canvas.add_css_class("has-custom-bg");
        }

        let current_folder = Rc::new(RefCell::new(PathBuf::from("/")));
        let is_virtual = Rc::new(Cell::new(false));
        let can_create_here = Rc::new(Cell::new(false));
        let layout_mode = Rc::new(RefCell::new(LayoutMode::Auto));
        let default_icon_size = Rc::new(Cell::new(initial_icon_size));
        let active_icon_size = Rc::new(Cell::new(initial_icon_size));
        let grid_spacing = Rc::new(Cell::new(initial_spacing));
        let show_item_info = Rc::new(Cell::new(initial_show_item_info));
        let label_position_right = Rc::new(Cell::new(initial_label_right));
        let show_icon_preview = Rc::new(Cell::new(initial_show_preview));
        let folder_icon_override = Rc::new(Cell::new(None));
        let last_auto_cols = Rc::new(Cell::new(0));
        let anim_gen = Rc::new(Cell::new(0));
        let is_animating = Rc::new(Cell::new(false));
        let animate_next_layout = Rc::new(Cell::new(false));
        let active_drag_offset = Rc::new(RefCell::new(None));
        let item_order = Rc::new(RefCell::new(Vec::new()));
        let item_group_map = Rc::new(RefCell::new(HashMap::new()));
        let group_headers = Rc::new(RefCell::new(Vec::new()));
        let item_widgets = Rc::new(RefCell::new(HashMap::new()));
        let selected_items = Rc::new(RefCell::new(HashSet::new()));
        let pending_select_names = Rc::new(RefCell::new(HashSet::new()));
        let populate = Rc::new(RefCell::new(IconPopulateState::default()));

        let view = Self {
            root_overlay,
            bg_area,
            bg_state,
            container,
            fixed_canvas,
            current_folder,
            is_virtual,
            can_create_here,
            layout_mode,
            default_icon_size,
            active_icon_size,
            grid_spacing,
            show_item_info,
            label_position_right,
            show_icon_preview,
            sidebar_inset,
            folder_icon_override,
            last_auto_cols,
            anim_gen,
            is_animating,
            animate_next_layout,
            active_drag_offset,
            item_order,
            item_group_map,
            group_headers,
            item_widgets,
            selected_items,
            pending_select_names,
            populate,
            on_navigate,
            on_selection_changed,
        };

        // Gesto en el lienzo de fondo, reflow responsivo y carga progresiva/miniaturas al hacer scroll
        view.setup_canvas_gestures();
        view.setup_resize_reflow();
        view.setup_scroll_and_lazy_thumbnails();

        view
    }

    pub fn set_current_folder(&self, folder: Option<&std::path::Path>) {
        if let Some(dir) = folder {
            self.is_virtual.set(false);
            *self.current_folder.borrow_mut() = dir.to_path_buf();
            self.can_create_here
                .set(crate::views::can_create_in_folder(dir));
        } else {
            self.is_virtual.set(true);
            self.can_create_here.set(false);
        }
    }

    pub fn queue_select_name(&self, name: &str) {
        self.pending_select_names
            .borrow_mut()
            .insert(name.to_string());
    }

    /// Navega entre iconos de la rejilla con las teclas de dirección (`←`, `→`, `↑`, `↓`).
    pub fn navigate_by_arrow(&self, key: gdk::Key) -> bool {
        if matches!(key, gdk::Key::Down | gdk::Key::Right) {
            let need_limit = {
                let pop = self.populate.borrow();
                if pop.materialized < pop.items.len() {
                    let sel = self.selected_items.borrow();
                    let cur_idx = pop.items[..pop.materialized]
                        .iter()
                        .position(|it| sel.contains(&it.name));
                    if cur_idx.is_some_and(|i| i + 24 >= pop.materialized) {
                        Some((pop.materialized + ICON_SCROLL_CHUNK).min(pop.items.len()))
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(limit) = need_limit {
                self.materialize_until(limit);
            }
        }
        let widgets = self.item_widgets.borrow();
        let order = self.item_order.borrow();
        if order.is_empty() || widgets.is_empty() {
            return false;
        }

        let current_name = {
            let sel = self.selected_items.borrow();
            order
                .iter()
                .find(|name| sel.contains(*name))
                .or_else(|| sel.iter().next())
                .cloned()
        };

        let target_name = if let Some(ref cur) = current_name {
            if let Some(cur_data) = widgets.get(cur) {
                let (cx, cy) = cur_data.borrow().pos.get();
                let metrics = self.current_metrics();
                let cell_h = metrics.cell_height().max(1);
                let row_tolerance = (cell_h / 2).max(16);

                match key {
                    gdk::Key::Right | gdk::Key::Left => {
                        let dir = if key == gdk::Key::Right { 1 } else { -1 };
                        // 1. Buscar vecino más cercano en la misma fila visual
                        let same_row = widgets
                            .iter()
                            .filter(|(name, _)| *name != cur)
                            .filter_map(|(name, d)| {
                                let (px, py) = d.borrow().pos.get();
                                let dx = (px - cx) * dir;
                                let dy = (py - cy).abs();
                                if dx > 0 && dy <= row_tolerance {
                                    Some((dx, dy, name.clone()))
                                } else {
                                    None
                                }
                            })
                            .min_by_key(|(dx, dy, _)| (*dx, *dy))
                            .map(|(_, _, n)| n);

                        same_row.or_else(|| {
                            // 2. Si está al borde de la fila, avanzar/retroceder en orden visual (y, x)
                            let mut sorted: Vec<(i32, i32, String)> = widgets
                                .iter()
                                .map(|(n, d)| {
                                    let (px, py) = d.borrow().pos.get();
                                    let row_bucket = (py - MARGIN_TOP + row_tolerance / 2)
                                        .div_euclid(row_tolerance.max(1));
                                    (row_bucket, px, n.clone())
                                })
                                .collect();
                            sorted.sort_by(|a, b| {
                                a.0.cmp(&b.0)
                                    .then_with(|| a.1.cmp(&b.1))
                                    .then_with(|| a.2.cmp(&b.2))
                            });
                            let pos_idx = sorted.iter().position(|(_, _, n)| n == cur)?;
                            let next_idx = if dir > 0 {
                                pos_idx.checked_add(1)?
                            } else {
                                pos_idx.checked_sub(1)?
                            };
                            sorted.get(next_idx).map(|(_, _, n)| n.clone())
                        })
                    }
                    gdk::Key::Down | gdk::Key::Up => {
                        let dir = if key == gdk::Key::Down { 1 } else { -1 };
                        widgets
                            .iter()
                            .filter(|(name, _)| *name != cur)
                            .filter_map(|(name, d)| {
                                let (px, py) = d.borrow().pos.get();
                                let dy = (py - cy) * dir;
                                let dx = (px - cx).abs();
                                if dy > row_tolerance / 2 {
                                    // Priorizar la fila inmediata siguiente/anterior y la columna más alineada
                                    let row_steps = (dy + cell_h / 2) / cell_h;
                                    Some((row_steps.max(1), dx, dy, name.clone()))
                                } else {
                                    None
                                }
                            })
                            .min_by_key(|(row_steps, dx, dy, _)| (*row_steps, *dx, *dy))
                            .map(|(_, _, _, n)| n)
                    }
                    _ => None,
                }
                .unwrap_or_else(|| cur.clone())
            } else {
                order[0].clone()
            }
        } else {
            order[0].clone()
        };

        select_single_spatial_item(
            &widgets,
            &self.selected_items,
            &target_name,
            &self.on_selection_changed,
        );

        // Asegurar que el icono seleccionado sea visible dentro del ScrolledWindow y mantener el foco en el lienzo
        if let Some(data_rc) = widgets.get(&target_name) {
            let d = data_rc.borrow();
            let (_, py) = d.pos.get();
            let cell_h = self.current_metrics().cell_height() as f64;
            let vadj = self.container.vadjustment();
            let top = vadj.value();
            let page = vadj.page_size();
            if page > 0.0 {
                let item_top = (py - MARGIN_TOP).max(0) as f64;
                let item_bottom = py as f64 + cell_h + 16.0;
                if item_top < top {
                    vadj.set_value(item_top);
                } else if item_bottom > top + page {
                    vadj.set_value((item_bottom - page).max(0.0));
                }
            }
        }
        self.fixed_canvas.grab_focus();
        true
    }

    pub fn item_names_ordered(&self) -> Vec<String> {
        self.item_order.borrow().clone()
    }

    pub fn selected_item_name(&self) -> Option<String> {
        let sel = self.selected_items.borrow();
        let order = self.item_order.borrow();
        order
            .iter()
            .find(|name| sel.contains(*name))
            .or_else(|| sel.iter().next())
            .cloned()
    }

    pub fn select_item_by_name(&self, target_name: &str) -> bool {
        if !self.item_widgets.borrow().contains_key(target_name) {
            let target_pos = self
                .populate
                .borrow()
                .items
                .iter()
                .position(|it| it.name == target_name);
            if let Some(pos) = target_pos {
                self.materialize_until(pos.saturating_add(32));
            }
        }
        let widgets = self.item_widgets.borrow();
        if !widgets.contains_key(target_name) {
            return false;
        }
        select_single_spatial_item(
            &widgets,
            &self.selected_items,
            target_name,
            &self.on_selection_changed,
        );
        drop(widgets);
        self.scroll_item_into_view(target_name);
        self.fixed_canvas.grab_focus();
        true
    }

    pub fn scroll_item_into_view(&self, target_name: &str) {
        let widgets = self.item_widgets.borrow();
        let Some(data_rc) = widgets.get(target_name) else {
            return;
        };
        let d = data_rc.borrow();
        let (px, py) = d.pos.get();
        let metrics = self.current_metrics();
        let cell_h = metrics.cell_height() as f64;
        let cell_w = metrics.cell_width() as f64;
        let vadj = self.container.vadjustment();
        let top = vadj.value();
        let page = vadj.page_size();
        if page > 0.0 {
            let item_top = (py - MARGIN_TOP).max(0) as f64;
            let item_bottom = py as f64 + cell_h + 16.0;
            if item_top < top {
                vadj.set_value(item_top);
            } else if item_bottom > top + page {
                vadj.set_value((item_bottom - page).max(0.0));
            }
        }
        let hadj = self.container.hadjustment();
        let left = hadj.value();
        let hpage = hadj.page_size();
        let inset = self.sidebar_inset.get().max(0) as f64;
        if hpage > inset {
            let item_left = (px - MARGIN_LEFT).max(0) as f64;
            let item_right = inset + px as f64 + cell_w + 16.0;
            if item_left < left {
                hadj.set_value(item_left);
            } else if item_right > left + hpage {
                hadj.set_value((item_right - hpage).max(0.0));
            }
        }
    }

    pub fn get_selected_item_and_widget(
        &self,
        items: &[FileItem],
    ) -> Option<(FileItem, gtk4::Widget)> {
        let sel = self.selected_items.borrow();
        if sel.is_empty() {
            return None;
        }
        let order = self.item_order.borrow();
        let selected_name = order
            .iter()
            .find(|name| sel.contains(*name))
            .or_else(|| sel.iter().next())?;
        let item = items.iter().find(|it| &it.name == selected_name)?.clone();
        let widget = self
            .item_widgets
            .borrow()
            .get(selected_name)
            .map(|data| data.borrow().widget.clone().upcast())?;
        Some((item, widget))
    }

    pub fn get_selected_items(&self, items: &[FileItem]) -> Vec<FileItem> {
        let sel = self.selected_items.borrow();
        if sel.is_empty() {
            return Vec::new();
        }
        items
            .iter()
            .filter(|it| sel.contains(&it.name))
            .cloned()
            .collect()
    }

    pub fn refresh_cut_states(&self) {
        for data in self.item_widgets.borrow().values() {
            let d = data.borrow();
            crate::views::sync_cut_css_class(&d.widget, &d.item.path);
        }
    }

    pub fn select_all(&self) {
        let widgets = self.item_widgets.borrow();
        let order = self.item_order.borrow();
        let mut sel = self.selected_items.borrow_mut();
        sel.clear();
        for name in order.iter() {
            sel.insert(name.clone());
        }
        for (name, data) in widgets.iter() {
            data.borrow().widget.add_css_class("selected");
            sel.insert(name.clone());
        }
        let count = sel.len();
        drop(sel);
        (self.on_selection_changed)(count);
    }

    fn viewport_width(&self) -> i32 {
        let page_w = self.container.hadjustment().page_size().floor() as i32;
        let raw = if page_w > 0 {
            page_w
        } else {
            self.container.width()
        };
        if raw > 0 {
            (raw - self.sidebar_inset.get().max(0)).max(1)
        } else {
            0
        }
    }

    pub fn set_top_inset(&self, inset: i32) {
        self.fixed_canvas.set_margin_top(inset.max(0));
    }

    pub fn set_bottom_inset(&self, inset: i32) {
        self.fixed_canvas.set_margin_bottom(inset.max(0));
    }

    pub fn set_sidebar_inset(&self, inset: i32) {
        let next = inset.max(0);
        if self.sidebar_inset.replace(next) == next {
            return;
        }
        self.fixed_canvas.set_margin_start(next);
        self.bg_area.queue_draw();
        let vw = self.viewport_width();
        if vw > 0 && *self.layout_mode.borrow() == LayoutMode::Auto {
            let metrics = self.current_metrics();
            let new_cols = columns_for_width(vw, metrics.cell_width());
            self.last_auto_cols.set(new_cols);
            self.make_weak().relayout_auto_grid_with_width(vw, false);
        }
    }

    fn setup_resize_reflow(&self) {
        let weak_helper = self.make_weak();
        let hadj = self.container.hadjustment();
        hadj.connect_page_size_notify(move |adj| {
            let raw_width = adj.page_size().floor() as i32;
            if raw_width <= 0 {
                return;
            }
            let new_width = (raw_width - weak_helper.sidebar_inset.get().max(0)).max(1);
            if *weak_helper.layout_mode.borrow() != LayoutMode::Auto {
                return;
            }
            let metrics = icon_metrics_with_info(
                weak_helper.active_icon_size.get(),
                weak_helper.grid_spacing.get(),
                weak_helper.show_item_info.get(),
                weak_helper.label_position_right.get(),
            );
            let new_cols = columns_for_width(new_width, metrics.cell_width());
            let prev_cols = weak_helper.last_auto_cols.get();
            if new_cols != prev_cols {
                weak_helper.last_auto_cols.set(new_cols);
                weak_helper.relayout_auto_grid_with_width(new_width, prev_cols > 0);
            }
        });
    }

    fn setup_scroll_and_lazy_thumbnails(&self) {
        let view_scroll = self.clone();
        let vadj = self.container.vadjustment();
        vadj.connect_value_changed(move |adj| {
            let page = adj.page_size();
            let upper = adj.upper();
            if page > 0.0 && upper > 0.0 && adj.value() + page >= upper - 700.0 {
                let needs_more = {
                    let mut pop = view_scroll.populate.borrow_mut();
                    if pop.materialized < pop.items.len() {
                        let next_target = (pop.materialized + ICON_SCROLL_CHUNK).min(pop.items.len());
                        if next_target > pop.target_limit {
                            pop.target_limit = next_target;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if needs_more {
                    view_scroll.schedule_populate_pump();
                }
            }
            view_scroll.schedule_visible_thumbnails();
        });

        let view_page = self.clone();
        let vadj_page = self.container.vadjustment();
        vadj_page.connect_page_size_notify(move |_| {
            view_page.schedule_visible_thumbnails();
        });
    }

    fn schedule_visible_thumbnails(&self) {
        {
            let mut pop = self.populate.borrow_mut();
            if let Some(id) = pop.thumb_debounce.take() {
                id.remove();
            }
        }
        let view = self.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(35), move || {
            view.populate.borrow_mut().thumb_debounce = None;
            view.request_visible_thumbnails();
        });
        self.populate.borrow_mut().thumb_debounce = Some(id);
    }

    fn request_visible_thumbnails(&self) {
        let vadj = self.container.vadjustment();
        let scroll_y = vadj.value();
        let page_h = vadj.page_size().max(700.0);
        let min_y = scroll_y - page_h * 0.5;
        let max_y = scroll_y + page_h * 1.6;
        let icon_size = self.active_icon_size.get();
        let show_info = self.show_item_info.get();
        let show_preview = self.show_icon_preview.get();

        let widgets = self.item_widgets.borrow();
        for data_rc in widgets.values() {
            let d = data_rc.borrow();
            let (_, py) = d.pos.get();
            let y_f = py as f64;
            if y_f >= min_y && y_f <= max_y {
                if show_preview {
                    crate::views::request_item_image_thumbnail_if_needed(
                        &d.image,
                        &d.item,
                        icon_size,
                        Some("branches-item-thumb"),
                    );
                }
                if show_info {
                    crate::views::request_item_info_if_needed(&d.info_label, &d.item);
                }
            }
        }
    }

    fn materialize_until(&self, limit: usize) {
        let (target_gen, new_limit) = {
            let mut pop = self.populate.borrow_mut();
            let capped = limit.min(pop.items.len());
            if capped > pop.target_limit {
                pop.target_limit = capped;
            }
            (pop.generation, pop.target_limit)
        };
        while self.populate.borrow().generation == target_gen
            && self.populate.borrow().materialized < new_limit
        {
            let added = self.materialize_next_chunk(ICON_IDLE_CHUNK * 2);
            if added == 0 {
                break;
            }
        }
        self.request_visible_thumbnails();
    }

    fn schedule_populate_pump(&self) {
        let gen = {
            let mut pop = self.populate.borrow_mut();
            if pop.pump_scheduled || pop.materialized >= pop.target_limit {
                return;
            }
            pop.pump_scheduled = true;
            pop.generation
        };
        let view = self.clone();
        glib::idle_add_local(move || {
            {
                let mut pop = view.populate.borrow_mut();
                if pop.generation != gen {
                    return glib::ControlFlow::Break;
                }
                if pop.materialized >= pop.target_limit || pop.materialized >= pop.items.len() {
                    pop.pump_scheduled = false;
                    return glib::ControlFlow::Break;
                }
            }
            let added = view.materialize_next_chunk(ICON_IDLE_CHUNK);
            let done = {
                let mut pop = view.populate.borrow_mut();
                if pop.generation != gen {
                    true
                } else if added == 0
                    || pop.materialized >= pop.target_limit
                    || pop.materialized >= pop.items.len()
                {
                    pop.pump_scheduled = false;
                    true
                } else {
                    false
                }
            };
            if done {
                view.schedule_visible_thumbnails();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn materialize_next_chunk(&self, max_count: usize) -> usize {
        let (
            start_idx,
            end_idx,
            current_mode,
            metrics,
            viewport_w,
            cols,
            folder,
            is_grouped,
        ) = {
            let pop = self.populate.borrow();
            let limit = pop.target_limit.min(pop.items.len());
            if pop.materialized >= limit {
                return 0;
            }
            let end = (pop.materialized + max_count).min(limit);
            (
                pop.materialized,
                end,
                pop.current_mode,
                pop.metrics,
                pop.viewport_w,
                pop.cols.max(1),
                pop.folder.clone(),
                pop.groups
                    .as_ref()
                    .is_some_and(|g| g.len() == pop.items.len()),
            )
        };

        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let mut new_positions_to_save: HashMap<String, (i32, i32)> = HashMap::new();
        let mut added = 0usize;
        let mut selection_updated = false;

        for idx in start_idx..end_idx {
            let (item, grp_opt, pos_x, pos_y, should_select, tags_map_ref) = {
                let mut pop = self.populate.borrow_mut();
                let item = pop.items[idx].clone();
                let grp_opt = if is_grouped {
                    pop.groups.as_ref().and_then(|g| g.get(idx).cloned())
                } else {
                    None
                };
                let (pos_x, pos_y) = if let Some(ref grp) = grp_opt {
                    if pop.last_group.as_deref() != Some(grp.as_str()) {
                        if pop.last_group.is_some() && pop.next_col > 0 {
                            pop.cur_y += cell_h;
                            pop.next_col = 0;
                        }
                        if pop.last_group.is_some() {
                            pop.cur_y += 10;
                        }
                        pop.last_group = Some(grp.clone());
                        let group_count = pop
                            .groups
                            .as_ref()
                            .map(|g| {
                                g[idx..]
                                    .iter()
                                    .take_while(|label| label.as_str() == grp.as_str())
                                    .count()
                            })
                            .unwrap_or(1);
                        let hdr = build_icon_group_header(
                            grp,
                            group_count,
                            (viewport_w - 2 * MARGIN_LEFT).max(200),
                        );
                        self.fixed_canvas
                            .put(&hdr, MARGIN_LEFT as f64, pop.cur_y as f64);
                        self.group_headers.borrow_mut().push(hdr.upcast());
                        pop.cur_y += 30;
                    }
                    let x = MARGIN_LEFT + pop.next_col * cell_w;
                    let y = pop.cur_y;
                    pop.next_col += 1;
                    if pop.next_col >= cols {
                        pop.next_col = 0;
                        pop.cur_y += cell_h;
                    }
                    (x, y)
                } else if current_mode != LayoutMode::Auto
                    && pop.db_positions.contains_key(&item.name)
                {
                    let pos = pop.db_positions[&item.name];
                    if current_mode == LayoutMode::SnapToGrid {
                        snap_to_grid_cell(pos.0, pos.1, cell_w, cell_h)
                    } else {
                        (pos.0, pos.1)
                    }
                } else {
                    while pop.occupied_slots.contains(&(pop.next_col, pop.next_row)) {
                        pop.next_col += 1;
                        if pop.next_col >= cols {
                            pop.next_col = 0;
                            row_advance(&mut pop.next_row);
                        }
                    }
                    let x = MARGIN_LEFT + pop.next_col * cell_w;
                    let y = MARGIN_TOP + pop.next_row * cell_h;
                    let slot = (pop.next_col, pop.next_row);
                    pop.occupied_slots.insert(slot);
                    pop.next_col += 1;
                    if pop.next_col >= cols {
                        pop.next_col = 0;
                        row_advance(&mut pop.next_row);
                    }
                    if current_mode != LayoutMode::Auto {
                        new_positions_to_save.insert(item.name.clone(), (x, y));
                    }
                    (x, y)
                };

                pop.max_x = pop.max_x.max(pos_x + cell_w);
                pop.max_y = pop.max_y.max(pos_y + cell_h);
                pop.materialized = idx + 1;
                let should_select = pop.pending_select.remove(&item.name);
                let tags_clone = if pop.tags_map.is_empty() {
                    None
                } else {
                    Some(pop.tags_map.clone())
                };
                (item, grp_opt, pos_x, pos_y, should_select, tags_clone)
            };
            let _ = grp_opt;

            let empty_tags = HashMap::new();
            let tags_ref = tags_map_ref.as_ref().unwrap_or(&empty_tags);
            let pos_cell = Rc::new(Cell::new((pos_x, pos_y)));
            let (widget, image, info_label) =
                self.create_spatial_icon_widget(&item, pos_cell.clone(), metrics, tags_ref);
            let already_selected = self.selected_items.borrow().contains(&item.name);
            if should_select || already_selected {
                widget.add_css_class("selected");
                if should_select {
                    self.selected_items.borrow_mut().insert(item.name.clone());
                    selection_updated = true;
                }
            }
            self.fixed_canvas.put(&widget, pos_x as f64, pos_y as f64);

            let data = Rc::new(RefCell::new(ItemWidgetData {
                widget,
                image,
                info_label,
                item: item.clone(),
                pos: pos_cell,
            }));
            self.item_widgets
                .borrow_mut()
                .insert(item.name.clone(), data);
            added += 1;
        }

        if selection_updated {
            let sel_count = self.selected_items.borrow().len();
            if sel_count > 0 {
                (self.on_selection_changed)(sel_count);
            }
        }

        if !new_positions_to_save.is_empty() {
            if let Ok(mut conn) = db::open_db() {
                let _ = db::save_all_positions(&mut conn, &folder, &new_positions_to_save);
            }
        }

        let (max_x, max_y) = {
            let pop = self.populate.borrow();
            (pop.max_x, pop.max_y)
        };
        let min_w = if current_mode == LayoutMode::Auto || (viewport_w > 0 && max_x <= viewport_w) {
            1
        } else {
            max_x + 24
        };
        self.fixed_canvas.set_size_request(min_w, max_y + 80);
        added
    }

    fn make_weak(&self) -> IconViewWeak {
        IconViewWeak {
            container: self.container.clone(),
            fixed: self.fixed_canvas.clone(),
            current_folder: self.current_folder.clone(),
            can_create_here: self.can_create_here.clone(),
            layout_mode: self.layout_mode.clone(),
            active_icon_size: self.active_icon_size.clone(),
            grid_spacing: self.grid_spacing.clone(),
            show_item_info: self.show_item_info.clone(),
            label_position_right: self.label_position_right.clone(),
            sidebar_inset: self.sidebar_inset.clone(),
            last_auto_cols: self.last_auto_cols.clone(),
            anim_gen: self.anim_gen.clone(),
            is_animating: self.is_animating.clone(),
            item_order: self.item_order.clone(),
            item_group_map: self.item_group_map.clone(),
            group_headers: self.group_headers.clone(),
            item_widgets: self.item_widgets.clone(),
            pending_select_names: self.pending_select_names.clone(),
            populate: self.populate.clone(),
            on_navigate: self.on_navigate.clone(),
        }
    }

    pub fn layout_mode(&self) -> LayoutMode {
        *self.layout_mode.borrow()
    }

    pub fn set_layout_mode(&self, mode: LayoutMode) {
        *self.layout_mode.borrow_mut() = mode;
        let folder = self.current_folder.borrow().clone();
        if let Ok(conn) = db::open_db() {
            let _ = db::set_layout_mode(&conn, &folder, mode);
        }
        match mode {
            LayoutMode::Auto => {
                let vw = self.viewport_width();
                let metrics = self.current_metrics();
                self.last_auto_cols
                    .set(columns_for_width(vw, metrics.cell_width()));
                self.make_weak().relayout_auto_grid_with_width(vw, true);
            }
            LayoutMode::SnapToGrid => {
                self.make_weak().snap_existing_to_grid();
            }
            LayoutMode::Freeform => {}
        }
    }

    pub fn set_layout_mode_in_db(&self, mode: LayoutMode) {
        *self.layout_mode.borrow_mut() = mode;
        let folder = self.current_folder.borrow().clone();
        if let Ok(conn) = db::open_db() {
            let _ = db::set_layout_mode(&conn, &folder, mode);
        }
    }

    pub fn align_to_grid(&self) {
        let mode = *self.layout_mode.borrow();
        if mode == LayoutMode::Auto {
            let vw = self.viewport_width();
            let metrics = self.current_metrics();
            self.last_auto_cols
                .set(columns_for_width(vw, metrics.cell_width()));
            self.make_weak().relayout_auto_grid_with_width(vw, true);
        } else {
            self.make_weak().snap_existing_to_grid();
        }
    }

    #[allow(dead_code)]
    pub fn rearrange_grid(&self) {
        self.make_weak().rearrange(false);
    }

    pub fn current_metrics(&self) -> IconGridMetrics {
        icon_metrics_with_info(
            self.active_icon_size.get(),
            self.grid_spacing.get(),
            self.show_item_info.get(),
            self.label_position_right.get(),
        )
    }

    pub fn set_view_options(&self, cfg: &BranchesConfig) {
        crate::views::apply_text_size_css_class(&self.root_overlay, cfg.text_size);
        self.set_layout_preferences(cfg.clamped_icon_size(), cfg.clamped_grid_spacing());
        self.set_show_item_info(cfg.show_item_info);

        // Mostrar ícono de vista previa
        let prev_preview = self.show_icon_preview.replace(cfg.icon_show_preview);
        if prev_preview != cfg.icon_show_preview {
            let icon_px = self.active_icon_size.get();
            if !cfg.icon_show_preview {
                for data_rc in self.item_widgets.borrow().values() {
                    let d = data_rc.borrow();
                    crate::views::apply_item_gicon_or_tinted_folder(&d.image, &d.item, icon_px);
                    d.image.set_pixel_size(icon_px);
                    d.image.remove_css_class("branches-item-thumb");
                    d.image.set_widget_name("thumb:pending");
                }
            } else {
                self.schedule_visible_thumbnails();
            }
        }

        // Fondo de la vista de íconos (Predeterminado / Color / Imagen)
        {
            let mut st = self.bg_state.borrow_mut();
            let img_changed = st.image_path != cfg.icon_bg_image || st.mode != cfg.icon_bg_mode;
            st.mode = cfg.icon_bg_mode.clone();
            st.color_hex = cfg.icon_bg_color.clone();
            st.image_path = cfg.icon_bg_image.clone();
            if st.mode == "image" && !st.image_path.is_empty() {
                if img_changed || st.pixbuf.is_none() {
                    st.pixbuf = gdk_pixbuf::Pixbuf::from_file(&st.image_path).ok();
                }
            } else {
                st.pixbuf = None;
            }
            let has_custom = st.mode == "color" || (st.mode == "image" && st.pixbuf.is_some());
            if has_custom {
                self.container.add_css_class("has-custom-bg");
                self.fixed_canvas.add_css_class("has-custom-bg");
            } else {
                self.container.remove_css_class("has-custom-bg");
                self.fixed_canvas.remove_css_class("has-custom-bg");
            }
        }
        self.bg_area.queue_draw();

        // Refrescar visibilidad de extensiones en las etiquetas existentes
        for data_rc in self.item_widgets.borrow().values() {
            let d = data_rc.borrow();
            if let Some(lbl) = crate::views::find_item_label_widget(
                d.widget.upcast_ref(),
                &d.item.name,
            ) {
                let display_name = crate::operations::display_item_name(
                    &d.item.name,
                    d.item.is_dir,
                    cfg.show_all_filename_extensions,
                );
                if lbl.label().as_str() != display_name {
                    lbl.set_label(&display_name);
                }
            }
        }

        // Posición de la etiqueta (Abajo / Derecha)
        let want_right = cfg.icon_label_position == "right";
        if self.label_position_right.replace(want_right) != want_right {
            let (items_clone, groups_clone) = {
                let pop = self.populate.borrow();
                (pop.items.clone(), pop.groups.clone())
            };
            if !items_clone.is_empty() {
                self.set_items_grouped(&items_clone, groups_clone.as_deref());
            }
        }
    }

    /// Activa o desactiva la línea azul de información extra bajo los iconos (dimensiones, tamaño o elementos).
    pub fn set_show_item_info(&self, show: bool) {
        if self.show_item_info.get() == show {
            return;
        }
        self.show_item_info.set(show);
        let metrics = self.current_metrics();
        self.populate.borrow_mut().metrics = metrics;
        for data_rc in self.item_widgets.borrow().values() {
            let d = data_rc.borrow();
            d.info_label.set_visible(show);
            d.widget.set_height_request(metrics.box_height);
        }
        let mode = *self.layout_mode.borrow();
        let viewport_w = self.viewport_width();
        if mode == LayoutMode::Auto {
            self.make_weak()
                .relayout_auto_grid_with_width(viewport_w, true);
        } else if mode == LayoutMode::SnapToGrid {
            self.make_weak().snap_existing_to_grid();
        }
        if show {
            self.schedule_visible_thumbnails();
        }
    }

    /// Actualiza el tamaño predeterminado de iconos/carpetas y el espaciado de cuadrícula
    /// (listo para invocarse en vivo desde futuros ajustes o vistas de opciones de Branches).
    pub fn set_layout_preferences(&self, default_icon_size: i32, grid_spacing: i32) {
        let clamped_default = clamp_branches_icon_size(default_icon_size);
        let clamped_spacing = clamp_grid_spacing(grid_spacing);
        self.default_icon_size.set(clamped_default);
        self.grid_spacing.set(clamped_spacing);

        let effective_size = self
            .folder_icon_override
            .get()
            .map(clamp_branches_icon_size)
            .unwrap_or(clamped_default);
        self.apply_active_metrics(effective_size, clamped_spacing);
    }

    fn apply_active_metrics(&self, icon_size: i32, grid_spacing: i32) {
        let clamped_size = clamp_branches_icon_size(icon_size);
        let clamped_spacing = clamp_grid_spacing(grid_spacing);
        let prev_size = self.active_icon_size.get();
        let prev_spacing = self.grid_spacing.get();
        if clamped_size == prev_size && clamped_spacing == prev_spacing {
            return;
        }
        let size_changed = clamped_size != prev_size;
        self.active_icon_size.set(clamped_size);
        self.grid_spacing.set(clamped_spacing);
        let metrics = self.current_metrics();
        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let viewport_w = self.viewport_width();
        let cols = columns_for_width(viewport_w, cell_w);

        let widgets_map = self.item_widgets.borrow();
        if widgets_map.is_empty() {
            return;
        }

        let mode = *self.layout_mode.borrow();
        if mode == LayoutMode::Auto {
            drop(widgets_map);
            for data_rc in self.item_widgets.borrow().values() {
                let d = data_rc.borrow();
                if size_changed {
                    d.image
                        .set_size_request(metrics.icon_size, metrics.icon_size);
                    malus_de_ui::icon_selection::update_icon_slot_size(
                        &d.widget,
                        metrics.icon_size,
                    );
                    d.image.set_widget_name("");
                    d.image.set_pixel_size(metrics.icon_size);
                    crate::views::apply_item_gicon_or_tinted_folder(
                        &d.image,
                        &d.item,
                        metrics.icon_size,
                    );
                }
                d.widget.set_width_request(metrics.box_width);
                d.widget.set_height_request(metrics.box_height);
            }
            self.populate.borrow_mut().metrics = metrics;
            self.last_auto_cols
                .set(if viewport_w > 0 { cols } else { 0 });
            self.make_weak()
                .relayout_auto_grid_with_width(viewport_w, true);
            if size_changed {
                self.schedule_visible_thumbnails();
            }
            return;
        }

        let mut max_x = 400;
        let mut max_y = 300;
        let mut ordered: Vec<_> = widgets_map.values().cloned().collect();
        ordered.sort_by_key(|d| {
            let p = d.borrow().pos.get();
            (p.1, p.0)
        });

        let mut used_slots: HashSet<(i32, i32)> = HashSet::new();
        let mut moves = Vec::new();
        for data_rc in ordered {
            let d = data_rc.borrow();
            if size_changed {
                d.image
                    .set_size_request(metrics.icon_size, metrics.icon_size);
                malus_de_ui::icon_selection::update_icon_slot_size(&d.widget, metrics.icon_size);
                d.image.set_widget_name("");
                d.image.set_pixel_size(metrics.icon_size);
                crate::views::apply_item_gicon_or_tinted_folder(
                    &d.image,
                    &d.item,
                    metrics.icon_size,
                );
            }
            d.widget.set_width_request(metrics.box_width);
            d.widget.set_height_request(metrics.box_height);
            let (mut px, mut py) = d.pos.get();

            if mode == LayoutMode::SnapToGrid {
                let mut col = ((px - MARGIN_LEFT + cell_w / 2) / cell_w).max(0);
                let mut row = ((py - MARGIN_TOP + cell_h / 2) / cell_h).max(0);
                while used_slots.contains(&(col, row)) {
                    col += 1;
                    if col >= cols {
                        col = 0;
                        row += 1;
                    }
                }
                used_slots.insert((col, row));
                let target_x = MARGIN_LEFT + col * cell_w;
                let target_y = MARGIN_TOP + row * cell_h;
                let start_pos = current_canvas_pos(
                    &self.fixed_canvas,
                    &d.widget,
                    (px, py),
                    self.is_animating.get(),
                );
                px = target_x;
                py = target_y;
                d.pos.set((px, py));
                if (start_pos.0 - px as f64).abs() >= 1.0 || (start_pos.1 - py as f64).abs() >= 1.0
                {
                    moves.push((d.widget.clone(), start_pos, (px as f64, py as f64)));
                }
            }

            max_x = max_x.max(px + cell_w);
            max_y = max_y.max(py + cell_h);
        }

        let min_w = if max_x <= viewport_w { 1 } else { max_x + 24 };
        animate_grid_moves(
            &self.fixed_canvas,
            &self.anim_gen,
            &self.is_animating,
            moves,
            (min_w, max_y + 80),
            GRID_REORDER_ANIM_MS,
        );
        self.populate.borrow_mut().metrics = metrics;
        if size_changed {
            self.schedule_visible_thumbnails();
        }
    }

    pub fn widget(&self) -> &gtk4::Overlay {
        &self.root_overlay
    }

    #[allow(dead_code)]
    pub fn set_items(&self, items: &[FileItem]) {
        self.set_items_grouped(items, None);
    }

    pub fn request_animated_reorder(&self) {
        self.animate_next_layout.set(true);
    }

    pub fn set_items_grouped(&self, items: &[FileItem], groups: Option<&[String]>) {
        let animate_reorder = self.animate_next_layout.replace(false);
        let is_grouped = groups.is_some_and(|g| g.len() == items.len());
        let can_animate_reorder = animate_reorder
            && !items.is_empty()
            && {
                let widgets = self.item_widgets.borrow();
                widgets.len() == items.len()
                    && items.iter().all(|it| {
                        widgets
                            .get(&it.name)
                            .is_some_and(|d| d.borrow().item.path == it.path)
                    })
            };

        if can_animate_reorder {
            let current_mode = *self.layout_mode.borrow();
            if current_mode == LayoutMode::Auto || is_grouped {
                *self.active_drag_offset.borrow_mut() = None;
                {
                    let mut gmap = self.item_group_map.borrow_mut();
                    gmap.clear();
                    if let Some(grp_list) = groups.filter(|g| g.len() == items.len()) {
                        for (item, grp) in items.iter().zip(grp_list.iter()) {
                            gmap.insert(item.name.clone(), grp.clone());
                        }
                    }
                }
                {
                    let mut order = self.item_order.borrow_mut();
                    order.clear();
                    order.extend(items.iter().map(|it| it.name.clone()));
                }
                {
                    let widgets = self.item_widgets.borrow();
                    for it in items {
                        if let Some(data_rc) = widgets.get(&it.name) {
                            data_rc.borrow_mut().item = it.clone();
                        }
                    }
                }
                let vw = self.viewport_width();
                let metrics = self.current_metrics();
                self.last_auto_cols
                    .set(if vw > 0 { columns_for_width(vw, metrics.cell_width()) } else { 0 });
                self.make_weak().relayout_auto_grid_with_width(vw, true);
                return;
            }
        }

        // Cancelar cualquier animación o población progresiva previa al cambiar/recargar carpeta
        self.anim_gen.set(self.anim_gen.get().wrapping_add(1));
        self.is_animating.set(false);
        *self.active_drag_offset.borrow_mut() = None;
        {
            let mut pop = self.populate.borrow_mut();
            pop.generation = pop.generation.wrapping_add(1);
            pop.pump_scheduled = false;
            if let Some(id) = pop.thumb_debounce.take() {
                id.remove();
            }
            pop.items.clear();
            pop.groups = None;
            pop.db_positions.clear();
            pop.occupied_slots.clear();
            pop.pending_select.clear();
            pop.materialized = 0;
            pop.target_limit = 0;
        }

        // Limpiar widgets anteriores (excepto el rectángulo de selección elástica si existe)
        let mut child = self.fixed_canvas.first_child();
        while let Some(c) = child {
            let next = c.next_sibling();
            if !c.has_css_class("branches-selection-marquee") {
                self.fixed_canvas.remove(&c);
            }
            child = next;
        }
        self.group_headers.borrow_mut().clear();
        {
            let mut gmap = self.item_group_map.borrow_mut();
            gmap.clear();
            if let Some(grp_list) = groups.filter(|g| g.len() == items.len()) {
                for (item, grp) in items.iter().zip(grp_list.iter()) {
                    gmap.insert(item.name.clone(), grp.clone());
                }
            }
        }
        self.item_widgets.borrow_mut().clear();
        self.item_order.borrow_mut().clear();
        self.selected_items.borrow_mut().clear();
        let pending_select = std::mem::take(&mut *self.pending_select_names.borrow_mut());
        if pending_select.is_empty() {
            (self.on_selection_changed)(0);
        }

        if items.is_empty() {
            self.fixed_canvas.set_size_request(1, 300);
            return;
        }

        let folder = items[0]
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/"));
        *self.current_folder.borrow_mut() = folder.clone();

        // Cargar posiciones, modo de layout y tamaño personalizado de carpeta desde SQLite
        // (en vistas virtuales como Etiquetas, Recientes o Aplicaciones siempre usamos AutoGrid limpio)
        let mut db_positions = HashMap::new();
        let mut current_mode = LayoutMode::Auto;
        let mut folder_override = None;

        if !self.is_virtual.get() {
            if let Ok(conn) = db::open_db() {
                db_positions = db::get_positions(&conn, &folder);
                current_mode = db::get_layout_mode(&conn, &folder);
                folder_override = db::get_folder_icon_size(&conn, &folder);
            }
        }
        *self.layout_mode.borrow_mut() = current_mode;
        self.folder_icon_override.set(folder_override);
        let active_size = folder_override
            .map(clamp_branches_icon_size)
            .unwrap_or_else(|| self.default_icon_size.get());
        self.active_icon_size.set(active_size);

        let metrics = self.current_metrics();
        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let viewport_w = self.viewport_width();
        let cols = columns_for_width(viewport_w, cell_w);
        self.last_auto_cols
            .set(if viewport_w > 0 { cols } else { 0 });

        let mut occupied_slots: HashSet<(i32, i32)> = HashSet::new();
        if current_mode != LayoutMode::Auto {
            for (_, (x, y)) in &db_positions {
                let col = ((*x - MARGIN_LEFT + cell_w / 2) / cell_w).max(0);
                let row = ((*y - MARGIN_TOP + cell_h / 2) / cell_h).max(0);
                occupied_slots.insert((col, row));
            }
        }

        // Registrar el orden completo inmediatamente para typeahead y selección global
        {
            let mut order = self.item_order.borrow_mut();
            order.reserve(items.len());
            for it in items {
                order.push(it.name.clone());
            }
        }

        let tags_map = crate::views::load_tags_map();
        let scroll_target_name: Option<String> = if pending_select.is_empty() {
            None
        } else {
            items
                .iter()
                .find(|it| pending_select.contains(&it.name))
                .map(|it| it.name.clone())
        };
        let pending_max_pos = if pending_select.is_empty() {
            None
        } else {
            items
                .iter()
                .enumerate()
                .filter(|(_, it)| pending_select.contains(&it.name))
                .map(|(idx, _)| idx)
                .max()
        };
        let initial_target = items
            .len()
            .min(ICON_INITIAL_BATCH)
            .max(pending_max_pos.map(|p| (p + 32).min(items.len())).unwrap_or(0));
        {
            let mut pop = self.populate.borrow_mut();
            pop.items = items.to_vec();
            pop.groups = groups
                .filter(|g| g.len() == items.len())
                .map(|g| g.to_vec());
            pop.db_positions = db_positions;
            pop.occupied_slots = occupied_slots;
            pop.pending_select = pending_select;
            pop.tags_map = tags_map;
            pop.folder = folder;
            pop.current_mode = current_mode;
            pop.metrics = metrics;
            pop.viewport_w = viewport_w;
            pop.cols = cols;
            pop.next_col = 0;
            pop.next_row = 0;
            pop.cur_y = MARGIN_TOP;
            pop.last_group = None;
            pop.max_x = 400;
            pop.max_y = 300;
            pop.materialized = 0;
            pop.target_limit = initial_target;
        }

        // Primer lote síncrono inmediato para que el primer fotograma ya muestre la carpeta
        let first_sync = pending_max_pos
            .map(|p| (p + 16).min(initial_target).max(ICON_SYNC_FIRST_PAINT))
            .unwrap_or(ICON_SYNC_FIRST_PAINT);
        self.materialize_next_chunk(first_sync);
        self.request_visible_thumbnails();

        if let Some(target_name) = scroll_target_name {
            let container_c = self.container.clone();
            let widgets_c = self.item_widgets.clone();
            let metrics = self.current_metrics();
            glib::idle_add_local_once(move || {
                let widgets = widgets_c.borrow();
                if let Some(data_rc) = widgets.get(&target_name) {
                    let (px, py) = data_rc.borrow().pos.get();
                    let cell_h = metrics.cell_height() as f64;
                    let cell_w = metrics.cell_width() as f64;
                    let vadj = container_c.vadjustment();
                    let page = vadj.page_size();
                    if page > 0.0 {
                        let item_top = (py - MARGIN_TOP).max(0) as f64;
                        let item_bottom = py as f64 + cell_h + 16.0;
                        if item_top < vadj.value() {
                            vadj.set_value(item_top);
                        } else if item_bottom > vadj.value() + page {
                            vadj.set_value((item_bottom - page).max(0.0));
                        }
                    }
                    let hadj = container_c.hadjustment();
                    let hpage = hadj.page_size();
                    if hpage > 0.0 {
                        let item_left = (px - MARGIN_LEFT).max(0) as f64;
                        let item_right = px as f64 + cell_w + 16.0;
                        if item_left < hadj.value() {
                            hadj.set_value(item_left);
                        } else if item_right > hadj.value() + hpage {
                            hadj.set_value((item_right - hpage).max(0.0));
                        }
                    }
                }
            });
        }

        // Si el lote inicial aún tiene elementos pendientes, continuar en idle sin bloquear la UI
        if self.populate.borrow().materialized < initial_target {
            self.schedule_populate_pump();
        }
    }

    /// Sincroniza incrementalmente el contenido de la carpeta actual (altas/bajas externas)
    /// sin destruir ni reconstruir los widgets existentes, evitando parpadeos.
    pub fn sync_items_incremental(&self, items: &[FileItem]) -> bool {
        // Si la carpeta está en carga progresiva (aún no se materializan todos los widgets),
        // comparamos contra el listado completo en `populate.items` para evitar materializar miles de widgets.
        let is_partial = {
            let pop = self.populate.borrow();
            pop.materialized < pop.items.len()
        };
        if is_partial {
            let same_order = {
                let pop = self.populate.borrow();
                pop.items.len() == items.len()
                    && pop
                        .items
                        .iter()
                        .zip(items.iter())
                        .all(|(a, b)| a.name == b.name && a.path == b.path && a.is_dir == b.is_dir)
            };
            if same_order {
                let new_by_name: HashMap<&str, &FileItem> =
                    items.iter().map(|it| (it.name.as_str(), it)).collect();
                let mut any_thumb_invalidated = false;
                for (name, data_rc) in self.item_widgets.borrow().iter() {
                    if let Some(updated) = new_by_name.get(name.as_str()) {
                        let mut data = data_rc.borrow_mut();
                        let content_changed =
                            data.item.modified != updated.modified || data.item.size != updated.size;
                        data.item = (*updated).clone();
                        if content_changed {
                            data.image.set_widget_name("");
                            data.info_label.set_widget_name("");
                            any_thumb_invalidated = true;
                        }
                    }
                }
                self.populate.borrow_mut().items = items.to_vec();
                if any_thumb_invalidated {
                    self.schedule_visible_thumbnails();
                }
                return false;
            }
            // La estructura cambió en una carpeta grande: reconstruir progresivamente sin congelar.
            let groups = self.populate.borrow().groups.clone();
            self.set_items_grouped(items, groups.as_deref());
            return true;
        }

        let new_by_name: HashMap<&str, &FileItem> =
            items.iter().map(|it| (it.name.as_str(), it)).collect();

        let removed_names: Vec<String> = self
            .item_widgets
            .borrow()
            .keys()
            .filter(|name| !new_by_name.contains_key(name.as_str()))
            .cloned()
            .collect();

        let mut structure_changed = !removed_names.is_empty();
        let mut selection_changed = false;

        if !removed_names.is_empty() {
            let removed_set: HashSet<&str> = removed_names.iter().map(|s| s.as_str()).collect();
            for name in &removed_names {
                if let Some(d_rc) = self.item_widgets.borrow_mut().remove(name) {
                    let w = &d_rc.borrow().widget;
                    if w.parent().is_some() {
                        self.fixed_canvas.remove(w);
                    }
                }
                if self.selected_items.borrow_mut().remove(name) {
                    selection_changed = true;
                }
            }
            self.item_order
                .borrow_mut()
                .retain(|n| !removed_set.contains(n.as_str()));
        }

        // Actualizar metadatos de elementos existentes sin recrear sus widgets
        let mut any_thumb_invalidated = false;
        for (name, data_rc) in self.item_widgets.borrow().iter() {
            if let Some(updated) = new_by_name.get(name.as_str()) {
                let mut data = data_rc.borrow_mut();
                let content_changed =
                    data.item.modified != updated.modified || data.item.size != updated.size;
                data.item = (*updated).clone();
                if content_changed {
                    data.image.set_widget_name("");
                    any_thumb_invalidated = true;
                }
            }
        }
        if any_thumb_invalidated {
            self.schedule_visible_thumbnails();
        }

        let new_items: Vec<&FileItem> = items
            .iter()
            .filter(|it| !self.item_widgets.borrow().contains_key(&it.name))
            .collect();

        if !new_items.is_empty() {
            structure_changed = true;
            let folder = self.current_folder.borrow().clone();
            let current_mode = *self.layout_mode.borrow();
            let metrics = self.current_metrics();
            let cell_w = metrics.cell_width();
            let cell_h = metrics.cell_height();
            let viewport_w = self.viewport_width();
            let cols = columns_for_width(viewport_w, cell_w);

            let db_positions = if current_mode != LayoutMode::Auto {
                db::open_db()
                    .map(|conn| db::get_positions(&conn, &folder))
                    .unwrap_or_default()
            } else {
                HashMap::new()
            };

            let mut occupied_slots: HashSet<(i32, i32)> = HashSet::new();
            for data_rc in self.item_widgets.borrow().values() {
                let (px, py) = data_rc.borrow().pos.get();
                let col = ((px - MARGIN_LEFT + cell_w / 2) / cell_w).max(0);
                let row = ((py - MARGIN_TOP + cell_h / 2) / cell_h).max(0);
                occupied_slots.insert((col, row));
            }

            let mut next_col = 0;
            let mut next_row = 0;
            let mut new_positions_to_save: HashMap<String, (i32, i32)> = HashMap::new();
            let mut pending_select = self.pending_select_names.borrow_mut();
            let tags_map = crate::views::load_tags_map();

            for item in new_items {
                let (pos_x, pos_y) =
                    if current_mode != LayoutMode::Auto && db_positions.contains_key(&item.name) {
                        let pos = db_positions[&item.name];
                        if current_mode == LayoutMode::SnapToGrid {
                            snap_to_grid_cell(pos.0, pos.1, cell_w, cell_h)
                        } else {
                            (pos.0, pos.1)
                        }
                    } else {
                        while occupied_slots.contains(&(next_col, next_row)) {
                            next_col += 1;
                            if next_col >= cols {
                                next_col = 0;
                                row_advance(&mut next_row);
                            }
                        }
                        let x = MARGIN_LEFT + next_col * cell_w;
                        let y = MARGIN_TOP + next_row * cell_h;
                        occupied_slots.insert((next_col, next_row));
                        next_col += 1;
                        if next_col >= cols {
                            next_col = 0;
                            row_advance(&mut next_row);
                        }
                        if current_mode != LayoutMode::Auto {
                            new_positions_to_save.insert(item.name.clone(), (x, y));
                        }
                        (x, y)
                    };

                let pos_cell = Rc::new(Cell::new((pos_x, pos_y)));
                let (widget, image, info_label) =
                    self.create_spatial_icon_widget(item, pos_cell.clone(), metrics, &tags_map);
                if pending_select.remove(&item.name) {
                    widget.add_css_class("selected");
                    self.selected_items.borrow_mut().insert(item.name.clone());
                    selection_changed = true;
                }
                self.fixed_canvas.put(&widget, pos_x as f64, pos_y as f64);

                self.item_order.borrow_mut().push(item.name.clone());
                let data = Rc::new(RefCell::new(ItemWidgetData {
                    widget,
                    image,
                    info_label,
                    item: item.clone(),
                    pos: pos_cell,
                }));
                self.item_widgets
                    .borrow_mut()
                    .insert(item.name.clone(), data);
            }
            drop(pending_select);

            if !new_positions_to_save.is_empty() {
                if let Ok(mut conn) = db::open_db() {
                    let _ = db::save_all_positions(&mut conn, &folder, &new_positions_to_save);
                }
            }
        }

        if structure_changed {
            let current_mode = *self.layout_mode.borrow();
            let viewport_w = self.viewport_width();
            if current_mode == LayoutMode::Auto {
                *self.item_order.borrow_mut() = items.iter().map(|it| it.name.clone()).collect();
                self.make_weak()
                    .relayout_auto_grid_with_width(viewport_w, true);
            } else {
                let metrics = self.current_metrics();
                let cell_w = metrics.cell_width();
                let cell_h = metrics.cell_height();
                let mut max_x = 400;
                let mut max_y = 300;
                for data_rc in self.item_widgets.borrow().values() {
                    let (px, py) = data_rc.borrow().pos.get();
                    max_x = max_x.max(px + cell_w);
                    max_y = max_y.max(py + cell_h);
                }
                let min_w = if viewport_w > 0 && max_x <= viewport_w {
                    1
                } else {
                    max_x + 24
                };
                self.fixed_canvas.set_size_request(min_w, max_y + 80);
            }
        }

        if selection_changed {
            let sel_count = self.selected_items.borrow().len();
            (self.on_selection_changed)(sel_count);
        }

        {
            let mut pop = self.populate.borrow_mut();
            pop.items = items.to_vec();
            pop.materialized = items.len();
            pop.target_limit = items.len();
        }
        if structure_changed {
            self.schedule_visible_thumbnails();
        }

        structure_changed
    }

    fn create_spatial_icon_widget(
        &self,
        item: &FileItem,
        pos_cell: Rc<Cell<(i32, i32)>>,
        metrics: IconGridMetrics,
        tags_map: &HashMap<PathBuf, Vec<(String, String)>>,
    ) -> (GtkBox, Image, Label) {
        let label_right = self.label_position_right.get();
        let vbox = GtkBox::builder()
            .orientation(if label_right {
                Orientation::Horizontal
            } else {
                Orientation::Vertical
            })
            .spacing(if label_right { 8 } else { 4 })
            .halign(if label_right { Align::Start } else { Align::Center })
            .valign(if label_right { Align::Center } else { Align::Start })
            .width_request(metrics.box_width)
            .height_request(metrics.box_height)
            .css_classes(["branches-icon-item"])
            .build();
        if item.is_hidden {
            vbox.add_css_class("branches-hidden-item");
        }
        if crate::operations::is_path_cut(&item.path) {
            vbox.add_css_class("branches-cut-item");
        }

        let (media_widget, img) = crate::views::create_item_media_widget_lazy(
            item,
            metrics.icon_size,
            Some("branches-item-thumb"),
        );

        let display_name = crate::operations::display_item_name(
            &item.name,
            item.is_dir,
            crate::views::show_all_filename_extensions_enabled(),
        );
        let label = Label::builder()
            .label(&display_name)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(if label_right { 15 } else { 12 })
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(2)
            .justify(if label_right {
                gtk4::Justification::Left
            } else {
                gtk4::Justification::Center
            })
            .halign(if label_right { Align::Start } else { Align::Center })
            .xalign(if label_right { 0.0 } else { 0.5 })
            .css_classes(["branches-icon-label"])
            .build();

        let initial_info = crate::views::immediate_item_info_text(item);
        let info_label = Label::builder()
            .label(initial_info.as_deref().unwrap_or(""))
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(15)
            .single_line_mode(true)
            .justify(if label_right {
                gtk4::Justification::Left
            } else {
                gtk4::Justification::Center
            })
            .halign(if label_right { Align::Start } else { Align::Center })
            .xalign(if label_right { 0.0 } else { 0.5 })
            .visible(self.show_item_info.get())
            .css_classes(["branches-icon-info"])
            .build();
        if initial_info.is_some() {
            info_label.set_widget_name("info:done");
        }

        let tag_dots_opt = crate::views::create_item_tag_dots(&item.path, tags_map);
        let extra_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .halign(if label_right { Align::Start } else { Align::Center })
            .build();
        extra_box.append(&info_label);
        if let Some(tag_dots) = tag_dots_opt {
            extra_box.append(&tag_dots);
        }
        if label_right {
            let icon_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .halign(Align::Center)
                .valign(Align::Center)
                .build();
            let text_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .halign(Align::Start)
                .valign(Align::Center)
                .hexpand(true)
                .build();
            icon_col.append(&media_widget);
            text_col.append(&label);
            text_col.append(&extra_box);
            vbox.append(&icon_col);
            vbox.append(&text_col);
        } else {
            malus_de_ui::icon_selection::populate_icon_with_macos_selection(
                &vbox,
                &media_widget,
                metrics.icon_size,
                &label,
                Some(extra_box.upcast_ref()),
                malus_de_ui::icon_selection::IconSelectionTheme::WindowCanvas,
            );
        }

        // 1. Doble clic para abrir, segundo clic lento sobre etiqueta para renombrar (estilo Finder)
        // y Clic derecho para menú contextual
        let click_gesture = GestureClick::new();
        click_gesture.set_button(0);
        let path = item.path.clone();
        let is_dir = item.is_dir;
        let on_nav = self.on_navigate.clone();
        let sel_items = self.selected_items.clone();
        let widgets_for_click = self.item_widgets.clone();
        let name_for_click = item.name.clone();
        let vbox_for_click = vbox.clone();
        let label_for_click = label.clone();
        let on_sel_cb = self.on_selection_changed.clone();
        let pending_for_menu = self.pending_select_names.clone();
        let folder_for_menu = self.current_folder.clone();
        let fixed_for_click = self.fixed_canvas.clone();
        let pending_slow_rename: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));
        let pending_slow_click = pending_slow_rename.clone();
        let icon_h_for_click = metrics.icon_size as f64;

        click_gesture.connect_pressed(move |g, n_press, x, y| {
            let button = g.current_button();
            if let Some(source_id) = pending_slow_click.take() {
                source_id.remove();
            }

            if button == gdk::BUTTON_PRIMARY {
                fixed_for_click.grab_focus();
                let modifiers = g.current_event_state();
                let is_multi_mod = has_multi_select_modifier(modifiers);
                if n_press == 1 {
                    if is_multi_mod {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        toggle_spatial_item_selection(
                            &widgets_for_click.borrow(),
                            &sel_items,
                            &name_for_click,
                            &on_sel_cb,
                        );
                        return;
                    }
                    let was_sole_selected = {
                        let sel = sel_items.borrow();
                        sel.len() == 1 && sel.contains(&name_for_click)
                    };
                    if !sel_items.borrow().contains(&name_for_click) || was_sole_selected {
                        select_single_spatial_item(
                            &widgets_for_click.borrow(),
                            &sel_items,
                            &name_for_click,
                            &on_sel_cb,
                        );
                    }
                    let clicked_on_label = label_for_click
                        .compute_bounds(&vbox_for_click)
                        .map(|b| y >= b.y() as f64 - 2.0)
                        .unwrap_or(y >= icon_h_for_click);
                    if was_sole_selected && clicked_on_label {
                        let vbox_ren = vbox_for_click.clone();
                        let path_ren = path.clone();
                        let pending_cb = pending_for_menu.clone();
                        let folder_cb = folder_for_menu.clone();
                        let on_nav_ren = on_nav.clone();
                        let slot = pending_slow_click.clone();
                        let id = glib::timeout_add_local_once(
                            std::time::Duration::from_millis(450),
                            move || {
                                slot.set(None);
                                let on_renamed: crate::views::RenameCallback =
                                    Rc::new(move |new_path| {
                                        if let Some(new_name) = new_path.file_name() {
                                            pending_cb
                                                .borrow_mut()
                                                .insert(new_name.to_string_lossy().into_owned());
                                        }
                                        let reload_dir = folder_cb.borrow().clone();
                                        on_nav_ren(reload_dir);
                                    });
                                crate::views::show_rename_popover(
                                    &vbox_ren,
                                    path_ren,
                                    is_dir,
                                    None,
                                    Some(on_renamed),
                                );
                            },
                        );
                        pending_slow_click.set(Some(id));
                    }
                } else if n_press >= 2 {
                    g.set_state(gtk4::EventSequenceState::Claimed);
                    if is_dir {
                        on_nav(path.clone());
                    } else {
                        let _ = open_file(&path);
                    }
                }
            } else if button == gdk::BUTTON_SECONDARY {
                g.set_state(gtk4::EventSequenceState::Claimed);
                if !sel_items.borrow().contains(&name_for_click) {
                    select_single_spatial_item(
                        &widgets_for_click.borrow(),
                        &sel_items,
                        &name_for_click,
                        &on_sel_cb,
                    );
                }
                let pending_cb = pending_for_menu.clone();
                let folder_cb = folder_for_menu.clone();
                let on_nav_rename = on_nav.clone();
                let on_renamed: crate::views::RenameCallback = Rc::new(move |new_path| {
                    if let Some(new_name) = new_path.file_name() {
                        pending_cb
                            .borrow_mut()
                            .insert(new_name.to_string_lossy().into_owned());
                    }
                    let reload_dir = folder_cb.borrow().clone();
                    on_nav_rename(reload_dir);
                });
                show_item_context_menu(
                    &vbox_for_click,
                    &path,
                    is_dir,
                    Some((x, y)),
                    Some(&on_nav),
                    Some(on_renamed),
                );
            }
        });
        vbox.add_controller(click_gesture);

        // 2. Drag & Drop entre ventanas/paneles (DragSource Wayland con icono mapeado al punto exacto de agarre)
        let drag_source = gtk4::DragSource::new();
        drag_source.set_actions(gdk::DragAction::MOVE | gdk::DragAction::COPY);
        let path_for_drag = item.path.clone();

        let vbox_prep = vbox.clone();
        let active_drag_prep = self.active_drag_offset.clone();
        let item_path_drag = item.path.clone();
        let pos_prep = pos_cell.clone();
        let widgets_prep = self.item_widgets.clone();
        let order_prep = self.item_order.clone();
        let sel_items_prep = self.selected_items.clone();
        let name_prep = item.name.clone();
        let on_sel_prep = self.on_selection_changed.clone();
        drag_source.connect_prepare(move |source, click_x, click_y| {
            let rounded_offset = (click_x.round(), click_y.round());
            *active_drag_prep.borrow_mut() = Some((item_path_drag.clone(), rounded_offset));
            if !sel_items_prep.borrow().contains(&name_prep) {
                select_single_spatial_item(
                    &widgets_prep.borrow(),
                    &sel_items_prep,
                    &name_prep,
                    &on_sel_prep,
                );
            }

            let (p0x, p0y) = pos_prep.get();
            let cursor_canvas_x = p0x as f64 + rounded_offset.0;
            let cursor_canvas_y = p0y as f64 + rounded_offset.1;

            let (selected_paths, anchors, drag_widgets): (
                Vec<PathBuf>,
                Vec<(PathBuf, (f64, f64))>,
                Vec<(gtk4::Widget, (f64, f64))>,
            ) = {
                let sel = sel_items_prep.borrow();
                let widgets = widgets_prep.borrow();
                let mut paths = Vec::new();
                let mut anchor_list = Vec::new();
                let mut widget_list = Vec::new();
                for n in order_prep.borrow().iter().filter(|n| sel.contains(*n)) {
                    if let Some(d_rc) = widgets.get(n) {
                        let d = d_rc.borrow();
                        let (ix, iy) = d.pos.get();
                        let grab_rel = (cursor_canvas_x - ix as f64, cursor_canvas_y - iy as f64);
                        paths.push(d.item.path.clone());
                        anchor_list.push((d.item.path.clone(), grab_rel));
                        widget_list.push((d.widget.clone().upcast(), (ix as f64, iy as f64)));
                    }
                }
                (paths, anchor_list, widget_list)
            };

            if drag_widgets.len() > 1 {
                if let Some((multi_paintable, hot_x, hot_y)) =
                    crate::views::build_multi_widget_drag_paintable(
                        &drag_widgets,
                        cursor_canvas_x,
                        cursor_canvas_y,
                    )
                {
                    source.set_icon(Some(&multi_paintable), hot_x, hot_y);
                } else {
                    let paintable = gtk4::WidgetPaintable::new(Some(&vbox_prep));
                    source.set_icon(
                        Some(&paintable),
                        rounded_offset.0 as i32,
                        rounded_offset.1 as i32,
                    );
                }
            } else {
                let paintable = gtk4::WidgetPaintable::new(Some(&vbox_prep));
                source.set_icon(
                    Some(&paintable),
                    rounded_offset.0 as i32,
                    rounded_offset.1 as i32,
                );
            }

            if anchors.is_empty() {
                malus_de_common::write_drag_anchor(
                    &item_path_drag,
                    rounded_offset.0,
                    rounded_offset.1,
                );
                Some(crate::views::build_file_drag_content_provider(
                    &path_for_drag,
                ))
            } else {
                malus_de_common::write_drag_anchors(&anchors);
                Some(crate::views::build_files_drag_content_provider(
                    &selected_paths,
                ))
            }
        });

        let fixed_drag = self.fixed_canvas.clone();
        let vbox_drag = vbox.clone();
        let widgets_drag_begin = self.item_widgets.clone();
        let sel_drag_begin = self.selected_items.clone();
        let name_drag_begin = item.name.clone();
        let path_drag_begin = item.path.clone();
        let cancel_slow_drag = pending_slow_rename;
        drag_source.connect_drag_begin(move |_source, _drag| {
            if let Some(source_id) = cancel_slow_drag.take() {
                source_id.remove();
            }
            if malus_de_common::apps::is_application_desktop_file(&path_drag_begin) {
                return;
            }
            let sel = sel_drag_begin.borrow();
            if sel.contains(&name_drag_begin) && sel.len() > 1 {
                let widgets = widgets_drag_begin.borrow();
                for sel_name in sel.iter() {
                    if let Some(d_rc) = widgets.get(sel_name) {
                        fixed_drag.move_(&d_rc.borrow().widget, -5000.0, -5000.0);
                    }
                }
            } else {
                fixed_drag.move_(&vbox_drag, -5000.0, -5000.0);
            }
        });

        let fixed_end = self.fixed_canvas.clone();
        let vbox_end = vbox.clone();
        let pos_end = pos_cell;
        let widgets_drag_end = self.item_widgets.clone();
        let order_drag_end = self.item_order.clone();
        let sel_drag_end = self.selected_items.clone();
        let on_sel_drag_end = self.on_selection_changed.clone();
        let active_drag_end = self.active_drag_offset.clone();
        let path_end = item.path.clone();
        let cur_folder_end = self.current_folder.clone();
        drag_source.connect_drag_end(move |_, drag, _| {
            *active_drag_end.borrow_mut() = None;
            let is_move = drag.selected_action().contains(gdk::DragAction::MOVE);
            if !is_move && malus_de_common::apps::is_application_desktop_file(&path_end) {
                return;
            }
            let folder = cur_folder_end.borrow().clone();
            let remove_missing_in_place = || {
                let missing_names: Vec<(String, GtkBox)> = {
                    let widgets = widgets_drag_end.borrow();
                    widgets
                        .iter()
                        .filter_map(|(name, d_rc)| {
                            let d = d_rc.borrow();
                            if d.item.path.symlink_metadata().is_err() {
                                Some((name.clone(), d.widget.clone()))
                            } else {
                                None
                            }
                        })
                        .collect()
                };
                if missing_names.is_empty() {
                    return false;
                }
                let missing_set: HashSet<String> =
                    missing_names.iter().map(|(n, _)| n.clone()).collect();
                for (name, widget) in missing_names {
                    if widget.parent().is_some() {
                        fixed_end.remove(&widget);
                    }
                    widgets_drag_end.borrow_mut().remove(&name);
                    sel_drag_end.borrow_mut().remove(&name);
                }
                order_drag_end
                    .borrow_mut()
                    .retain(|n| !missing_set.contains(n));
                let sel_count = sel_drag_end.borrow().len();
                on_sel_drag_end(sel_count);
                true
            };

            if path_end.symlink_metadata().is_err() {
                if vbox_end.parent().is_some() {
                    fixed_end.remove(&vbox_end);
                }
                remove_missing_in_place();
                return;
            }
            if drag.selected_action().contains(gdk::DragAction::MOVE) {
                let cur_folder_async = cur_folder_end.clone();
                let widgets_async = widgets_drag_end.clone();
                let order_async = order_drag_end.clone();
                let sel_async = sel_drag_end.clone();
                let on_sel_async = on_sel_drag_end.clone();
                let fixed_async = fixed_end.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                    if *cur_folder_async.borrow() != folder {
                        return;
                    }
                    let missing_names: Vec<(String, GtkBox)> = {
                        let widgets = widgets_async.borrow();
                        widgets
                            .iter()
                            .filter_map(|(name, d_rc)| {
                                let d = d_rc.borrow();
                                if !d.item.path.exists() {
                                    Some((name.clone(), d.widget.clone()))
                                } else {
                                    None
                                }
                            })
                            .collect()
                    };
                    if !missing_names.is_empty() {
                        let missing_set: HashSet<String> =
                            missing_names.iter().map(|(n, _)| n.clone()).collect();
                        for (name, widget) in missing_names {
                            if widget.parent().is_some() {
                                fixed_async.remove(&widget);
                            }
                            widgets_async.borrow_mut().remove(&name);
                            sel_async.borrow_mut().remove(&name);
                        }
                        order_async
                            .borrow_mut()
                            .retain(|n| !missing_set.contains(n));
                        let sel_count = sel_async.borrow().len();
                        on_sel_async(sel_count);
                    }
                    for d_rc in widgets_async.borrow().values() {
                        let d = d_rc.borrow();
                        let (cx, _cy) = fixed_async.child_position(&d.widget);
                        if cx < 0.0 {
                            let (px, py) = d.pos.get();
                            fixed_async.move_(&d.widget, px as f64, py as f64);
                        }
                    }
                });
                return;
            }
            for d_rc in widgets_drag_end.borrow().values() {
                let d = d_rc.borrow();
                let (cx, _cy) = fixed_end.child_position(&d.widget);
                if cx < 0.0 {
                    let (px, py) = d.pos.get();
                    fixed_end.move_(&d.widget, px as f64, py as f64);
                }
            }
            let (cx, _cy) = fixed_end.child_position(&vbox_end);
            if cx < 0.0 {
                let (px, py) = pos_end.get();
                fixed_end.move_(&vbox_end, px as f64, py as f64);
            }
        });
        vbox.add_controller(drag_source);

        // Si es carpeta, permitir soltar archivos encima con resaltado azul acrílico estilo Finder
        if is_dir {
            let folder_drop = gtk4::DropTarget::new(
                gdk::FileList::static_type(),
                gdk::DragAction::COPY | gdk::DragAction::MOVE,
            );
            let spring = crate::views::SpringLoadedState::new();
            let vbox_hover = vbox.clone();
            let spring_enter = spring.clone();
            let spring_dest = item.path.clone();
            let spring_nav = self.on_navigate.clone();
            folder_drop.connect_enter(move |_, _x, _y| {
                vbox_hover.add_css_class("folder-drop-hover");
                spring_enter.arm(&vbox_hover, spring_dest.clone(), spring_nav.clone());
                gdk::DragAction::MOVE
            });
            folder_drop.connect_motion(move |_, _x, _y| gdk::DragAction::MOVE);

            let vbox_leave = vbox.clone();
            let spring_leave = spring.clone();
            folder_drop.connect_leave(move |_| {
                vbox_leave.remove_css_class("folder-drop-hover");
                spring_leave.cancel(&vbox_leave);
            });

            let vbox_drop = vbox.clone();
            let dest_dir = item.path.clone();
            let fixed_folder_drop = self.fixed_canvas.clone();
            let widgets_folder_drop = self.item_widgets.clone();
            let order_folder_drop = self.item_order.clone();
            let sel_folder_drop = self.selected_items.clone();
            let on_sel_folder_drop = self.on_selection_changed.clone();
            let spring_drop = spring;
            folder_drop.connect_drop(move |_, value, _, _| {
                vbox_drop.remove_css_class("folder-drop-hover");
                spring_drop.cancel(&vbox_drop);
                if let Ok(file_list) = value.get::<gdk::FileList>() {
                    if crate::operations::drop_files_into_folder(&vbox_drop, &file_list.files(), &dest_dir) {
                        let missing_names: Vec<(String, GtkBox)> = {
                            let widgets = widgets_folder_drop.borrow();
                            widgets
                                .iter()
                                .filter_map(|(name, d_rc)| {
                                    let d = d_rc.borrow();
                                    if !d.item.path.exists() {
                                        Some((name.clone(), d.widget.clone()))
                                    } else {
                                        None
                                    }
                                })
                                .collect()
                        };
                        if !missing_names.is_empty() {
                            let missing_set: HashSet<String> =
                                missing_names.iter().map(|(n, _)| n.clone()).collect();
                            for (name, widget) in missing_names {
                                if widget.parent().is_some() {
                                    fixed_folder_drop.remove(&widget);
                                }
                                widgets_folder_drop.borrow_mut().remove(&name);
                                sel_folder_drop.borrow_mut().remove(&name);
                            }
                            order_folder_drop
                                .borrow_mut()
                                .retain(|n| !missing_set.contains(n));
                            let sel_count = sel_folder_drop.borrow().len();
                            on_sel_folder_drop(sel_count);
                        }
                        return true;
                    }
                }
                false
            });
            vbox.add_controller(folder_drop);
        }

        (vbox, img, info_label)
    }

    fn setup_canvas_gestures(&self) {
        let click = GestureClick::new();
        click.set_button(0);
        let sel_items = self.selected_items.clone();
        let widgets = self.item_widgets.clone();
        let sel_cb = self.on_selection_changed.clone();
        let fixed = self.fixed_canvas.clone();

        click.connect_pressed(move |g, _n, x, y| {
            if is_point_over_spatial_icon(&fixed, &widgets.borrow(), x, y) {
                return;
            }
            let button = g.current_button();

            if button == gdk::BUTTON_PRIMARY {
                fixed.grab_focus();
                let modifiers = g.current_event_state();
                let is_additive = has_additive_select_modifier(modifiers);
                if !is_additive {
                    // Clic en fondo vacío: deseleccionar todo
                    for (_, data) in widgets.borrow().iter() {
                        data.borrow().widget.remove_css_class("selected");
                    }
                    sel_items.borrow_mut().clear();
                    sel_cb(0);
                }
            } else if button == gdk::BUTTON_SECONDARY {
                g.set_state(gtk4::EventSequenceState::Claimed);
                crate::views::show_background_context_menu(&fixed, x, y);
            }
        });

        self.fixed_canvas.add_controller(click);

        // Selección de área elástica (marquee / rubberband) arrastrando el cursor sobre el lienzo
        let marquee_box = GtkBox::builder()
            .visible(false)
            .can_target(false)
            .css_classes(["branches-selection-marquee"])
            .build();
        self.fixed_canvas.put(&marquee_box, 0.0, 0.0);

        let marquee_drag = GestureDrag::new();
        marquee_drag.set_button(gdk::BUTTON_PRIMARY);
        let marquee_start: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
        let marquee_base_sel: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));

        {
            let fixed_m = self.fixed_canvas.clone();
            let widgets_m = self.item_widgets.clone();
            let sel_m = self.selected_items.clone();
            let start_m = marquee_start.clone();
            let base_m = marquee_base_sel.clone();
            let m_box = marquee_box.clone();
            marquee_drag.connect_drag_begin(move |g, x, y| {
                if is_point_over_spatial_icon(&fixed_m, &widgets_m.borrow(), x, y) {
                    start_m.set(None);
                    return;
                }
                start_m.set(Some((x, y)));
                let modifiers = g.current_event_state();
                let is_additive = has_additive_select_modifier(modifiers);
                if is_additive {
                    *base_m.borrow_mut() = sel_m.borrow().clone();
                } else {
                    base_m.borrow_mut().clear();
                }
                m_box.set_size_request(1, 1);
                fixed_m.move_(&m_box, x, y);
                m_box.set_visible(false);
            });
        }

        {
            let fixed_m = self.fixed_canvas.clone();
            let widgets_m = self.item_widgets.clone();
            let sel_m = self.selected_items.clone();
            let sel_cb_m = self.on_selection_changed.clone();
            let start_m = marquee_start.clone();
            let base_m = marquee_base_sel.clone();
            let m_box = marquee_box.clone();
            marquee_drag.connect_drag_update(move |_, offset_x, offset_y| {
                let Some((sx, sy)) = start_m.get() else {
                    return;
                };
                if offset_x.abs() < 3.0 && offset_y.abs() < 3.0 && !m_box.is_visible() {
                    return;
                }
                let rx1 = sx.min(sx + offset_x).max(0.0);
                let ry1 = sy.min(sy + offset_y).max(0.0);
                let rx2 = sx.max(sx + offset_x);
                let ry2 = sy.max(sy + offset_y);
                let rw = (rx2 - rx1).round().max(1.0) as i32;
                let rh = (ry2 - ry1).round().max(1.0) as i32;

                m_box.set_size_request(rw, rh);
                fixed_m.move_(&m_box, rx1, ry1);
                m_box.set_visible(true);

                let base = base_m.borrow();
                let widgets = widgets_m.borrow();
                let mut new_sel = base.clone();

                for (name, data_rc) in widgets.iter() {
                    let d = data_rc.borrow();
                    let (px, py) = fixed_m.child_position(&d.widget);
                    let iw = d.widget.width().max(d.widget.width_request()).max(1) as f64;
                    let ih = d.widget.height().max(d.widget.height_request()).max(1) as f64;
                    let hit = rects_intersect(rx1, ry1, rx2, ry2, px, py, px + iw, py + ih);
                    if hit {
                        if base.contains(name) {
                            new_sel.remove(name);
                        } else {
                            new_sel.insert(name.clone());
                        }
                    }
                }

                for (name, data_rc) in widgets.iter() {
                    let w = &data_rc.borrow().widget;
                    if new_sel.contains(name) {
                        w.add_css_class("selected");
                    } else {
                        w.remove_css_class("selected");
                    }
                }
                let count = new_sel.len();
                *sel_m.borrow_mut() = new_sel;
                sel_cb_m(count);
            });
        }

        {
            let start_m = marquee_start;
            let base_m = marquee_base_sel;
            let m_box = marquee_box;
            marquee_drag.connect_drag_end(move |_, _, _| {
                start_m.set(None);
                base_m.borrow_mut().clear();
                m_box.set_visible(false);
            });
        }

        self.fixed_canvas.add_controller(marquee_drag);

        // Destino para soltar archivos (tanto reorganización interna como desde Escritorio)
        let canvas_drop = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        canvas_drop.connect_enter(move |_, _x, _y| gdk::DragAction::MOVE);
        canvas_drop.connect_motion(move |_, _x, _y| gdk::DragAction::MOVE);
        let folder_drop_ref = self.current_folder.clone();
        let layout_drop_ref = self.layout_mode.clone();
        let fixed_drop_canvas = self.fixed_canvas.clone();
        let active_drag_drop_ref = self.active_drag_offset.clone();
        let widgets_drop_map = self.item_widgets.clone();
        let view_drop = self.clone();

        canvas_drop.connect_drop(move |_, value, x, y| {
            if let Ok(file_list) = value.get::<gdk::FileList>() {
                let cur_folder = folder_drop_ref.borrow().clone();
                let mode = *layout_drop_ref.borrow();
                let metrics = view_drop.current_metrics();
                let cell_w = metrics.cell_width();
                let cell_h = metrics.cell_height();
                let mut moved_external = false;
                let mut moved_internal = false;
                let mut from_other_disk: Vec<PathBuf> = Vec::new();
                let mut dropped_positions: HashMap<String, (i32, i32)> = HashMap::new();
                let mut external_selected_names: Vec<String> = Vec::new();

                for (index, file) in file_list.files().into_iter().enumerate() {
                    if let Some(src) = file.path() {
                        let is_internal = src.parent().map(|p| p == cur_folder).unwrap_or(false);
                        let shared_anchor = malus_de_common::read_drag_anchor(&src);
                        let offset_idx = if shared_anchor.is_some() {
                            0.0
                        } else {
                            (index % 4) as f64 * 24.0
                        };
                        if is_internal {
                            // Colocar en la posición exacta donde se soltó respetando la disposición espacial entre elementos seleccionados
                            if let Some(fname) = src.file_name() {
                                let fname_str = fname.to_string_lossy().to_string();
                                let grab_offset = shared_anchor
                                    .or_else(|| {
                                        active_drag_drop_ref
                                            .borrow()
                                            .as_ref()
                                            .filter(|(dragged_path, _)| dragged_path == &src)
                                            .map(|(_, offset)| *offset)
                                    })
                                    .unwrap_or((
                                        metrics.box_width as f64 / 2.0,
                                        metrics.icon_size as f64 / 2.0,
                                    ));
                                let (final_x, final_y) = resolve_drop_coords(
                                    x,
                                    y,
                                    offset_idx,
                                    grab_offset,
                                    mode,
                                    cell_w,
                                    cell_h,
                                );

                                if let Some(item_data) = widgets_drop_map.borrow().get(&fname_str) {
                                    let d = item_data.borrow();
                                    d.pos.set((final_x, final_y));
                                    fixed_drop_canvas.move_(
                                        &d.widget,
                                        final_x as f64,
                                        final_y as f64,
                                    );
                                }
                                dropped_positions.insert(fname_str, (final_x, final_y));

                                let mut max_x = 400;
                                let mut max_y = 300;
                                for data_rc in widgets_drop_map.borrow().values() {
                                    let (px, py) = data_rc.borrow().pos.get();
                                    max_x = max_x.max(px + cell_w);
                                    max_y = max_y.max(py + cell_h);
                                }
                                let vw = view_drop.viewport_width();
                                let min_w = if vw > 0 && max_x <= vw { 1 } else { max_x + 24 };
                                fixed_drop_canvas.set_size_request(min_w, max_y + 80);
                                moved_internal = true;
                            }
                        } else if let Some(fname) = src.file_name() {
                            let fname_str = fname.to_string_lossy().to_string();
                            let dest = cur_folder.join(fname);
                            if dest != src {
                                let grab_offset = shared_anchor.unwrap_or((
                                    metrics.box_width as f64 / 2.0,
                                    metrics.icon_size as f64 / 2.0,
                                ));
                                let (final_x, final_y) = resolve_drop_coords(
                                    x,
                                    y,
                                    offset_idx,
                                    grab_offset,
                                    mode,
                                    cell_w,
                                    cell_h,
                                );
                                let is_app = malus_de_common::apps::is_application_desktop_file(&src);
                                if !is_app && crate::operations::is_on_other_disk(&src, &cur_folder) {
                                    // Aparecerá donde se ha soltado, al terminar la copia.
                                    dropped_positions.insert(fname_str, (final_x, final_y));
                                    from_other_disk.push(src);
                                    continue;
                                }
                                let transferred =
                                    if is_app {
                                        dest.symlink_metadata().is_err()
                                            && std::os::unix::fs::symlink(&src, &dest).is_ok()
                                    } else {
                                        let dest_file = gio::File::for_path(&dest);
                                        file.move_(
                                            &dest_file,
                                            gio::FileCopyFlags::NONE,
                                            gio::Cancellable::NONE,
                                            None,
                                        )
                                        .is_ok()
                                            || std::fs::rename(&src, &dest).is_ok()
                                    };
                                if transferred {
                                    dropped_positions.insert(fname_str.clone(), (final_x, final_y));
                                    external_selected_names.push(fname_str);
                                    moved_external = true;
                                }
                            }
                        }
                    }
                }
                let saved_drop_positions = dropped_positions.clone();
                if !dropped_positions.is_empty() {
                    if mode == LayoutMode::Auto {
                        *layout_drop_ref.borrow_mut() = LayoutMode::Freeform;
                        let mut all_positions = HashMap::new();
                        for (name, data_rc) in widgets_drop_map.borrow().iter() {
                            all_positions.insert(name.clone(), data_rc.borrow().pos.get());
                        }
                        for (name, pos) in dropped_positions {
                            all_positions.insert(name, pos);
                        }
                        if let Ok(mut conn) = db::open_db() {
                            let _ = db::set_layout_mode(&conn, &cur_folder, LayoutMode::Freeform);
                            let _ = db::save_all_positions(&mut conn, &cur_folder, &all_positions);
                        }
                    } else if let Ok(mut conn) = db::open_db() {
                        let _ = db::save_all_positions(&mut conn, &cur_folder, &dropped_positions);
                    }
                }
                let copying = !from_other_disk.is_empty()
                    && crate::operations::move_between_disks(&fixed_drop_canvas, &from_other_disk, &cur_folder);
                if moved_external {
                    for d_rc in view_drop.item_widgets.borrow().values() {
                        d_rc.borrow().widget.remove_css_class("selected");
                    }
                    view_drop.selected_items.borrow_mut().clear();

                    let tags_map = crate::views::load_tags_map();
                    for name in external_selected_names {
                        if let Some(&(fx, fy)) = saved_drop_positions.get(&name) {
                            let dest = cur_folder.join(&name);
                            if let Some(file_item) = FileItem::from_path(&dest) {
                                if !view_drop.item_widgets.borrow().contains_key(&name) {
                                    let pos_cell = Rc::new(Cell::new((fx, fy)));
                                    let (vbox, img, info_label) = view_drop.create_spatial_icon_widget(
                                        &file_item,
                                        pos_cell.clone(),
                                        metrics,
                                        &tags_map,
                                    );
                                    vbox.add_css_class("selected");
                                    view_drop.fixed_canvas.put(&vbox, fx as f64, fy as f64);
                                    view_drop.item_order.borrow_mut().push(name.clone());
                                    view_drop.item_widgets.borrow_mut().insert(
                                        name.clone(),
                                        Rc::new(RefCell::new(ItemWidgetData {
                                            widget: vbox,
                                            image: img,
                                            info_label,
                                            item: file_item,
                                            pos: pos_cell,
                                        })),
                                    );
                                }
                                view_drop.selected_items.borrow_mut().insert(name);
                            }
                        }
                    }
                    let mut max_x = 400;
                    let mut max_y = 300;
                    for data_rc in view_drop.item_widgets.borrow().values() {
                        let (px, py) = data_rc.borrow().pos.get();
                        max_x = max_x.max(px + cell_w);
                        max_y = max_y.max(py + cell_h);
                    }
                    let vw = view_drop.viewport_width();
                    let min_w = if vw > 0 && max_x <= vw { 1 } else { max_x + 24 };
                    view_drop.fixed_canvas.set_size_request(min_w, max_y + 80);
                    view_drop.schedule_visible_thumbnails();
                    let sel_count = view_drop.selected_items.borrow().len();
                    (view_drop.on_selection_changed)(sel_count);
                    return true;
                }
                if moved_internal || copying {
                    return true;
                }
            }
            false
        });
        self.fixed_canvas.add_controller(canvas_drop);
    }
}

#[inline]
fn row_advance(row: &mut i32) {
    *row += 1;
}

#[derive(Clone)]
struct IconViewWeak {
    container: ScrolledWindow,
    fixed: Fixed,
    current_folder: Rc<RefCell<PathBuf>>,
    #[allow(dead_code)]
    can_create_here: Rc<Cell<bool>>,
    layout_mode: Rc<RefCell<LayoutMode>>,
    active_icon_size: Rc<Cell<i32>>,
    grid_spacing: Rc<Cell<i32>>,
    show_item_info: Rc<Cell<bool>>,
    label_position_right: Rc<Cell<bool>>,
    sidebar_inset: Rc<Cell<i32>>,
    last_auto_cols: Rc<Cell<i32>>,
    anim_gen: Rc<Cell<u64>>,
    is_animating: Rc<Cell<bool>>,
    item_order: Rc<RefCell<Vec<String>>>,
    item_group_map: Rc<RefCell<HashMap<String, String>>>,
    group_headers: Rc<RefCell<Vec<gtk4::Widget>>>,
    item_widgets: Rc<RefCell<HashMap<String, Rc<RefCell<ItemWidgetData>>>>>,
    #[allow(dead_code)]
    pending_select_names: Rc<RefCell<HashSet<String>>>,
    populate: Rc<RefCell<IconPopulateState>>,
    #[allow(dead_code)]
    on_navigate: NavigateCallback,
}

impl IconViewWeak {
    fn viewport_width(&self) -> i32 {
        let page_w = self.container.hadjustment().page_size().floor() as i32;
        let raw = if page_w > 0 {
            page_w
        } else {
            self.container.width()
        };
        if raw > 0 {
            (raw - self.sidebar_inset.get().max(0)).max(1)
        } else {
            0
        }
    }

    fn relayout_auto_grid_with_width(&self, available_width: i32, animate: bool) {
        let metrics = icon_metrics_with_info(
            self.active_icon_size.get(),
            self.grid_spacing.get(),
            self.show_item_info.get(),
            self.label_position_right.get(),
        );
        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let cols = columns_for_width(available_width, cell_w);

        for hdr in self.group_headers.borrow_mut().drain(..) {
            if hdr.parent().is_some() {
                self.fixed.remove(&hdr);
            }
        }

        let order = self.item_order.borrow();
        let group_map = self.item_group_map.borrow();
        let widgets = self.item_widgets.borrow();
        let is_grouped = !group_map.is_empty();
        let mut max_y = 300;
        let mut idx: i32 = 0;
        let mut cur_col = 0;
        let mut cur_y = MARGIN_TOP;
        let mut last_group: Option<&str> = None;
        let mut moves = Vec::new();
        let animating = self.is_animating.get();

        for name in order.iter() {
            if let Some(data_rc) = widgets.get(name) {
                let (x, y) = if is_grouped {
                    let grp = group_map.get(name).map(|s| s.as_str()).unwrap_or("");
                    if last_group != Some(grp) {
                        if last_group.is_some() && cur_col > 0 {
                            cur_y += cell_h;
                            cur_col = 0;
                        }
                        if last_group.is_some() {
                            cur_y += 10;
                        }
                        last_group = Some(grp);
                        let group_count = order
                            .iter()
                            .filter(|n| group_map.get(*n).map(|s| s.as_str()) == Some(grp))
                            .count();
                        let hdr = build_icon_group_header(
                            grp,
                            group_count,
                            (available_width - 2 * MARGIN_LEFT).max(200),
                        );
                        self.fixed.put(&hdr, MARGIN_LEFT as f64, cur_y as f64);
                        self.group_headers.borrow_mut().push(hdr.upcast());
                        cur_y += 30;
                    }
                    let px = MARGIN_LEFT + cur_col * cell_w;
                    let py = cur_y;
                    cur_col += 1;
                    if cur_col >= cols {
                        cur_col = 0;
                        cur_y += cell_h;
                    }
                    (px, py)
                } else {
                    let col = idx % cols;
                    let row = idx / cols;
                    (MARGIN_LEFT + col * cell_w, MARGIN_TOP + row * cell_h)
                };

                let d = data_rc.borrow();
                let start_pos = current_canvas_pos(&self.fixed, &d.widget, d.pos.get(), animating);
                d.pos.set((x, y));
                if !animate {
                    self.fixed.move_(&d.widget, x as f64, y as f64);
                } else if (start_pos.0 - x as f64).abs() >= 1.0
                    || (start_pos.1 - y as f64).abs() >= 1.0
                {
                    moves.push((d.widget.clone(), start_pos, (x as f64, y as f64)));
                }
                max_y = max_y.max(y + cell_h);
                idx += 1;
            }
        }

        {
            let mut pop = self.populate.borrow_mut();
            pop.viewport_w = available_width;
            pop.cols = cols;
            pop.metrics = metrics;
            if is_grouped {
                pop.next_col = cur_col;
                pop.cur_y = cur_y;
                pop.last_group = last_group.map(|s| s.to_string());
            } else {
                pop.next_col = idx % cols;
                pop.next_row = idx / cols;
            }
            pop.max_y = max_y;
        }

        if animate {
            animate_grid_moves(
                &self.fixed,
                &self.anim_gen,
                &self.is_animating,
                moves,
                (1, max_y + 80),
                GRID_REORDER_ANIM_MS,
            );
        } else {
            self.anim_gen.set(self.anim_gen.get().wrapping_add(1));
            self.is_animating.set(false);
            self.fixed.set_size_request(1, max_y + 80);
        }
    }

    fn snap_existing_to_grid(&self) {
        let metrics = icon_metrics_with_info(
            self.active_icon_size.get(),
            self.grid_spacing.get(),
            self.show_item_info.get(),
            self.label_position_right.get(),
        );
        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let viewport_w = self.viewport_width();
        let cols = columns_for_width(viewport_w, cell_w);

        let mut ordered: Vec<_> = self.item_widgets.borrow().values().cloned().collect();
        ordered.sort_by_key(|d| {
            let p = d.borrow().pos.get();
            (p.1, p.0)
        });

        let mut used_slots: HashSet<(i32, i32)> = HashSet::new();
        let mut positions = HashMap::new();
        let mut moves = Vec::new();
        let mut max_x = 400;
        let mut max_y = 300;
        let animating = self.is_animating.get();

        for data_rc in ordered {
            let d = data_rc.borrow();
            let fallback_pos = d.pos.get();
            let start_pos = current_canvas_pos(&self.fixed, &d.widget, fallback_pos, animating);
            let mut col = ((fallback_pos.0 - MARGIN_LEFT + cell_w / 2) / cell_w).max(0);
            let mut row = ((fallback_pos.1 - MARGIN_TOP + cell_h / 2) / cell_h).max(0);
            while used_slots.contains(&(col, row)) {
                col += 1;
                if col >= cols {
                    col = 0;
                    row += 1;
                }
            }
            used_slots.insert((col, row));
            let x = MARGIN_LEFT + col * cell_w;
            let y = MARGIN_TOP + row * cell_h;
            d.pos.set((x, y));
            if (start_pos.0 - x as f64).abs() >= 1.0 || (start_pos.1 - y as f64).abs() >= 1.0 {
                moves.push((d.widget.clone(), start_pos, (x as f64, y as f64)));
            }
            positions.insert(d.item.name.clone(), (x, y));
            max_x = max_x.max(x + cell_w);
            max_y = max_y.max(y + cell_h);
        }

        let min_w = if max_x <= viewport_w { 1 } else { max_x + 24 };
        animate_grid_moves(
            &self.fixed,
            &self.anim_gen,
            &self.is_animating,
            moves,
            (min_w, max_y + 80),
            GRID_REORDER_ANIM_MS,
        );
        let folder = self.current_folder.borrow().clone();
        if let Ok(mut conn) = db::open_db() {
            let _ = db::save_all_positions(&mut conn, &folder, &positions);
        }
    }

    #[allow(dead_code)]
    fn rearrange(&self, by_name: bool) {
        let mut list: Vec<_> = if by_name {
            self.item_widgets.borrow().values().cloned().collect()
        } else {
            let widgets = self.item_widgets.borrow();
            let order = self.item_order.borrow();
            order
                .iter()
                .filter_map(|name| widgets.get(name).cloned())
                .collect()
        };
        if by_name {
            // Igual que fs_backend::load_directory: carpetas primero, luego orden alfabético
            list.sort_by(|a, b| {
                let a_ref = a.borrow();
                let b_ref = b.borrow();
                b_ref.item.is_dir.cmp(&a_ref.item.is_dir).then_with(|| {
                    a_ref
                        .item
                        .name
                        .to_lowercase()
                        .cmp(&b_ref.item.name.to_lowercase())
                })
            });
        }

        let metrics = icon_metrics_with_info(
            self.active_icon_size.get(),
            self.grid_spacing.get(),
            self.show_item_info.get(),
            self.label_position_right.get(),
        );
        let cell_w = metrics.cell_width();
        let cell_h = metrics.cell_height();
        let viewport_w = self.viewport_width();
        let cols = columns_for_width(viewport_w, cell_w);

        let mut positions = HashMap::new();
        let mut new_order = Vec::with_capacity(list.len());
        let mut moves = Vec::new();
        let folder = self.current_folder.borrow().clone();
        let mut max_x = 400;
        let mut max_y = 300;
        let animating = self.is_animating.get();

        for (idx, data_rc) in list.iter().enumerate() {
            let col = (idx as i32) % cols;
            let row = (idx as i32) / cols;
            let x = MARGIN_LEFT + col * cell_w;
            let y = MARGIN_TOP + row * cell_h;

            let d = data_rc.borrow();
            let start_pos = current_canvas_pos(&self.fixed, &d.widget, d.pos.get(), animating);
            d.pos.set((x, y));
            if (start_pos.0 - x as f64).abs() >= 1.0 || (start_pos.1 - y as f64).abs() >= 1.0 {
                moves.push((d.widget.clone(), start_pos, (x as f64, y as f64)));
            }
            positions.insert(d.item.name.clone(), (x, y));
            new_order.push(d.item.name.clone());
            max_x = max_x.max(x + cell_w);
            max_y = max_y.max(y + cell_h);
        }

        *self.item_order.borrow_mut() = new_order;
        let mode = *self.layout_mode.borrow();
        let min_w = if mode == LayoutMode::Auto || max_x <= viewport_w {
            1
        } else {
            max_x + 24
        };
        animate_grid_moves(
            &self.fixed,
            &self.anim_gen,
            &self.is_animating,
            moves,
            (min_w, max_y + 80),
            GRID_REORDER_ANIM_MS,
        );

        if mode != LayoutMode::Auto {
            if let Ok(mut conn) = db::open_db() {
                let _ = db::save_all_positions(&mut conn, &folder, &positions);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        columns_for_width, ease_out_cubic, exact_drop_position, has_additive_select_modifier,
        has_multi_select_modifier, interpolate_point, point_in_icon_bounds, rects_intersect,
        snap_to_grid_cell, MARGIN_LEFT, MARGIN_TOP,
    };
    use gtk4::gdk;
    use malus_de_common::config::BranchesConfig;

    #[test]
    fn exact_drop_position_preserves_pointer_grab_offset() {
        // Si el usuario tomó el icono en (42, 70) respecto a su esquina superior izquierda
        // y lo soltó con el cursor en (342, 270), la esquina del icono queda en (300, 200).
        assert_eq!(exact_drop_position(342.0, 270.0, (42.0, 70.0)), (300, 200));
        assert_eq!(exact_drop_position(10.0, 10.0, (42.0, 70.0)), (0, 0));
    }

    #[test]
    fn ease_out_cubic_and_interpolation_follow_macos_curve() {
        assert_eq!(ease_out_cubic(-0.5), 0.0);
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert!((ease_out_cubic(0.5) - 0.875).abs() < 1e-6);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_cubic(1.5), 1.0);

        let mid = interpolate_point((24.0, 24.0), (140.0, 144.0), ease_out_cubic(0.5));
        assert!((mid.0 - 125.5).abs() < 1e-6);
        assert!((mid.1 - 129.0).abs() < 1e-6);
    }

    #[test]
    fn grid_columns_adapt_to_window_and_pane_width() {
        let cell_w = BranchesConfig::default().icon_grid_metrics().cell_width();
        assert_eq!(cell_w, 116);

        // Panel estrecho (Split View ~420px): 3 columnas
        assert_eq!(columns_for_width(420, cell_w), 3);
        // Ventana estándar (~860px tras restar sidebar): 7 columnas
        assert_eq!(columns_for_width(860, cell_w), 7);
        // Ventana maximizada (~1700px): 14 columnas
        assert_eq!(columns_for_width(1700, cell_w), 14);
        // Mínimo garantizado de 1 columna aunque sea muy estrecha
        assert_eq!(columns_for_width(80, cell_w), 1);
    }

    #[test]
    fn snap_to_grid_cell_aligns_freely_dragged_icon_to_nearest_slot() {
        let metrics = BranchesConfig::default().icon_grid_metrics();
        let (x, y) = snap_to_grid_cell(
            MARGIN_LEFT + metrics.cell_width() * 2 + 15,
            MARGIN_TOP + metrics.cell_height() - 10,
            metrics.cell_width(),
            metrics.cell_height(),
        );
        assert_eq!(x, MARGIN_LEFT + metrics.cell_width() * 2);
        assert_eq!(y, MARGIN_TOP + metrics.cell_height());
    }

    #[test]
    fn canvas_hit_test_distinguishes_icons_from_empty_space() {
        assert!(point_in_icon_bounds(50.0, 60.0, 24.0, 24.0, 108.0, 112.0));
        assert!(!point_in_icon_bounds(150.0, 60.0, 24.0, 24.0, 108.0, 112.0));
        assert!(!point_in_icon_bounds(10.0, 60.0, 24.0, 24.0, 108.0, 112.0));

        // Selección de área por rectángulo elástico (marquee)
        assert!(rects_intersect(
            10.0, 10.0, 80.0, 80.0, 24.0, 24.0, 132.0, 136.0
        ));
        assert!(!rects_intersect(
            200.0, 200.0, 300.0, 300.0, 24.0, 24.0, 132.0, 136.0
        ));

        // Modificadores individuales (Ctrl solo, Super solo, Shift solo)
        assert!(has_multi_select_modifier(gdk::ModifierType::CONTROL_MASK));
        assert!(has_multi_select_modifier(gdk::ModifierType::SUPER_MASK));
        assert!(!has_multi_select_modifier(gdk::ModifierType::empty()));
        assert!(has_additive_select_modifier(gdk::ModifierType::SHIFT_MASK));
    }
}

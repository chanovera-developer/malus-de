use crate::fs_backend::{open_file, FileItem};
use crate::views::{show_item_context_menu, NavigateCallback, SelectionCallback};
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, DrawingArea, GestureClick, Label, ListBox, ListBoxRow, Orientation,
    Overlay, PolicyType, ScrolledWindow,
};
use malus_de_common::config::BranchesConfig;
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Anchos (px) de las 7 columnas configurables:
/// 0: Fecha mod., 1: Fecha creación, 2: Última apertura, 3: Fecha agregado, 4: Tamaño, 5: Clase, 6: Etiquetas.
type ColumnWidths = Rc<Cell<[i32; 7]>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ListViewOptions {
    col_visible: [bool; 7],
    use_relative_dates: bool,
    calculate_all_sizes: bool,
    show_icon_preview: bool,
}

impl ListViewOptions {
    fn from_config(cfg: &BranchesConfig) -> Self {
        Self {
            col_visible: [
                cfg.list_col_date_modified,
                cfg.list_col_date_created,
                cfg.list_col_date_last_opened,
                cfg.list_col_date_added,
                cfg.list_col_size,
                cfg.list_col_kind,
                cfg.list_col_tags,
            ],
            use_relative_dates: cfg.list_use_relative_dates,
            calculate_all_sizes: cfg.list_calculate_all_sizes,
            show_icon_preview: cfg.list_show_icon_preview,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SortCol {
    Name,
    DateModified,
    DateCreated,
    DateLastOpened,
    DateAdded,
    Size,
    Kind,
    Tags,
}

/// Orden elegido por el usuario al pulsar una cabecera: (columna, ascendente).
type SortState = Rc<Cell<Option<(SortCol, bool)>>>;

fn sort_items_preserving_groups(
    items: &mut [FileItem],
    groups: Option<&[String]>,
    state: Option<(SortCol, bool)>,
) {
    let Some(grp_slice) = groups else {
        sort_items(items, state);
        return;
    };
    if grp_slice.len() != items.len() {
        sort_items(items, state);
        return;
    }
    let mut start = 0;
    while start < items.len() {
        let label = &grp_slice[start];
        let mut end = start + 1;
        while end < items.len() && &grp_slice[end] == label {
            end += 1;
        }
        sort_items(&mut items[start..end], state);
        start = end;
    }
}

fn sort_items(items: &mut [FileItem], state: Option<(SortCol, bool)>) {
    let Some((col, asc)) = state else { return };
    items.sort_by(|a, b| {
        let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let ord = match col {
            SortCol::Name => b.is_dir.cmp(&a.is_dir).then_with(by_name),
            SortCol::DateModified => a.modified.cmp(&b.modified).then_with(by_name),
            SortCol::DateCreated => a
                .created
                .or(a.modified)
                .cmp(&b.created.or(b.modified))
                .then_with(by_name),
            SortCol::DateLastOpened => a
                .accessed
                .or(a.modified)
                .cmp(&b.accessed.or(b.modified))
                .then_with(by_name),
            SortCol::DateAdded => a
                .added
                .or(a.modified)
                .cmp(&b.added.or(b.modified))
                .then_with(by_name),
            SortCol::Size => a.size.cmp(&b.size).then_with(by_name),
            SortCol::Kind => a
                .kind_str
                .to_lowercase()
                .cmp(&b.kind_str.to_lowercase())
                .then_with(by_name),
            SortCol::Tags => by_name(),
        };
        if asc || (col == SortCol::Name && a.is_dir != b.is_dir) {
            ord
        } else {
            ord.reverse()
        }
    });
}

const LIST_INITIAL_BATCH: usize = 160;
const LIST_SYNC_FIRST_PAINT: usize = 48;
const LIST_IDLE_CHUNK: usize = 48;
const LIST_SCROLL_CHUNK: usize = 160;

#[derive(Clone)]
struct ListPopulateState {
    list_box: ListBox,
    scrolled: ScrolledWindow,
    zebra_bg: DrawingArea,
    items: Rc<RefCell<Vec<FileItem>>>,
    groups: Rc<RefCell<Option<Vec<String>>>>,
    icon_size: Rc<Cell<i32>>,
    col_widths: ColumnWidths,
    options: Rc<Cell<ListViewOptions>>,
    dir_size_cache: Rc<RefCell<std::collections::HashMap<PathBuf, u64>>>,
    dir_size_gen: Rc<Cell<u64>>,
    on_navigate: NavigateCallback,
    item_depths: Rc<RefCell<Vec<u8>>>,
    expanded_dirs: Rc<RefCell<std::collections::HashSet<PathBuf>>>,
    on_toggle_expand: Rc<RefCell<Option<Rc<dyn Fn(PathBuf)>>>>,
    populate_gen: Rc<Cell<u64>>,
    materialized_count: Rc<Cell<usize>>,
    target_limit: Rc<Cell<usize>>,
    idle_running: Rc<Cell<bool>>,
    last_group_rendered: Rc<RefCell<Option<String>>>,
    group_stripe_idx: Rc<Cell<usize>>,
    row_images: Rc<RefCell<Vec<(gtk4::Image, usize)>>>,
    tags_map: Rc<RefCell<std::collections::HashMap<PathBuf, Vec<(String, String)>>>>,
    pending_thumb_timer: Rc<Cell<Option<glib::SourceId>>>,
}

impl ListPopulateState {
    fn append_range(&self, end_exclusive: usize) {
        let items_guard = self.items.borrow();
        let groups_guard = self.groups.borrow();
        let tags_guard = self.tags_map.borrow();
        let start = self.materialized_count.get();
        let end = end_exclusive.min(items_guard.len());
        if start >= end {
            return;
        }
        let icon_px = self.icon_size.get();
        let widths = self.col_widths.get();
        let opts = self.options.get();
        let dir_sizes = self.dir_size_cache.borrow();
        let depths_guard = self.item_depths.borrow();
        let expanded_guard = self.expanded_dirs.borrow();
        let toggle_cb = self.on_toggle_expand.borrow().clone();
        let mut last_group = self.last_group_rendered.borrow_mut();
        let mut row_imgs = self.row_images.borrow_mut();

        for idx in start..end {
            let item = &items_guard[idx];
            if let Some(grp) = groups_guard
                .as_deref()
                .and_then(|g| g.get(idx))
                .map(|s| s.as_str())
            {
                if last_group.as_deref() != Some(grp) {
                    *last_group = Some(grp.to_string());
                    let group_count = groups_guard
                        .as_deref()
                        .map(|g| {
                            g[idx..]
                                .iter()
                                .take_while(|label| label.as_str() == grp)
                                .count()
                        })
                        .unwrap_or(1);
                    let hdr_box = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(8)
                        .hexpand(true)
                        .css_classes(["branches-list-group-box"])
                        .build();
                    let hdr_lbl = Label::builder()
                        .label(grp)
                        .halign(Align::Start)
                        .hexpand(true)
                        .css_classes(["branches-list-group-label"])
                        .build();
                    let count_lbl = Label::builder()
                        .label(&group_count.to_string())
                        .halign(Align::End)
                        .css_classes(["branches-group-count"])
                        .build();
                    hdr_box.append(&hdr_lbl);
                    hdr_box.append(&count_lbl);
                    let hdr_row = ListBoxRow::builder()
                        .child(&hdr_box)
                        .selectable(false)
                        .activatable(false)
                        .css_classes(["branches-list-group-row"])
                        .build();
                    self.list_box.append(&hdr_row);
                    self.group_stripe_idx.set(0);
                }
            }
            let depth = depths_guard.get(idx).copied().unwrap_or(0);
            let is_expanded = item.is_dir && expanded_guard.contains(&item.path);
            let stripe_idx = self.group_stripe_idx.get();
            self.group_stripe_idx.set(stripe_idx + 1);
            let (row, img) = create_list_row(
                item,
                self.items.clone(),
                icon_px,
                widths,
                opts,
                &dir_sizes,
                &tags_guard,
                self.on_navigate.clone(),
                depth,
                is_expanded,
                toggle_cb.clone(),
            );
            unsafe {
                row.set_data("list_item_idx", idx);
                row.set_data("list_stripe_idx", stripe_idx);
            }
            self.list_box.append(&row);
            row_imgs.push((img, idx));
        }
        self.materialized_count.set(end);
    }

    fn request_visible_thumbnails(&self) {
        if !self.options.get().show_icon_preview {
            return;
        }
        let row_imgs = self.row_images.borrow();
        if row_imgs.is_empty() {
            return;
        }
        let items_guard = self.items.borrow();
        let icon_px = self.icon_size.get();
        let vadj = self.scrolled.vadjustment();
        let scroll_y = vadj.value();
        let page_h = vadj.page_size().max(600.0);
        let row_h = (icon_px as f64 + 14.0).max(28.0);
        let start_idx = ((scroll_y - page_h * 0.5) / row_h).floor().max(0.0) as usize;
        let end_idx = (((scroll_y + page_h * 1.6) / row_h).ceil().max(0.0) as usize)
            .min(row_imgs.len());

        for (img, item_idx) in row_imgs.iter().take(end_idx).skip(start_idx) {
            if let Some(item) = items_guard.get(*item_idx) {
                crate::views::request_item_image_thumbnail_if_needed(
                    img,
                    item,
                    icon_px,
                    Some("branches-row-thumb"),
                );
            }
        }
    }

    fn schedule_visible_thumbnails(&self) {
        if let Some(prev) = self.pending_thumb_timer.take() {
            prev.remove();
        }
        let st = self.clone();
        let timer_slot = self.pending_thumb_timer.clone();
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(35), move || {
            timer_slot.set(None);
            st.request_visible_thumbnails();
        });
        self.pending_thumb_timer.set(Some(id));
    }

    fn schedule_chunk_pump(&self) {
        if self.idle_running.get() {
            return;
        }
        let target = self.target_limit.get().min(self.items.borrow().len());
        if self.materialized_count.get() >= target {
            return;
        }
        self.idle_running.set(true);
        let gen = self.populate_gen.get();
        let st = self.clone();
        glib::idle_add_local(move || {
            if st.populate_gen.get() != gen {
                st.idle_running.set(false);
                return glib::ControlFlow::Break;
            }
            let total = st.items.borrow().len();
            let target = st.target_limit.get().min(total);
            let curr = st.materialized_count.get();
            if curr >= target {
                st.idle_running.set(false);
                st.zebra_bg.queue_draw();
                st.schedule_visible_thumbnails();
                return glib::ControlFlow::Break;
            }
            let next_end = (curr + LIST_IDLE_CHUNK).min(target);
            st.append_range(next_end);
            if st.materialized_count.get() >= target {
                st.idle_running.set(false);
                st.zebra_bg.queue_draw();
                st.schedule_visible_thumbnails();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn reset_and_populate(&self, min_materialize: usize) {
        let next_gen = self.populate_gen.get().wrapping_add(1);
        self.populate_gen.set(next_gen);
        self.idle_running.set(false);
        if let Some(prev) = self.pending_thumb_timer.take() {
            prev.remove();
        }
        while let Some(child) = self.list_box.first_child() {
            self.list_box.remove(&child);
        }
        self.materialized_count.set(0);
        *self.last_group_rendered.borrow_mut() = None;
        self.group_stripe_idx.set(0);
        self.row_images.borrow_mut().clear();
        *self.tags_map.borrow_mut() = crate::views::load_tags_map();

        let total = self.items.borrow().len();
        let target = LIST_INITIAL_BATCH.max(min_materialize).min(total);
        self.target_limit.set(target);

        let sync_end = LIST_SYNC_FIRST_PAINT.max(min_materialize).min(target);
        self.append_range(sync_end);
        self.zebra_bg.queue_draw();
        self.schedule_visible_thumbnails();
        self.schedule_chunk_pump();
        self.schedule_dir_size_calculation();
    }

    fn schedule_dir_size_calculation(&self) {
        let next_gen = self.dir_size_gen.get().wrapping_add(1);
        self.dir_size_gen.set(next_gen);
        let opts = self.options.get();
        if !opts.calculate_all_sizes || !opts.col_visible[4] {
            return;
        }
        let dirs: Vec<PathBuf> = {
            let cache = self.dir_size_cache.borrow();
            self.items
                .borrow()
                .iter()
                .filter(|it| it.is_dir && !cache.contains_key(&it.path))
                .take(64)
                .map(|it| it.path.clone())
                .collect()
        };
        if dirs.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<(PathBuf, u64)>();
        std::thread::spawn(move || {
            for dir in dirs {
                let bytes = crate::fs_backend::calculate_dir_size_bounded(&dir, 4000);
                if tx.send((dir, bytes)).is_err() {
                    break;
                }
            }
        });
        let st = self.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
            if st.dir_size_gen.get() != next_gen || !st.options.get().calculate_all_sizes {
                return glib::ControlFlow::Break;
            }
            let mut updated = Vec::new();
            loop {
                match rx.try_recv() {
                    Ok(pair) => updated.push(pair),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if !updated.is_empty() {
                            st.apply_calculated_dir_sizes(updated);
                        }
                        return glib::ControlFlow::Break;
                    }
                }
            }
            if !updated.is_empty() {
                st.apply_calculated_dir_sizes(updated);
            }
            glib::ControlFlow::Continue
        });
    }

    fn apply_calculated_dir_sizes(&self, pairs: Vec<(PathBuf, u64)>) {
        {
            let mut cache = self.dir_size_cache.borrow_mut();
            for (p, sz) in &pairs {
                cache.insert(p.clone(), *sz);
            }
        }
        let items = self.items.borrow();
        let mut child = self.list_box.first_child();
        while let Some(w) = child {
            if let Some(row) = w.downcast_ref::<ListBoxRow>() {
                if let Some(idx) =
                    unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }
                {
                    if let Some(it) = items.get(idx) {
                        if let Some((_, bytes)) = pairs.iter().find(|(p, _)| *p == it.path) {
                            let text = crate::fs_backend::format_size(*bytes);
                            if let Some(hbox) = row_content_box(row) {
                                // Columna 5 es Tamaño (0=Nombre, 1..4=Fechas, 5=Tamaño)
                                let mut c = hbox.first_child();
                                for _ in 0..5 {
                                    c = c.and_then(|n| n.next_sibling());
                                }
                                if let Some(lbl) = c.and_then(|n| n.downcast::<Label>().ok()) {
                                    lbl.set_label(&text);
                                    lbl.set_tooltip_text(Some(&text));
                                }
                            }
                        }
                    }
                }
            }
            child = w.next_sibling();
        }
    }

    fn ensure_materialized_up_to(&self, count: usize) {
        let total = self.items.borrow().len();
        let desired = count.min(total);
        if desired > self.target_limit.get() {
            self.target_limit.set(desired);
        }
        if self.materialized_count.get() < desired {
            self.append_range(desired);
            self.zebra_bg.queue_draw();
            self.schedule_visible_thumbnails();
        }
    }

    fn on_scroll_changed(&self) {
        self.zebra_bg.queue_draw();
        let vadj = self.scrolled.vadjustment();
        let total = self.items.borrow().len();
        if self.target_limit.get() < total
            && vadj.value() + vadj.page_size() >= vadj.upper() - 600.0
        {
            let next_target = (self.target_limit.get() + LIST_SCROLL_CHUNK).min(total);
            self.target_limit.set(next_target);
            self.schedule_chunk_pump();
        }
        self.schedule_visible_thumbnails();
    }
}

fn row_for_item_index(list_box: &ListBox, target_idx: usize) -> Option<ListBoxRow> {
    let mut child = list_box.first_child();
    while let Some(w) = child {
        if let Some(row) = w.downcast_ref::<ListBoxRow>() {
            let idx = unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) };
            if idx == Some(target_idx) {
                return Some(row.clone());
            }
        }
        child = w.next_sibling();
    }
    None
}

const DEFAULT_COLUMN_WIDTHS: [i32; 7] = [160, 160, 160, 160, 92, 145, 130];
const MIN_COLUMN_WIDTH: i32 = 50;
const MAX_COLUMN_WIDTH: i32 = 600;
const LIST_ROW_INSET_X: f64 = 10.0;

/// Determina qué esquinas (superiores, inferiores) llevan curvatura squircle en una fila
/// seleccionada: los extremos de un bloque continuo se redondean y las uniones internas quedan rectas.
fn selection_squircle_corners(prev_selected: bool, next_selected: bool) -> (bool, bool) {
    (!prev_selected, !next_selected)
}

fn row_revealer(row: &ListBoxRow) -> Option<gtk4::Revealer> {
    row.child()?.downcast::<gtk4::Revealer>().ok()
}

fn row_overlay(row: &ListBoxRow) -> Option<Overlay> {
    let child = row.child()?;
    if let Ok(rev) = child.clone().downcast::<gtk4::Revealer>() {
        rev.child()?.downcast::<Overlay>().ok()
    } else {
        child.downcast::<Overlay>().ok()
    }
}

fn row_content_box(row: &ListBoxRow) -> Option<GtkBox> {
    if let Some(ov) = row_overlay(row) {
        ov.last_child()?.downcast::<GtkBox>().ok()
    } else {
        row.child()?.downcast::<GtkBox>().ok()
    }
}

fn row_bg_area(row: &ListBoxRow) -> Option<DrawingArea> {
    let ov = row_overlay(row)?;
    ov.first_child()?.downcast::<DrawingArea>().ok()
}

fn row_disclosure_chevron(row: &ListBoxRow) -> Option<DrawingArea> {
    let hbox = row_content_box(row)?;
    let name_box = hbox.first_child()?.downcast::<GtkBox>().ok()?;
    let first = name_box.first_child()?;
    if first.has_css_class("branches-list-disclosure") {
        first.downcast::<DrawingArea>().ok()
    } else {
        None
    }
}

fn animate_list_chevron(row: &ListBoxRow, from_angle: f64, to_angle: f64) {
    let Some(area) = row_disclosure_chevron(row) else {
        return;
    };
    let Some(angle_ptr) = (unsafe { area.data::<Rc<Cell<f64>>>("chevron_angle") }) else {
        return;
    };
    let angle_cell = unsafe { angle_ptr.as_ref() }.clone();
    let Some(gen_ptr) = (unsafe { area.data::<Rc<Cell<u64>>>("chevron_anim_gen") }) else {
        return;
    };
    let gen_cell = unsafe { gen_ptr.as_ref() }.clone();
    let next_gen = gen_cell.get().wrapping_add(1);
    gen_cell.set(next_gen);
    angle_cell.set(from_angle);
    area.queue_draw();

    if area.root().is_none() || (to_angle - from_angle).abs() < 0.001 {
        angle_cell.set(to_angle);
        area.queue_draw();
        return;
    }

    let start_us: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    let duration_us = 180_000.0;
    area.add_tick_callback(move |da, clock| {
        if gen_cell.get() != next_gen {
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        let t0 = match start_us.get() {
            Some(v) => v,
            None => {
                start_us.set(Some(now));
                now
            }
        };
        let raw = ((now - t0) as f64 / duration_us).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - raw).powi(3);
        angle_cell.set(from_angle + (to_angle - from_angle) * eased);
        da.queue_draw();
        if raw >= 1.0 {
            angle_cell.set(to_angle);
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn start_zebra_sync_anim(list_box: &ListBox, zebra_bg: &DrawingArea) {
    if list_box.root().is_none() {
        zebra_bg.queue_draw();
        return;
    }
    let zebra_c = zebra_bg.downgrade();
    let start_us: Rc<Cell<Option<i64>>> = Rc::new(Cell::new(None));
    list_box.add_tick_callback(move |_, clock| {
        let now = clock.frame_time();
        let t0 = match start_us.get() {
            Some(v) => v,
            None => {
                start_us.set(Some(now));
                now
            }
        };
        if let Some(z) = zebra_c.upgrade() {
            z.queue_draw();
        }
        if (now - t0) >= 220_000 {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn redraw_all_list_row_bgs(list_box: &ListBox) {
    let mut child = list_box.first_child();
    while let Some(w) = child {
        if let Some(row) = w.downcast_ref::<ListBoxRow>() {
            if let Some(bg) = row_bg_area(row) {
                bg.queue_draw();
            }
        }
        child = w.next_sibling();
    }
}

pub struct ListView {
    container: GtkBox,
    header_scroll: ScrolledWindow,
    header: GtkBox,
    scrolled: ScrolledWindow,
    list_box: ListBox,
    zebra_bg: DrawingArea,
    items: Rc<RefCell<Vec<FileItem>>>,
    root_items: Rc<RefCell<Vec<FileItem>>>,
    root_groups: Rc<RefCell<Option<Vec<String>>>>,
    groups: Rc<RefCell<Option<Vec<String>>>>,
    item_depths: Rc<RefCell<Vec<u8>>>,
    expanded_dirs: Rc<RefCell<std::collections::HashSet<PathBuf>>>,
    expanded_children_cache: Rc<RefCell<std::collections::HashMap<PathBuf, Vec<FileItem>>>>,
    current_folder: Rc<RefCell<Option<PathBuf>>>,
    pending_select_name: Rc<RefCell<Option<String>>>,
    icon_size: Rc<Cell<i32>>,
    sidebar_inset: Rc<Cell<i32>>,
    #[allow(dead_code)]
    col_widths: ColumnWidths,
    options: Rc<Cell<ListViewOptions>>,
    sort_state: SortState,
    populate: ListPopulateState,
    #[allow(dead_code)]
    on_navigate: NavigateCallback,
    #[allow(dead_code)]
    on_selection_changed: SelectionCallback,
}

impl ListView {
    pub fn new(on_navigate: NavigateCallback, on_selection_changed: SelectionCallback) -> Self {
        let cfg = BranchesConfig::load();
        let icon_size = Rc::new(Cell::new(cfg.clamped_list_icon_size()));
        let sidebar_inset = Rc::new(Cell::new(0i32));
        let options = Rc::new(Cell::new(ListViewOptions::from_config(&cfg)));
        let dir_size_cache = Rc::new(RefCell::new(std::collections::HashMap::<PathBuf, u64>::new()));
        let dir_size_gen = Rc::new(Cell::new(0u64));
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("branches-list-view");
        crate::views::apply_text_size_css_class(&container, cfg.list_text_size);

        let col_widths: ColumnWidths = Rc::new(Cell::new(DEFAULT_COLUMN_WIDTHS));

        let list_box = ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Multiple)
            // Con activación por clic simple, GTK añade cada fila pulsada a la selección
            // múltiple; desactivarlo da el comportamiento estándar: clic reemplaza,
            // Ctrl+clic alterna y Mayús+clic extiende.
            .activate_on_single_click(false)
            .build();

        let sort_state: SortState = Rc::new(Cell::new(None));

        let sel_cb = on_selection_changed.clone();
        list_box.connect_selected_rows_changed(move |lb| {
            // Redibujar todas las filas para actualizar esquinas squircle en selecciones continuas
            redraw_all_list_row_bgs(lb);
            let count = lb.selected_rows().len();
            sel_cb(count);
        });

        let current_folder = Rc::new(RefCell::new(None::<PathBuf>));
        let items = Rc::new(RefCell::new(Vec::<FileItem>::new()));
        let root_items = Rc::new(RefCell::new(Vec::<FileItem>::new()));
        let root_groups = Rc::new(RefCell::new(None::<Vec<String>>));
        let groups = Rc::new(RefCell::new(None::<Vec<String>>));
        let item_depths = Rc::new(RefCell::new(Vec::<u8>::new()));
        let expanded_dirs = Rc::new(RefCell::new(std::collections::HashSet::<PathBuf>::new()));
        let expanded_children_cache =
            Rc::new(RefCell::new(std::collections::HashMap::<PathBuf, Vec<FileItem>>::new()));
        let on_toggle_expand: Rc<RefCell<Option<Rc<dyn Fn(PathBuf)>>>> =
            Rc::new(RefCell::new(None));
        let pending_select_name = Rc::new(RefCell::new(None::<String>));

        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Automatic)
            .overlay_scrolling(true)
            .vexpand(true)
            .child(&list_box)
            .css_classes(["branches-list-scroll"])
            .build();

        // Delegar el desplazamiento por teclado directamente al ListBox y desactivar
        // scroll-to-focus automático del Viewport para evitar saltos espurios al inicio
        // cuando cambian miniaturas, metadatos o foco de la ventana.
        list_box.set_adjustment(Some(&scrolled.vadjustment()));
        if let Some(vp) = scrolled
            .child()
            .and_then(|c| c.downcast::<gtk4::Viewport>().ok())
        {
            vp.set_scroll_to_focus(false);
        }

        // Franjas horizontales squircle alternadas (estilo macOS Tahoe Finder) bajo las filas vacías
        let zebra_bg = DrawingArea::new();
        zebra_bg.add_css_class("branches-list-bands");
        zebra_bg.set_can_target(false);
        zebra_bg.set_hexpand(true);
        zebra_bg.set_vexpand(true);
        {
            let lb_weak = list_box.downgrade();
            let vadj = scrolled.vadjustment();
            let inset_z = sidebar_inset.clone();
            zebra_bg.set_draw_func(move |area, cr, w, h| {
                let width = w as f64;
                let height = h as f64;
                let inset_f = inset_z.get().max(0) as f64;
                if width <= inset_f + LIST_ROW_INSET_X * 2.0 + 4.0 || height <= 2.0 {
                    return;
                }
                let Some(lb) = lb_weak.upgrade() else {
                    return;
                };
                let mut tail_stripe_idx = 0usize;
                let mut total_rows_h = 0.0f64;
                let mut sample_row_h = 0.0f64;
                let mut last_visible_child: Option<gtk4::Widget> = None;
                let mut child = lb.first_child();
                while let Some(w_child) = child {
                    if w_child.is_visible() {
                        let ch = w_child.height() as f64;
                        total_rows_h += ch;
                        if w_child.has_css_class("branches-list-group-row") {
                            tail_stripe_idx = 0;
                        } else if w_child.has_css_class("branches-list-row") {
                            if sample_row_h <= 0.0 && ch >= 16.0 {
                                sample_row_h = ch;
                            }
                            tail_stripe_idx += 1;
                        }
                        last_visible_child = Some(w_child.clone());
                    }
                    child = w_child.next_sibling();
                }
                let row_h = if sample_row_h >= 16.0 {
                    sample_row_h
                } else {
                    28.0
                };
                let raw_start_y = if let Some(ref last_w) = last_visible_child {
                    last_w
                        .compute_bounds(area)
                        .map(|b| (b.y() + b.height()) as f64)
                        .unwrap_or_else(|| lb.margin_top() as f64 + total_rows_h - vadj.value())
                } else {
                    lb.compute_bounds(area)
                        .map(|b| b.y() as f64)
                        .unwrap_or_else(|| lb.margin_top() as f64 - vadj.value())
                };
                if raw_start_y >= height {
                    return;
                }
                let (mut y, mut idx) =
                    align_empty_zebra_start(raw_start_y, tail_stripe_idx, row_h);
                let fg = area.color();
                let draw_x = inset_f + LIST_ROW_INSET_X;
                let draw_w = width - inset_f - LIST_ROW_INSET_X * 2.0;
                let radius = (row_h * 0.38).clamp(7.0, 11.0);
                while y < height {
                    if is_even_display_row_shaded(idx) {
                        let _ = cr.save();
                        crate::app_window::squircle_path_corners(
                            cr,
                            draw_x,
                            y,
                            draw_w,
                            row_h,
                            radius,
                            true,
                            true,
                        );
                        cr.set_source_rgba(
                            fg.red() as f64,
                            fg.green() as f64,
                            fg.blue() as f64,
                            0.035,
                        );
                        let _ = cr.fill();
                        let _ = cr.restore();
                    }
                    y += row_h;
                    idx += 1;
                }
            });
        }

        let populate = ListPopulateState {
            list_box: list_box.clone(),
            scrolled: scrolled.clone(),
            zebra_bg: zebra_bg.clone(),
            items: items.clone(),
            groups: groups.clone(),
            icon_size: icon_size.clone(),
            col_widths: col_widths.clone(),
            options: options.clone(),
            dir_size_cache: dir_size_cache.clone(),
            dir_size_gen: dir_size_gen.clone(),
            on_navigate: on_navigate.clone(),
            item_depths: item_depths.clone(),
            expanded_dirs: expanded_dirs.clone(),
            on_toggle_expand: on_toggle_expand.clone(),
            populate_gen: Rc::new(Cell::new(0)),
            materialized_count: Rc::new(Cell::new(0)),
            target_limit: Rc::new(Cell::new(0)),
            idle_running: Rc::new(Cell::new(false)),
            last_group_rendered: Rc::new(RefCell::new(None)),
            group_stripe_idx: Rc::new(Cell::new(0)),
            row_images: Rc::new(RefCell::new(Vec::new())),
            tags_map: Rc::new(RefCell::new(std::collections::HashMap::new())),
            pending_thumb_timer: Rc::new(Cell::new(None)),
        };

        {
            let pop_scroll = populate.clone();
            scrolled.vadjustment().connect_value_changed(move |_| {
                pop_scroll.on_scroll_changed();
            });
        }

        // Reconstruir árbol aplanado al expandir/contraer subcarpetas (chevron o teclas → / ←)
        let rebuild_tree_cb: Rc<dyn Fn(Option<PathBuf>)> = {
            let list_box = list_box.clone();
            let scrolled = scrolled.clone();
            let zebra_bg = zebra_bg.clone();
            let items = items.clone();
            let root_items = root_items.clone();
            let root_groups = root_groups.clone();
            let groups = groups.clone();
            let item_depths = item_depths.clone();
            let expanded_dirs = expanded_dirs.clone();
            let cache = expanded_children_cache.clone();
            let sort_state = sort_state.clone();
            let pop = populate.clone();
            Rc::new(move |focus_path: Option<PathBuf>| {
                let saved_scroll_y = scrolled.vadjustment().value();
                let selected_paths: std::collections::HashSet<PathBuf> =
                    crate::views::list_box_selected_items(&list_box, &items.borrow())
                        .into_iter()
                        .map(|i| i.path)
                        .collect();
                let (flat_items, flat_depths, flat_groups) = flatten_list_tree(
                    &root_items.borrow(),
                    root_groups.borrow().as_deref(),
                    &expanded_dirs.borrow(),
                    &cache.borrow(),
                    sort_state.get(),
                );
                *items.borrow_mut() = flat_items;
                *item_depths.borrow_mut() = flat_depths;
                *groups.borrow_mut() = flat_groups;
                let prev_mat = pop.materialized_count.get();
                pop.reset_and_populate(prev_mat.max(80));

                let items_ref = items.borrow();
                for (idx, it) in items_ref.iter().enumerate() {
                    if focus_path.as_ref() == Some(&it.path) || selected_paths.contains(&it.path) {
                        if let Some(row) = row_for_item_index(&list_box, idx) {
                            list_box.select_row(Some(&row));
                            if focus_path.as_ref() == Some(&it.path) {
                                row.grab_focus();
                            }
                        }
                    }
                }
                let scrolled_c = scrolled.clone();
                let zebra_c = zebra_bg.clone();
                glib::idle_add_local_once(move || {
                    let vadj = scrolled_c.vadjustment();
                    let max_y = (vadj.upper() - vadj.page_size()).max(vadj.lower());
                    vadj.set_value(saved_scroll_y.clamp(vadj.lower(), max_y));
                    zebra_c.queue_draw();
                });
            })
        };

        let tree_anim_gen = Rc::new(Cell::new(0u64));
        let toggle_expand_fn: Rc<dyn Fn(PathBuf)> = {
            let list_box = list_box.clone();
            let zebra_bg = zebra_bg.clone();
            let items = items.clone();
            let item_depths = item_depths.clone();
            let expanded_dirs = expanded_dirs.clone();
            let cache = expanded_children_cache.clone();
            let rebuild_tree = rebuild_tree_cb.clone();
            let anim_gen = tree_anim_gen.clone();
            Rc::new(move |dir_path: PathBuf| {
                let my_gen = anim_gen.get().wrapping_add(1);
                anim_gen.set(my_gen);
                let already_open = expanded_dirs.borrow().contains(&dir_path);

                if already_open {
                    expanded_dirs.borrow_mut().remove(&dir_path);
                    let (parent_idx_opt, desc_indices) = {
                        let items_ref = items.borrow();
                        let depths_ref = item_depths.borrow();
                        if let Some(p_idx) = items_ref.iter().position(|it| it.path == dir_path) {
                            let p_depth = depths_ref.get(p_idx).copied().unwrap_or(0);
                            let mut descs = Vec::new();
                            for k in (p_idx + 1)..items_ref.len() {
                                if depths_ref.get(k).copied().unwrap_or(0) > p_depth {
                                    descs.push(k);
                                } else {
                                    break;
                                }
                            }
                            (Some(p_idx), descs)
                        } else {
                            (None, Vec::new())
                        }
                    };

                    if let Some(p_idx) = parent_idx_opt {
                        if let Some(p_row) = row_for_item_index(&list_box, p_idx) {
                            animate_list_chevron(&p_row, 0.0, -std::f64::consts::FRAC_PI_2);
                        }
                    }

                    let mut animated_any = false;
                    for d_idx in desc_indices {
                        if let Some(d_row) = row_for_item_index(&list_box, d_idx) {
                            d_row.add_css_class("branches-list-row-anim-hidden");
                            if let Some(rev) = row_revealer(&d_row) {
                                rev.set_reveal_child(false);
                                animated_any = true;
                            }
                        }
                    }

                    if animated_any {
                        start_zebra_sync_anim(&list_box, &zebra_bg);
                        let gen_c = anim_gen.clone();
                        let rebuild_c = rebuild_tree.clone();
                        let dir_c = dir_path.clone();
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(195),
                            move || {
                                if gen_c.get() == my_gen {
                                    rebuild_c(Some(dir_c));
                                }
                            },
                        );
                    } else {
                        rebuild_tree(Some(dir_path));
                    }
                } else {
                    expanded_dirs.borrow_mut().insert(dir_path.clone());
                    let show_hidden = BranchesConfig::load().show_hidden;
                    let children = crate::fs_backend::load_directory(
                        &dir_path,
                        show_hidden,
                        crate::state::SortBy::Name,
                        crate::state::SortOrder::Ascending,
                        "",
                    )
                    .unwrap_or_default();
                    cache.borrow_mut().insert(dir_path.clone(), children);
                    rebuild_tree(Some(dir_path.clone()));

                    let (parent_idx_opt, desc_indices) = {
                        let items_ref = items.borrow();
                        let depths_ref = item_depths.borrow();
                        if let Some(p_idx) = items_ref.iter().position(|it| it.path == dir_path) {
                            let p_depth = depths_ref.get(p_idx).copied().unwrap_or(0);
                            let mut descs = Vec::new();
                            for k in (p_idx + 1)..items_ref.len() {
                                if depths_ref.get(k).copied().unwrap_or(0) > p_depth {
                                    descs.push(k);
                                } else {
                                    break;
                                }
                            }
                            (Some(p_idx), descs)
                        } else {
                            (None, Vec::new())
                        }
                    };

                    if let Some(p_idx) = parent_idx_opt {
                        if let Some(p_row) = row_for_item_index(&list_box, p_idx) {
                            animate_list_chevron(&p_row, -std::f64::consts::FRAC_PI_2, 0.0);
                        }
                    }

                    let mut desc_rows = Vec::with_capacity(desc_indices.len());
                    for d_idx in desc_indices {
                        if let Some(d_row) = row_for_item_index(&list_box, d_idx) {
                            if let Some(rev) = row_revealer(&d_row) {
                                rev.set_transition_duration(0);
                                rev.set_reveal_child(false);
                                rev.set_transition_duration(190);
                            }
                            d_row.add_css_class("branches-list-row-anim-hidden");
                            desc_rows.push(d_row);
                        }
                    }

                    if !desc_rows.is_empty() {
                        start_zebra_sync_anim(&list_box, &zebra_bg);
                        let gen_c = anim_gen.clone();
                        glib::idle_add_local_once(move || {
                            if gen_c.get() != my_gen {
                                return;
                            }
                            for d_row in desc_rows {
                                d_row.remove_css_class("branches-list-row-anim-hidden");
                                if let Some(rev) = row_revealer(&d_row) {
                                    rev.set_reveal_child(true);
                                }
                            }
                        });
                    }
                }
            })
        };
        *on_toggle_expand.borrow_mut() = Some(toggle_expand_fn.clone());

        // Teclas → / ← para expandir/contraer carpetas en árbol (estilo macOS Finder)
        {
            let key_ctrl = gtk4::EventControllerKey::new();
            let lb_k = list_box.clone();
            let items_k = items.clone();
            let depths_k = item_depths.clone();
            let expanded_k = expanded_dirs.clone();
            let toggle_k = toggle_expand_fn.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if mods.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK
                        | gdk::ModifierType::META_MASK,
                ) {
                    return glib::Propagation::Proceed;
                }
                let Some(sel_row) = lb_k.selected_row() else {
                    return glib::Propagation::Proceed;
                };
                let Some(idx) =
                    (unsafe { sel_row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) })
                else {
                    return glib::Propagation::Proceed;
                };
                let (item_path, is_dir, depth) = {
                    let items_ref = items_k.borrow();
                    let Some(it) = items_ref.get(idx) else {
                        return glib::Propagation::Proceed;
                    };
                    let d = depths_k.borrow().get(idx).copied().unwrap_or(0);
                    (it.path.clone(), it.is_dir, d)
                };
                if key == gdk::Key::Right && is_dir {
                    if !expanded_k.borrow().contains(&item_path) {
                        toggle_k(item_path);
                    } else if let Some(next_row) = row_for_item_index(&lb_k, idx + 1) {
                        lb_k.unselect_all();
                        lb_k.select_row(Some(&next_row));
                        next_row.grab_focus();
                    }
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Left {
                    if is_dir && expanded_k.borrow().contains(&item_path) {
                        toggle_k(item_path);
                        return glib::Propagation::Stop;
                    }
                    if depth > 0 {
                        let depths_ref = depths_k.borrow();
                        if let Some(parent_idx) = (0..idx).rev().find(|&i| {
                            depths_ref.get(i).copied().unwrap_or(0) < depth
                        }) {
                            if let Some(p_row) = row_for_item_index(&lb_k, parent_idx) {
                                lb_k.unselect_all();
                                lb_k.select_row(Some(&p_row));
                                p_row.grab_focus();
                                return glib::Propagation::Stop;
                            }
                        }
                    }
                }
                glib::Propagation::Proceed
            });
            list_box.add_controller(key_ctrl);
        }

        // Reordenar al pulsar el nombre de una columna
        let on_sort: Rc<dyn Fn()> = {
            let list_box = list_box.clone();
            let zebra_bg = zebra_bg.clone();
            let items = items.clone();
            let root_items = root_items.clone();
            let root_groups = root_groups.clone();
            let groups = groups.clone();
            let item_depths = item_depths.clone();
            let expanded_dirs = expanded_dirs.clone();
            let cache = expanded_children_cache.clone();
            let state = sort_state.clone();
            let pop_sort = populate.clone();
            Rc::new(move || {
                let selected = crate::views::list_box_selected_items(&list_box, &items.borrow())
                    .into_iter()
                    .map(|i| i.path)
                    .collect::<Vec<_>>();
                {
                    let mut roots_mut = root_items.borrow_mut();
                    let rg_ref = root_groups.borrow();
                    sort_items_preserving_groups(&mut roots_mut, rg_ref.as_deref(), state.get());
                }
                let (flat_items, flat_depths, flat_groups) = flatten_list_tree(
                    &root_items.borrow(),
                    root_groups.borrow().as_deref(),
                    &expanded_dirs.borrow(),
                    &cache.borrow(),
                    state.get(),
                );
                *items.borrow_mut() = flat_items;
                *item_depths.borrow_mut() = flat_depths;
                *groups.borrow_mut() = flat_groups;
                crate::views::bump_thumbnail_epoch();
                pop_sort.reset_and_populate(0);
                for (idx, item) in items.borrow().iter().enumerate() {
                    if selected.contains(&item.path) {
                        if let Some(row) = row_for_item_index(&list_box, idx) {
                            list_box.select_row(Some(&row));
                        }
                    }
                }
                zebra_bg.queue_draw();
            })
        };

        // Cabecera de columnas (redimensionable y ordenable) sincronizada horizontalmente con el scroll
        let header = create_list_header(&col_widths, &options, &list_box, &sort_state, on_sort);
        let header_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::External)
            .vscrollbar_policy(PolicyType::Never)
            .propagate_natural_height(true)
            .hexpand(true)
            .vexpand(false)
            .hadjustment(&scrolled.hadjustment())
            .child(&header)
            .build();

        let bg_click = GestureClick::new();
        bg_click.set_button(gdk::BUTTON_SECONDARY);
        let scrolled_menu = scrolled.clone();
        bg_click.connect_pressed(move |g, _n, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            crate::views::show_background_context_menu(&scrolled_menu, x, y);
        });
        scrolled.add_controller(bg_click);

        // Ancla para selección por rango con Shift+Clic y estado del rectángulo elástico (marquee)
        let selection_anchor: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        {
            let shift_click = GestureClick::new();
            shift_click.set_button(gdk::BUTTON_PRIMARY);
            shift_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
            let lb_s = list_box.clone();
            let anchor_s = selection_anchor.clone();
            shift_click.connect_pressed(move |g, n_press, x, y| {
                if n_press != 1 {
                    return;
                }
                if let Some(picked) = lb_s.pick(x, y, gtk4::PickFlags::DEFAULT) {
                    if widget_or_ancestor_has_class(&picked, "branches-list-disclosure") {
                        return;
                    }
                }
                let mods = g.current_event_state();
                let target_row = lb_s.row_at_y(y.round() as i32);
                let Some(row) = target_row else {
                    if !crate::views::is_multi_select_modifier(mods) {
                        lb_s.unselect_all();
                        anchor_s.set(None);
                    }
                    return;
                };
                let Some(idx) = row_item_index(&row) else {
                    return;
                };
                if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                    let anchor = anchor_s.get().or_else(|| first_selected_item_index(&lb_s));
                    if let Some(a) = anchor {
                        g.set_state(gtk4::EventSequenceState::Claimed);
                        if !mods.intersects(
                            gdk::ModifierType::CONTROL_MASK
                                | gdk::ModifierType::SUPER_MASK
                                | gdk::ModifierType::META_MASK,
                        ) {
                            lb_s.unselect_all();
                        }
                        for i in crate::views::inclusive_range(a, idx) {
                            if let Some(r) = row_for_item_index(&lb_s, i) {
                                lb_s.select_row(Some(&r));
                            }
                        }
                        anchor_s.set(Some(a));
                        row.grab_focus();
                        return;
                    }
                }
                anchor_s.set(Some(idx));
            });
            list_box.add_controller(shift_click);
        }

        // Capa de rectángulo elástico (marquee) para selección múltiple arrastrando el cursor
        let marquee_rect: Rc<Cell<Option<(f64, f64, f64, f64)>>> = Rc::new(Cell::new(None));
        let marquee_layer = DrawingArea::new();
        marquee_layer.set_can_target(false);
        marquee_layer.set_hexpand(true);
        marquee_layer.set_vexpand(true);
        {
            let rect_draw = marquee_rect.clone();
            marquee_layer.set_draw_func(move |_, cr, _w, _h| {
                let Some((x, y, rw, rh)) = rect_draw.get() else {
                    return;
                };
                if rw < 2.0 && rh < 2.0 {
                    return;
                }
                let (ar, ag, ab) = malus_de_common::config::load_accent_color();
                let rad = 3.0f64.min(rw * 0.5).min(rh * 0.5);
                let pi = std::f64::consts::PI;
                cr.new_sub_path();
                cr.arc(x + rw - rad, y + rad, rad, -0.5 * pi, 0.0);
                cr.arc(x + rw - rad, y + rh - rad, rad, 0.0, 0.5 * pi);
                cr.arc(x + rad, y + rh - rad, rad, 0.5 * pi, pi);
                cr.arc(x + rad, y + rad, rad, pi, 1.5 * pi);
                cr.close_path();
                cr.set_source_rgba(ar, ag, ab, 0.16);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(ar, ag, ab, 0.62);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
            });
        }

        {
            let marquee_drag = gtk4::GestureDrag::new();
            marquee_drag.set_button(gdk::BUTTON_PRIMARY);
            marquee_drag.set_propagation_phase(gtk4::PropagationPhase::Capture);

            let drag_start: Rc<Cell<Option<(f64, f64, f64)>>> = Rc::new(Cell::new(None));
            let drag_active: Rc<Cell<bool>> = Rc::new(Cell::new(false));
            let drag_additive: Rc<Cell<bool>> = Rc::new(Cell::new(false));
            let drag_base: Rc<RefCell<std::collections::HashSet<usize>>> =
                Rc::new(RefCell::new(std::collections::HashSet::new()));

            {
                let sc_b = scrolled.clone();
                let lb_b = list_box.clone();
                let start_b = drag_start.clone();
                let active_b = drag_active.clone();
                let add_b = drag_additive.clone();
                let base_b = drag_base.clone();
                marquee_drag.connect_drag_begin(move |g, x, y| {
                    active_b.set(false);
                    if should_defer_to_row_or_scrollbar(&sc_b, x, y) {
                        start_b.set(None);
                        g.set_state(gtk4::EventSequenceState::Denied);
                        return;
                    }
                    let mods = g.current_event_state();
                    let additive = crate::views::is_multi_select_modifier(mods);
                    add_b.set(additive);
                    let mut base = std::collections::HashSet::new();
                    if additive {
                        for r in lb_b.selected_rows() {
                            if let Some(i) = row_item_index(&r) {
                                base.insert(i);
                            }
                        }
                    }
                    *base_b.borrow_mut() = base;
                    let vscroll = sc_b.vadjustment().value();
                    start_b.set(Some((x, y, vscroll)));
                });
            }
            {
                let sc_u = scrolled.clone();
                let lb_u = list_box.clone();
                let start_u = drag_start.clone();
                let active_u = drag_active.clone();
                let add_u = drag_additive.clone();
                let base_u = drag_base.clone();
                let rect_u = marquee_rect.clone();
                let layer_u = marquee_layer.clone();
                let anchor_u = selection_anchor.clone();
                marquee_drag.connect_drag_update(move |g, dx, dy| {
                    let Some((sx, sy, start_vscroll)) = start_u.get() else {
                        return;
                    };
                    if !active_u.get() {
                        if dx.hypot(dy) < 4.0 {
                            return;
                        }
                        active_u.set(true);
                        g.set_state(gtk4::EventSequenceState::Claimed);
                    }

                    // Auto-scroll suave si el cursor se acerca al borde superior o inferior
                    let vadj = sc_u.vadjustment();
                    let cur_x = sx + dx;
                    let cur_y = sy + dy;
                    let view_h = sc_u.height() as f64;
                    if cur_y < 22.0 && vadj.value() > vadj.lower() {
                        vadj.set_value((vadj.value() - 10.0).max(vadj.lower()));
                    } else if cur_y > view_h - 22.0 {
                        let max_v = (vadj.upper() - vadj.page_size()).max(vadj.lower());
                        if vadj.value() < max_v {
                            vadj.set_value((vadj.value() + 10.0).min(max_v));
                        }
                    }

                    // Ajustar el origen vertical por si hubo auto-scroll durante el arrastre
                    let sy_adj = sy - (vadj.value() - start_vscroll);
                    let x1 = sx.min(cur_x);
                    let y1 = sy_adj.min(cur_y);
                    let x2 = sx.max(cur_x);
                    let y2 = sy_adj.max(cur_y);
                    rect_u.set(Some((x1, y1, (x2 - x1).max(1.0), (y2 - y1).max(1.0))));
                    layer_u.queue_draw();

                    let additive = add_u.get();
                    let base = base_u.borrow();
                    let mut first_hit: Option<usize> = None;
                    let mut child = lb_u.first_child();
                    while let Some(w) = child {
                        if let Ok(row) = w.clone().downcast::<ListBoxRow>() {
                            if row.is_visible() {
                                if let Some(idx) = row_item_index(&row) {
                                    let hit = row
                                        .compute_bounds(&sc_u)
                                        .map(|b| {
                                            let rtop = b.y() as f64;
                                            let rbot = (b.y() + b.height()) as f64;
                                            rbot >= y1 && rtop <= y2
                                        })
                                        .unwrap_or(false);
                                    let want_sel = if additive {
                                        base.contains(&idx) ^ hit
                                    } else {
                                        hit
                                    };
                                    if want_sel {
                                        if first_hit.is_none() {
                                            first_hit = Some(idx);
                                        }
                                        if !row.is_selected() {
                                            lb_u.select_row(Some(&row));
                                        }
                                    } else if row.is_selected() {
                                        lb_u.unselect_row(&row);
                                    }
                                }
                            }
                        }
                        child = w.next_sibling();
                    }
                    if let Some(first) = first_hit {
                        anchor_u.set(Some(first));
                    }
                });
            }
            {
                let start_e = drag_start.clone();
                let active_e = drag_active.clone();
                let rect_e = marquee_rect.clone();
                let layer_e = marquee_layer.clone();
                marquee_drag.connect_drag_end(move |_, _, _| {
                    start_e.set(None);
                    active_e.set(false);
                    rect_e.set(None);
                    layer_e.queue_draw();
                });
            }
            scrolled.add_controller(marquee_drag);
        }

        let body = Overlay::new();
        body.set_vexpand(true);
        body.set_child(Some(&zebra_bg));
        body.add_overlay(&scrolled);
        body.add_overlay(&marquee_layer);
        let frosted_list = malus_de_ui::frosted_header::FrostedHeaderOverlay::new(
            &body,
            &header_scroll,
            20.0,
            4.0,
            malus_de_ui::frosted_header::FrostedHeaderKind::Content,
        );
        frosted_list.set_uniform(true);
        {
            let lb_sync = list_box.clone();
            let zebra_sync = zebra_bg.clone();
            frosted_list.connect_header_height_changed(move |hh| {
                if hh > 0 && lb_sync.margin_top() != hh {
                    lb_sync.set_margin_top(hh);
                    zebra_sync.queue_draw();
                }
            });
        }
        container.append(&frosted_list);

        Self {
            container,
            header_scroll,
            header,
            scrolled,
            list_box,
            zebra_bg,
            items,
            root_items,
            root_groups,
            groups,
            item_depths,
            expanded_dirs,
            expanded_children_cache,
            current_folder,
            pending_select_name,
            icon_size,
            sidebar_inset,
            col_widths,
            options,
            sort_state,
            populate,
            on_navigate,
            on_selection_changed,
        }
    }

    pub fn set_current_folder(&self, folder: Option<&Path>) {
        let next = folder.map(Path::to_path_buf);
        if *self.current_folder.borrow() != next {
            *self.current_folder.borrow_mut() = next;
            self.expanded_dirs.borrow_mut().clear();
            self.expanded_children_cache.borrow_mut().clear();
        }
    }

    pub fn set_top_inset(&self, inset: i32) {
        let next = inset.max(0);
        self.header_scroll.set_margin_top(next);
    }

    pub fn set_bottom_inset(&self, inset: i32) {
        self.list_box.set_margin_bottom(inset.max(0));
    }

    pub fn set_sidebar_inset(&self, inset: i32) {
        let next = inset.max(0);
        if self.sidebar_inset.replace(next) == next {
            return;
        }
        self.header.set_margin_start(next);
        self.list_box.set_margin_start(next);
        self.zebra_bg.queue_draw();
    }

    #[allow(dead_code)]
    pub fn set_icon_size(&self, size: i32) {
        let clamped = size.clamp(
            BranchesConfig::MIN_LIST_ICON_SIZE as i32,
            BranchesConfig::MAX_LIST_ICON_SIZE as i32,
        );
        self.icon_size.set(clamped);
    }

    pub fn set_view_options(&self, cfg: &BranchesConfig) {
        crate::views::apply_text_size_css_class(&self.container, cfg.list_text_size);
        let new_icon_size = cfg.clamped_list_icon_size();
        let prev_icon_size = self.icon_size.replace(new_icon_size);
        let new_opts = ListViewOptions::from_config(cfg);
        let prev_opts = self.options.replace(new_opts);

        if prev_opts.col_visible != new_opts.col_visible {
            apply_column_layout(
                &self.header,
                &self.list_box,
                self.col_widths.get(),
                new_opts.col_visible,
            );
        }

        let needs_rebuild = prev_icon_size != new_icon_size
            || prev_opts.use_relative_dates != new_opts.use_relative_dates
            || prev_opts.calculate_all_sizes != new_opts.calculate_all_sizes
            || prev_opts.show_icon_preview != new_opts.show_icon_preview;
        if needs_rebuild && !self.items.borrow().is_empty() {
            let selected: Vec<PathBuf> =
                crate::views::list_box_selected_items(&self.list_box, &self.items.borrow())
                    .into_iter()
                    .map(|i| i.path)
                    .collect();
            self.populate.reset_and_populate(0);
            for (idx, item) in self.items.borrow().iter().enumerate() {
                if selected.contains(&item.path) {
                    if let Some(row) = row_for_item_index(&self.list_box, idx) {
                        self.list_box.select_row(Some(&row));
                    }
                }
            }
            self.zebra_bg.queue_draw();
        } else if new_opts.calculate_all_sizes && new_opts.col_visible[4] {
            self.populate.schedule_dir_size_calculation();
        }
    }

    pub fn widget(&self) -> &GtkBox {
        &self.container
    }

    pub fn get_selected_item_and_widget(&self) -> Option<(FileItem, gtk4::Widget)> {
        let row = self.list_box.selected_rows().into_iter().next()?;
        let idx = unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }
            .or_else(|| usize::try_from(row.index()).ok())?;
        let item = self.items.borrow().get(idx).cloned()?;
        Some((item, row.upcast()))
    }

    pub fn get_selected_items(&self) -> Vec<FileItem> {
        crate::views::list_box_selected_items(&self.list_box, &self.items.borrow())
    }

    pub fn select_all(&self) {
        self.list_box.select_all();
    }

    pub fn item_names_ordered(&self) -> Vec<String> {
        self.items.borrow().iter().map(|it| it.name.clone()).collect()
    }

    pub fn selected_item_name(&self) -> Option<String> {
        self.get_selected_items().into_iter().next().map(|it| it.name)
    }

    pub fn select_item_by_name(&self, name: &str) -> bool {
        let idx = self.items.borrow().iter().position(|it| it.name == name);
        let Some(idx) = idx else {
            return false;
        };
        self.populate.ensure_materialized_up_to(idx + 20);
        let Some(row) = row_for_item_index(&self.list_box, idx) else {
            return false;
        };
        self.list_box.unselect_all();
        self.list_box.select_row(Some(&row));
        row.grab_focus();
        true
    }

    pub fn queue_select_name(&self, name: &str) {
        *self.pending_select_name.borrow_mut() = Some(name.to_string());
    }

    pub fn clear_sort_state(&self) {
        self.sort_state.set(None);
        update_header_titles(&self.header, None);
    }

    pub fn set_items_grouped(&self, items: &[FileItem], groups: Option<&[String]>) {
        let mut sorted = items.to_vec();
        let active_groups: Option<Vec<String>> = groups.map(|g| g.to_vec());
        if self.sort_state.get().is_some() {
            sort_items_preserving_groups(&mut sorted, active_groups.as_deref(), self.sort_state.get());
        }
        *self.root_items.borrow_mut() = sorted;
        *self.root_groups.borrow_mut() = active_groups;
        let (flat_items, flat_depths, flat_groups) = flatten_list_tree(
            &self.root_items.borrow(),
            self.root_groups.borrow().as_deref(),
            &self.expanded_dirs.borrow(),
            &self.expanded_children_cache.borrow(),
            self.sort_state.get(),
        );
        *self.items.borrow_mut() = flat_items;
        *self.item_depths.borrow_mut() = flat_depths;
        *self.groups.borrow_mut() = flat_groups;
        let pending_target = self.pending_select_name.borrow_mut().take();
        let pending_idx = pending_target.as_deref().and_then(|target_name| {
            self.items
                .borrow()
                .iter()
                .position(|it| it.name == target_name)
        });
        self.populate
            .reset_and_populate(pending_idx.map(|i| i + 16).unwrap_or(0));

        if let Some(idx) = pending_idx {
            if let Some(row) = row_for_item_index(&self.list_box, idx) {
                self.list_box.select_row(Some(&row));
                row.grab_focus();
            }
        }
        self.zebra_bg.queue_draw();
    }

    /// Sincroniza cambios provenientes del monitor del sistema de archivos preservando
    /// la selección activa y la posición de desplazamiento vertical.
    pub fn sync_items_incremental(&self, items: &[FileItem], groups: Option<&[String]>) {
        let mut sorted = items.to_vec();
        let active_groups: Option<Vec<String>> = groups.map(|g| g.to_vec());
        if self.sort_state.get().is_some() {
            sort_items_preserving_groups(&mut sorted, active_groups.as_deref(), self.sort_state.get());
        }

        // Ruta rápida sin recrear filas: si las rutas y grupos coinciden exactamente y no hay subcarpetas expandidas,
        // actualizar solo las celdas de metadatos (fecha, tamaño, clase y miniatura) in-place.
        let same_structure = self.expanded_dirs.borrow().is_empty() && {
            let prev_items = self.items.borrow();
            let prev_groups = self.groups.borrow();
            rows_match_in_place(&prev_items, &sorted, prev_groups.as_deref(), active_groups.as_deref())
        };
        if same_structure {
            let icon_size = self.icon_size.get();
            let prev_items = self.items.borrow().clone();
            *self.root_items.borrow_mut() = sorted.clone();
            *self.items.borrow_mut() = sorted.clone();
            let mut child = self.list_box.first_child();
            while let Some(widget) = child {
                if let Some(row) = widget.downcast_ref::<ListBoxRow>() {
                    if let Some(idx) =
                        unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }
                    {
                        if let (Some(old_it), Some(new_it)) = (prev_items.get(idx), sorted.get(idx))
                        {
                            if old_it.modified != new_it.modified
                                || old_it.size != new_it.size
                                || old_it.modified_str != new_it.modified_str
                                || old_it.size_str != new_it.size_str
                                || old_it.kind_str != new_it.kind_str
                            {
                                update_list_row_metadata(row, new_it, icon_size, self.options.get());
                            }
                        }
                    }
                }
                child = widget.next_sibling();
            }
            return;
        }

        // Cambio estructural (archivo creado/eliminado/reordenado): preservar selección,
        // foco y posición vertical del scroll antes de reconstruir las filas.
        let selected_paths: std::collections::HashSet<PathBuf> = self
            .get_selected_items()
            .into_iter()
            .map(|it| it.path)
            .collect();
        let focused_path: Option<PathBuf> = self
            .list_box
            .focus_child()
            .and_then(|w| w.downcast::<ListBoxRow>().ok())
            .and_then(|row| {
                let idx = unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }?;
                self.items.borrow().get(idx).map(|it| it.path.clone())
            });
        let saved_scroll_y = self.scrolled.vadjustment().value();

        *self.root_items.borrow_mut() = sorted;
        *self.root_groups.borrow_mut() = active_groups;
        let (flat_items, flat_depths, flat_groups) = flatten_list_tree(
            &self.root_items.borrow(),
            self.root_groups.borrow().as_deref(),
            &self.expanded_dirs.borrow(),
            &self.expanded_children_cache.borrow(),
            self.sort_state.get(),
        );
        *self.items.borrow_mut() = flat_items;
        *self.item_depths.borrow_mut() = flat_depths;
        *self.groups.borrow_mut() = flat_groups;
        let prev_mat = self.populate.materialized_count.get();
        let pending_name = self.pending_select_name.borrow_mut().take();
        let pending_idx = pending_name.as_deref().and_then(|target_name| {
            self.items
                .borrow()
                .iter()
                .position(|it| it.name == target_name)
        });
        let min_mat = prev_mat.max(pending_idx.map(|i| i + 16).unwrap_or(0));
        self.populate.reset_and_populate(min_mat);

        if let Some(idx) = pending_idx {
            if let Some(row) = row_for_item_index(&self.list_box, idx) {
                self.list_box.select_row(Some(&row));
                row.grab_focus();
            }
        } else if !selected_paths.is_empty() {
            let items_ref = self.items.borrow();
            let limit = self.populate.materialized_count.get().min(items_ref.len());
            for (idx, item) in items_ref.iter().enumerate().take(limit) {
                if selected_paths.contains(&item.path) {
                    if let Some(row) = row_for_item_index(&self.list_box, idx) {
                        self.list_box.select_row(Some(&row));
                        if focused_path.as_ref() == Some(&item.path) {
                            row.grab_focus();
                        }
                    }
                }
            }
        }

        // Restaurar el desplazamiento vertical tras el nuevo layout del ListBox
        let scrolled_c = self.scrolled.clone();
        let zebra_c = self.zebra_bg.clone();
        glib::idle_add_local_once(move || {
            let vadj = scrolled_c.vadjustment();
            let max_y = (vadj.upper() - vadj.page_size()).max(vadj.lower());
            vadj.set_value(saved_scroll_y.clamp(vadj.lower(), max_y));
            zebra_c.queue_draw();
        });
    }

    pub fn refresh_cut_states(&self) {
        let items = self.items.borrow();
        let mut child = self.list_box.first_child();
        while let Some(widget) = child {
            if let Ok(row) = widget.clone().downcast::<ListBoxRow>() {
                if let Some(idx) = unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }
                {
                    if let Some(item) = items.get(idx) {
                        if let Some(hbox) = row_content_box(&row) {
                            crate::views::sync_cut_css_class(&hbox, &item.path);
                        }
                    }
                }
            }
            child = widget.next_sibling();
        }
    }
}

/// Comprueba si dos listas de ítems y grupos tienen exactamente la misma secuencia de rutas,
/// permitiendo actualizar metadatos in-place sin recrear ninguna fila del `ListBox`.
fn rows_match_in_place(
    prev_items: &[FileItem],
    next_items: &[FileItem],
    prev_groups: Option<&[String]>,
    next_groups: Option<&[String]>,
) -> bool {
    prev_items.len() == next_items.len()
        && prev_groups == next_groups
        && prev_items
            .iter()
            .zip(next_items.iter())
            .all(|(a, b)| a.path == b.path && a.name == b.name && a.is_dir == b.is_dir)
}

/// Actualiza fecha, tamaño, clase y miniatura de una fila existente sin reconstruir el `ListBoxRow`.
fn update_list_row_metadata(
    row: &ListBoxRow,
    item: &FileItem,
    icon_size: i32,
    opts: ListViewOptions,
) {
    let Some(hbox) = row_content_box(row) else {
        return;
    };
    let mut child = hbox.first_child();
    let mut col_idx = 0usize;
    while let Some(w) = child {
        match col_idx {
            0 => {
                if let Some(name_box) = w.downcast_ref::<GtkBox>() {
                    if let Some(img) = name_box
                        .first_child()
                        .and_then(|c| c.downcast::<gtk4::Image>().ok())
                    {
                        if opts.show_icon_preview {
                            crate::views::update_item_image_thumbnail(
                                &img,
                                item,
                                icon_size,
                                Some("branches-row-thumb"),
                            );
                        }
                    }
                }
            }
            1 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    let s = crate::fs_backend::format_timestamp_opt(
                        item.modified,
                        opts.use_relative_dates,
                    );
                    lbl.set_label(&s);
                    lbl.set_tooltip_text(Some(&s));
                }
            }
            2 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    let s = crate::fs_backend::format_timestamp_opt(
                        item.created.or(item.modified),
                        opts.use_relative_dates,
                    );
                    lbl.set_label(&s);
                    lbl.set_tooltip_text(Some(&s));
                }
            }
            3 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    let s = crate::fs_backend::format_timestamp_opt(
                        item.accessed.or(item.modified),
                        opts.use_relative_dates,
                    );
                    lbl.set_label(&s);
                    lbl.set_tooltip_text(Some(&s));
                }
            }
            4 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    let s = crate::fs_backend::format_timestamp_opt(
                        item.added.or(item.modified),
                        opts.use_relative_dates,
                    );
                    lbl.set_label(&s);
                    lbl.set_tooltip_text(Some(&s));
                }
            }
            5 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    lbl.set_label(&item.size_str);
                    lbl.set_tooltip_text(Some(&item.size_str));
                }
            }
            6 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    lbl.set_label(&item.kind_str);
                    lbl.set_tooltip_text(Some(&item.kind_str));
                }
            }
            _ => break,
        }
        child = w.next_sibling();
        col_idx += 1;
    }
}

/// Aplica `widths` y visibilidad `visible` a las columnas 1..=7 de un `GtkBox` de fila o cabecera.
fn apply_layout_to_box(hbox: &GtkBox, widths: [i32; 7], visible: [bool; 7]) {
    let mut child = hbox.first_child();
    let mut idx = 0usize;
    while let Some(w) = child {
        if (1..=7).contains(&idx) {
            let col_i = idx - 1;
            w.set_size_request(widths[col_i], -1);
            w.set_visible(visible[col_i]);
        }
        child = w.next_sibling();
        idx += 1;
    }
}

fn apply_column_layout(
    header: &GtkBox,
    list_box: &ListBox,
    widths: [i32; 7],
    visible: [bool; 7],
) {
    apply_layout_to_box(header, widths, visible);
    let mut child = list_box.first_child();
    while let Some(w) = child {
        if let Some(row) = w.downcast_ref::<ListBoxRow>() {
            if let Some(hbox) = row_content_box(row) {
                apply_layout_to_box(&hbox, widths, visible);
            }
        }
        child = w.next_sibling();
    }
}

/// Crea una celda de texto de ancho fijo, alineada y truncada con `…` en el centro.
fn create_cell_label(text: &str, align_end: bool) -> Label {
    Label::builder()
        .label(text)
        .halign(Align::Fill)
        .xalign(if align_end { 1.0 } else { 0.0 })
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .width_chars(1)
        .max_width_chars(1)
        .tooltip_text(text)
        .css_classes(["branches-list-cell"])
        .build()
}

const HEADER_TITLES: [(&str, SortCol); 8] = [
    ("branches.views.col_name", SortCol::Name),
    ("branches.views.col_date_modified", SortCol::DateModified),
    ("branches.view_options.col_date_created", SortCol::DateCreated),
    ("branches.view_options.col_date_last_opened", SortCol::DateLastOpened),
    ("branches.view_options.col_date_added", SortCol::DateAdded),
    ("branches.views.col_size", SortCol::Size),
    ("branches.views.col_kind", SortCol::Kind),
    ("branches.view_options.col_tags", SortCol::Tags),
];

fn header_label(hbox: &GtkBox, idx: usize) -> Option<Label> {
    let mut child = hbox.first_child();
    for _ in 0..idx {
        child = child?.next_sibling();
    }
    let w = child?;
    if idx == 0 {
        w.downcast::<Label>().ok()
    } else {
        w.downcast::<gtk4::Overlay>()
            .ok()?
            .child()?
            .downcast::<Label>()
            .ok()
    }
}

fn update_header_titles(hbox: &GtkBox, state: Option<(SortCol, bool)>) {
    for (idx, (title_key, col)) in HEADER_TITLES.iter().enumerate() {
        if let Some(label) = header_label(hbox, idx) {
            let arrow = match state {
                Some((c, asc)) if c == *col => {
                    if asc {
                        " ▲"
                    } else {
                        " ▼"
                    }
                }
                _ => "",
            };
            let title = t(title_key);
            label.set_label(&format!("{title}{arrow}"));
        }
    }
}

fn row_item_index(row: &ListBoxRow) -> Option<usize> {
    unsafe { row.data::<usize>("list_item_idx").map(|p| *p.as_ref()) }
}

fn row_stripe_index(row: &ListBoxRow) -> Option<usize> {
    unsafe { row.data::<usize>("list_stripe_idx").map(|p| *p.as_ref()) }
}

/// Solo las filas pares (1-based: 2, 4, 6... -> 0-based: 1, 3, 5...) llevan sombreado zebra.
fn is_even_display_row_shaded(zero_based_stripe_idx: usize) -> bool {
    zero_based_stripe_idx % 2 == 1
}

/// Si `raw_start_y` quedara por encima del borde superior visible (`< 0.0`), avanza
/// en múltiplos exactos de `row_h` manteniendo sincronizada la paridad de franjas.
fn align_empty_zebra_start(raw_start_y: f64, start_idx: usize, row_h: f64) -> (f64, usize) {
    if raw_start_y < 0.0 && row_h > 0.0 {
        let skip = ((-raw_start_y) / row_h).floor() as usize;
        (raw_start_y + skip as f64 * row_h, start_idx + skip)
    } else {
        (raw_start_y, start_idx)
    }
}

fn first_selected_item_index(list_box: &ListBox) -> Option<usize> {
    list_box
        .selected_rows()
        .into_iter()
        .filter_map(|r| row_item_index(&r))
        .min()
}

fn widget_or_ancestor_has_class(widget: &gtk4::Widget, class_name: &str) -> bool {
    let mut cur = Some(widget.clone());
    while let Some(w) = cur {
        if w.has_css_class(class_name) {
            return true;
        }
        cur = w.parent();
    }
    false
}

fn point_on_row_drag_handle(
    row: &ListBoxRow,
    icon: &gtk4::Image,
    label: &Label,
    x: f64,
    y: f64,
) -> bool {
    let in_bounds = |w: &gtk4::Widget| -> bool {
        w.compute_bounds(row)
            .map(|b| {
                let bx = b.x() as f64;
                let by = b.y() as f64;
                let bw = b.width() as f64;
                let bh = b.height() as f64;
                x >= bx - 4.0 && x <= bx + bw + 8.0 && y >= by - 4.0 && y <= by + bh + 4.0
            })
            .unwrap_or(false)
    };
    in_bounds(icon.upcast_ref()) || in_bounds(label.upcast_ref())
}

/// Determina si un arrastre iniciado en `(x, y)` de `scrolled` debe dejarse pasar al
/// Scrollbar, chevron desplegable o al `DragSource` de un archivo (fila ya seleccionada
/// o directamente sobre el icono/nombre del archivo), en lugar de abrir la selección elástica.
fn should_defer_to_row_or_scrollbar(scrolled: &ScrolledWindow, x: f64, y: f64) -> bool {
    let Some(picked) = scrolled.pick(x, y, gtk4::PickFlags::DEFAULT) else {
        return false;
    };
    let mut cur = Some(picked.clone());
    let mut hit_name_or_icon = false;
    let mut hit_row: Option<ListBoxRow> = None;
    while let Some(w) = cur {
        if w.is::<gtk4::Scrollbar>() || w.has_css_class("branches-list-disclosure") {
            return true;
        }
        if w.has_css_class("branches-list-name-label")
            || w.has_css_class("branches-row-thumb")
            || w.is::<gtk4::Image>()
        {
            hit_name_or_icon = true;
        }
        if let Ok(r) = w.clone().downcast::<ListBoxRow>() {
            hit_row = Some(r);
            break;
        }
        if &w == scrolled.upcast_ref::<gtk4::Widget>() {
            break;
        }
        cur = w.parent();
    }
    if let Some(row) = hit_row {
        return row.is_selected() || hit_name_or_icon;
    }
    false
}

fn create_list_header(
    widths: &ColumnWidths,
    options: &Rc<Cell<ListViewOptions>>,
    list_box: &ListBox,
    sort_state: &SortState,
    on_sort: Rc<dyn Fn()>,
) -> GtkBox {
    let hbox = GtkBox::new(Orientation::Horizontal, 0);
    hbox.add_css_class("branches-list-header");

    let col_name = Label::builder()
        .label(t(HEADER_TITLES[0].0))
        .halign(Align::Start)
        .hexpand(true)
        .css_classes(["branches-list-cell"])
        .build();
    hbox.append(&col_name);

    let mut click_targets: Vec<(gtk4::Widget, SortCol)> =
        vec![(col_name.clone().upcast(), SortCol::Name)];

    for i in 0..7 {
        let (title_key, col) = HEADER_TITLES[i + 1];
        let overlay = Overlay::new();
        overlay.set_child(Some(&create_cell_label(t(title_key), col == SortCol::Size)));

        // Asa de redimensionado en el borde izquierdo de la columna
        let handle = GtkBox::new(Orientation::Horizontal, 0);
        handle.set_size_request(8, -1);
        handle.set_halign(Align::Start);
        handle.set_vexpand(true);
        handle.add_css_class("branches-list-col-handle");
        handle.set_cursor_from_name(Some("col-resize"));
        unsafe {
            handle.set_data("col_idx", i);
        }
        overlay.add_overlay(&handle);

        click_targets.push((overlay.clone().upcast(), col));
        hbox.append(&overlay);
    }

    // Un solo gesto de arrastre sobre la cabecera (que no se mueve): los desplazamientos
    // son estables y el contenido no "vibra" al redimensionar.
    {
        let drag = gtk4::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let active: Rc<Cell<Option<usize>>> = Rc::new(Cell::new(None));
        let start_width = Rc::new(Cell::new(0));
        let weak_header = hbox.downgrade();
        {
            let active = active.clone();
            let start_width = start_width.clone();
            let widths = widths.clone();
            let weak_header = weak_header.clone();
            drag.connect_drag_begin(move |g, x, y| {
                let idx = weak_header
                    .upgrade()
                    .and_then(|h| h.pick(x, y, gtk4::PickFlags::DEFAULT))
                    .filter(|w| w.has_css_class("branches-list-col-handle"))
                    .and_then(|w| unsafe { w.data::<usize>("col_idx").map(|p| *p.as_ref()) });
                match idx {
                    Some(i) => {
                        active.set(Some(i));
                        start_width.set(widths.get()[i]);
                        g.set_state(gtk4::EventSequenceState::Claimed);
                    }
                    None => {
                        active.set(None);
                        g.set_state(gtk4::EventSequenceState::Denied);
                    }
                }
            });
        }
        {
            let active = active.clone();
            let widths = widths.clone();
            let options = options.clone();
            let list_box = list_box.clone();
            drag.connect_drag_update(move |_, dx, _| {
                let Some(i) = active.get() else { return };
                let Some(header) = weak_header.upgrade() else {
                    return;
                };
                let new_w = (start_width.get() - dx.round() as i32)
                    .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
                let mut w = widths.get();
                if w[i] != new_w {
                    w[i] = new_w;
                    widths.set(w);
                    apply_column_layout(&header, &list_box, w, options.get().col_visible);
                }
            });
        }
        drag.connect_drag_end(move |_, _, _| active.set(None));
        hbox.add_controller(drag);
    }

    // Clic en el nombre de la columna: ordenar (ascendente → descendente)
    for (widget, col) in click_targets {
        let click = GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        let state = sort_state.clone();
        let weak_header = hbox.downgrade();
        let on_sort = on_sort.clone();
        click.connect_released(move |_, n_press, _, _| {
            if n_press != 1 {
                return;
            }
            let next = match state.get() {
                Some((c, asc)) if c == col => (col, !asc),
                _ => (col, true),
            };
            state.set(Some(next));
            if let Some(h) = weak_header.upgrade() {
                update_header_titles(&h, Some(next));
            }
            on_sort();
        });
        widget.add_controller(click);
    }

    // Clic derecho en la cabecera: mostrar/ocultar columnas de la Vista como lista al instante
    {
        let right_click = GestureClick::new();
        right_click.set_button(gdk::BUTTON_SECONDARY);
        let weak_header = hbox.downgrade();
        let widths_c = widths.clone();
        let options_c = options.clone();
        let list_box_c = list_box.clone();
        right_click.connect_pressed(move |g, _n, x, y| {
            let Some(header) = weak_header.upgrade() else {
                return;
            };
            g.set_state(gtk4::EventSequenceState::Claimed);
            let pop = gtk4::Popover::builder()
                .autohide(true)
                .css_classes(["malus-popover-menu"])
                .build();
            pop.set_parent(&header);
            let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
            pop.set_pointing_to(Some(&rect));
            pop.connect_closed(|p| p.unparent());

            let menu_box = GtkBox::new(Orientation::Vertical, 2);
            let col_specs: [(usize, &str, fn(&mut BranchesConfig, bool)); 7] = [
                (0, "branches.view_options.col_date_modified", |c, v| c.list_col_date_modified = v),
                (1, "branches.view_options.col_date_created", |c, v| c.list_col_date_created = v),
                (2, "branches.view_options.col_date_last_opened", |c, v| c.list_col_date_last_opened = v),
                (3, "branches.view_options.col_date_added", |c, v| c.list_col_date_added = v),
                (4, "branches.view_options.col_size", |c, v| c.list_col_size = v),
                (5, "branches.view_options.col_kind", |c, v| c.list_col_kind = v),
                (6, "branches.view_options.col_tags", |c, v| c.list_col_tags = v),
            ];
            let curr_vis = options_c.get().col_visible;
            for (idx, key, setter) in col_specs {
                let checked = curr_vis[idx];
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let chk = Label::builder()
                    .label(if checked { "✓" } else { "" })
                    .width_request(14)
                    .xalign(0.5)
                    .build();
                let lbl = Label::builder()
                    .label(t(key))
                    .halign(Align::Start)
                    .hexpand(true)
                    .build();
                row.append(&chk);
                row.append(&lbl);
                let btn = gtk4::Button::builder()
                    .has_frame(false)
                    .child(&row)
                    .build();
                let pop_c = pop.downgrade();
                let h_c = header.downgrade();
                let lb_c = list_box_c.clone();
                let w_c = widths_c.clone();
                let o_c = options_c.clone();
                btn.connect_clicked(move |_| {
                    if let Some(p) = pop_c.upgrade() {
                        p.popdown();
                    }
                    let mut cfg = BranchesConfig::load();
                    setter(&mut cfg, !checked);
                    let _ = cfg.save();
                    let next_opts = ListViewOptions::from_config(&cfg);
                    o_c.set(next_opts);
                    if let Some(h) = h_c.upgrade() {
                        apply_column_layout(&h, &lb_c, w_c.get(), next_opts.col_visible);
                    }
                });
                menu_box.append(&btn);
            }
            malus_de_ui::popover::set_content(&pop, &menu_box);
            pop.popup();
        });
        hbox.add_controller(right_click);
    }

    apply_layout_to_box(&hbox, widths.get(), options.get().col_visible);
    hbox
}

fn flatten_list_tree(
    roots: &[FileItem],
    root_groups: Option<&[String]>,
    expanded: &std::collections::HashSet<PathBuf>,
    cache: &std::collections::HashMap<PathBuf, Vec<FileItem>>,
    sort_state: Option<(SortCol, bool)>,
) -> (Vec<FileItem>, Vec<u8>, Option<Vec<String>>) {
    let mut out_items = Vec::with_capacity(roots.len());
    let mut out_depths = Vec::with_capacity(roots.len());
    let mut out_groups = root_groups.map(|_| Vec::with_capacity(roots.len()));
    let mut visited = std::collections::HashSet::<PathBuf>::new();

    #[allow(clippy::too_many_arguments)]
    fn push_children(
        dir_path: &Path,
        depth: u8,
        parent_group: Option<&str>,
        expanded: &std::collections::HashSet<PathBuf>,
        cache: &std::collections::HashMap<PathBuf, Vec<FileItem>>,
        sort_state: Option<(SortCol, bool)>,
        visited: &mut std::collections::HashSet<PathBuf>,
        out_items: &mut Vec<FileItem>,
        out_depths: &mut Vec<u8>,
        out_groups: &mut Option<Vec<String>>,
    ) {
        if depth > 8 || !visited.insert(dir_path.to_path_buf()) {
            return;
        }
        if let Some(raw_children) = cache.get(dir_path) {
            let mut children = raw_children.clone();
            if sort_state.is_some() {
                sort_items_preserving_groups(&mut children, None, sort_state);
            }
            for child in children {
                let child_path = child.path.clone();
                let child_is_dir = child.is_dir;
                out_items.push(child);
                out_depths.push(depth);
                if let (Some(gvec), Some(g)) = (out_groups.as_mut(), parent_group) {
                    gvec.push(g.to_string());
                }
                if child_is_dir && expanded.contains(&child_path) {
                    push_children(
                        &child_path,
                        depth + 1,
                        parent_group,
                        expanded,
                        cache,
                        sort_state,
                        visited,
                        out_items,
                        out_depths,
                        out_groups,
                    );
                }
            }
        }
        visited.remove(dir_path);
    }

    for (idx, item) in roots.iter().enumerate() {
        let grp = root_groups.and_then(|g| g.get(idx)).map(|s| s.as_str());
        let p = item.path.clone();
        let is_dir = item.is_dir;
        out_items.push(item.clone());
        out_depths.push(0);
        if let (Some(gvec), Some(g)) = (out_groups.as_mut(), grp) {
            gvec.push(g.to_string());
        }
        if is_dir && expanded.contains(&p) {
            push_children(
                &p,
                1,
                grp,
                expanded,
                cache,
                sort_state,
                &mut visited,
                &mut out_items,
                &mut out_depths,
                &mut out_groups,
            );
        }
    }

    (out_items, out_depths, out_groups)
}

fn create_disclosure_chevron(expanded: bool, dir_path: PathBuf, on_toggle: Rc<dyn Fn(PathBuf)>) -> DrawingArea {
    let initial_angle = if expanded {
        0.0
    } else {
        -std::f64::consts::FRAC_PI_2
    };
    let angle = Rc::new(Cell::new(initial_angle));
    let anim_gen = Rc::new(Cell::new(0u64));
    let area = DrawingArea::builder()
        .content_width(14)
        .content_height(14)
        .valign(Align::Center)
        .halign(Align::Center)
        .css_classes(["branches-list-disclosure"])
        .build();
    unsafe {
        area.set_data("chevron_angle", angle.clone());
        area.set_data("chevron_anim_gen", anim_gen);
    }
    area.set_draw_func(move |da, cr, w, h| {
        let col = da.color();
        let _ = cr.save();
        cr.translate(w as f64 * 0.5, h as f64 * 0.5);
        cr.rotate(angle.get());
        cr.set_source_rgba(
            col.red() as f64,
            col.green() as f64,
            col.blue() as f64,
            0.65 * col.alpha() as f64,
        );
        cr.set_line_width(1.3);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        cr.move_to(-3.0, -1.5);
        cr.line_to(0.0, 1.7);
        cr.line_to(3.0, -1.5);
        let _ = cr.stroke();
        let _ = cr.restore();
    });
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(move |g, _n, _x, _y| {
        g.set_state(gtk4::EventSequenceState::Claimed);
        on_toggle(dir_path.clone());
    });
    area.add_controller(click);
    area
}

#[allow(clippy::too_many_arguments)]
fn create_list_row(
    item: &FileItem,
    items_ref: Rc<RefCell<Vec<FileItem>>>,
    icon_size: i32,
    widths: [i32; 7],
    opts: ListViewOptions,
    dir_sizes: &std::collections::HashMap<PathBuf, u64>,
    tags_map: &std::collections::HashMap<PathBuf, Vec<(String, String)>>,
    on_navigate: NavigateCallback,
    depth: u8,
    is_expanded: bool,
    on_toggle_expand: Option<Rc<dyn Fn(PathBuf)>>,
) -> (ListBoxRow, gtk4::Image) {
    let hbox = GtkBox::new(Orientation::Horizontal, 0);
    hbox.add_css_class("branches-list-row-content");
    hbox.set_margin_start(LIST_ROW_INSET_X as i32);
    hbox.set_margin_end(LIST_ROW_INSET_X as i32);
    if item.is_hidden {
        hbox.add_css_class("branches-hidden-item");
    }
    if crate::operations::is_path_cut(&item.path) {
        hbox.add_css_class("branches-cut-item");
    }

    // Columna 0: Sangría de árbol + Chevron desplegable + Icono + Nombre
    let name_box = GtkBox::new(Orientation::Horizontal, 6);
    name_box.set_hexpand(true);
    name_box.set_halign(Align::Fill);
    name_box.set_margin_start(depth as i32 * 18);
    name_box.add_css_class("branches-list-cell");

    if item.is_dir {
        if let Some(toggle_cb) = on_toggle_expand {
            let disc = create_disclosure_chevron(is_expanded, item.path.clone(), toggle_cb);
            name_box.append(&disc);
        }
    } else {
        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_size_request(14, 14);
        name_box.append(&spacer);
    }

    let icon = if opts.show_icon_preview {
        crate::views::create_item_image_lazy(item, icon_size, Some("branches-row-thumb"))
    } else {
        let img = gtk4::Image::from_gicon(&item.gicon);
        img.set_pixel_size(icon_size);
        img
    };
    icon.set_size_request(icon_size, icon_size);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    name_box.append(&icon);

    let display_name = crate::operations::display_item_name(
        &item.name,
        item.is_dir,
        crate::views::show_all_filename_extensions_enabled(),
    );
    let label_name = Label::builder()
        .label(&display_name)
        .halign(Align::Start)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .css_classes(["branches-list-name-label"])
        .build();
    name_box.append(&label_name);
    if let Some(tag_dots) = crate::views::create_item_tag_dots(&item.path, tags_map) {
        name_box.append(&tag_dots);
    }

    // Columnas 1..7: fechas (mod, creación, última apertura, agregado), tamaño, clase y etiquetas
    let date_mod = crate::fs_backend::format_timestamp_opt(item.modified, opts.use_relative_dates);
    let date_cre = crate::fs_backend::format_timestamp_opt(
        item.created.or(item.modified),
        opts.use_relative_dates,
    );
    let date_acc = crate::fs_backend::format_timestamp_opt(
        item.accessed.or(item.modified),
        opts.use_relative_dates,
    );
    let date_add = crate::fs_backend::format_timestamp_opt(
        item.added.or(item.modified),
        opts.use_relative_dates,
    );
    let size_text = if item.is_dir && opts.calculate_all_sizes {
        dir_sizes
            .get(&item.path)
            .map(|b| crate::fs_backend::format_size(*b))
            .unwrap_or_else(|| item.size_str.clone())
    } else {
        item.size_str.clone()
    };
    let tags_text = tags_map
        .get(&item.path)
        .map(|tags| {
            let lang = malus_de_common::i18n::current_language();
            tags.iter()
                .map(|(id, _)| {
                    crate::db::tag_definition(id)
                        .map(|d| d.label_for(lang).to_string())
                        .unwrap_or_else(|| id.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();

    let label_mod = create_cell_label(&date_mod, false);
    label_mod.add_css_class("branches-list-meta-cell");
    let label_cre = create_cell_label(&date_cre, false);
    label_cre.add_css_class("branches-list-meta-cell");
    let label_acc = create_cell_label(&date_acc, false);
    label_acc.add_css_class("branches-list-meta-cell");
    let label_add = create_cell_label(&date_add, false);
    label_add.add_css_class("branches-list-meta-cell");
    let label_size = create_cell_label(&size_text, true);
    label_size.add_css_class("branches-list-meta-cell");
    let label_kind = create_cell_label(&item.kind_str, false);
    label_kind.add_css_class("branches-list-meta-cell");
    let label_tags = create_cell_label(if tags_text.is_empty() { "--" } else { &tags_text }, false);
    label_tags.add_css_class("branches-list-meta-cell");

    hbox.append(&name_box);
    hbox.append(&label_mod);
    hbox.append(&label_cre);
    hbox.append(&label_acc);
    hbox.append(&label_add);
    hbox.append(&label_size);
    hbox.append(&label_kind);
    hbox.append(&label_tags);
    apply_layout_to_box(&hbox, widths, opts.col_visible);

    let row = ListBoxRow::builder()
        .css_classes(["branches-list-row"])
        .build();

    // Fondo Cairo squircle (n = 4.2) con esquinas redondeadas solo al inicio y fin de bloques contiguos
    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);

    let row_weak = row.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        let draw_w = width - LIST_ROW_INSET_X * 2.0;
        if draw_w <= 2.0 || height <= 2.0 {
            return;
        }
        let Some(r) = row_weak.upgrade() else {
            return;
        };
        let flags = r.state_flags();
        let selected = flags.contains(gtk4::StateFlags::SELECTED);
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let stripe_idx = row_stripe_index(&r)
            .or_else(|| usize::try_from(r.index()).ok())
            .unwrap_or(0);
        let is_odd_stripe = is_even_display_row_shaded(stripe_idx);
        if !selected && !hovered && !is_odd_stripe {
            return;
        }

        let radius = (height * 0.38).clamp(7.0, 11.0);
        let _ = cr.save();
        if selected {
            let prev_selected = r
                .prev_sibling()
                .and_then(|s| s.downcast::<ListBoxRow>().ok())
                .is_some_and(|prev| prev.is_selectable() && prev.is_selected());
            let next_selected = r
                .next_sibling()
                .and_then(|s| s.downcast::<ListBoxRow>().ok())
                .is_some_and(|next| next.is_selectable() && next.is_selected());
            let (round_top, round_bottom) =
                selection_squircle_corners(prev_selected, next_selected);
            crate::app_window::squircle_path_corners(
                cr,
                LIST_ROW_INSET_X,
                0.0,
                draw_w,
                height,
                radius,
                round_top,
                round_bottom,
            );
            let (red, green, blue) = malus_de_common::config::load_accent_color();
            cr.set_source_rgba(red, green, blue, 0.90);
        } else {
            crate::app_window::squircle_path_corners(
                cr,
                LIST_ROW_INSET_X,
                0.0,
                draw_w,
                height,
                radius,
                true,
                true,
            );
            let fg = r.color();
            let alpha = if hovered { 0.065 } else { 0.035 };
            cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, alpha);
        }
        let _ = cr.fill();
        let _ = cr.restore();
    });

    let bg_state = bg.clone();
    row.connect_state_flags_changed(move |_, _| {
        bg_state.queue_draw();
    });

    let overlay = Overlay::builder().hexpand(true).vexpand(false).build();
    overlay.set_child(Some(&bg));
    overlay.add_overlay(&hbox);
    overlay.set_measure_overlay(&hbox, true);
    let revealer = gtk4::Revealer::builder()
        .transition_type(gtk4::RevealerTransitionType::SlideDown)
        .transition_duration(190)
        .reveal_child(true)
        .child(&overlay)
        .build();
    row.set_child(Some(&revealer));

    // Gestos: Doble clic, segundo clic lento para renombrar (estilo Finder) y Clic derecho
    let gesture = GestureClick::new();
    gesture.set_button(0);
    let path = item.path.clone();
    let is_dir = item.is_dir;
    let on_nav_click = on_navigate.clone();

    let row_for_menu = row.clone();
    let label_for_click = label_name.clone();
    let pending_slow_rename: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));
    let pending_slow_click = pending_slow_rename.clone();
    gesture.connect_pressed(move |g, n_press, x, y| {
        let button = g.current_button();
        if let Some(source_id) = pending_slow_click.take() {
            source_id.remove();
        }

        if button == gdk::BUTTON_PRIMARY {
            let is_single_selected = row_for_menu
                .parent()
                .and_then(|p| p.downcast::<ListBox>().ok())
                .is_some_and(|lb| lb.selected_rows().len() == 1);
            if n_press == 1
                && row_for_menu.is_selected()
                && is_single_selected
                && !crate::views::is_multi_select_modifier(g.current_event_state())
            {
                let clicked_on_name = label_for_click
                    .compute_bounds(&row_for_menu)
                    .map(|b| x <= (b.x() + b.width().max(180.0)) as f64)
                    .unwrap_or(true);
                if clicked_on_name {
                    let row_ren = row_for_menu.clone();
                    let path_ren = path.clone();
                    let on_nav_ren = on_nav_click.clone();
                    let slot = pending_slow_click.clone();
                    let id = glib::timeout_add_local_once(
                        std::time::Duration::from_millis(450),
                        move || {
                            slot.set(None);
                            if !row_ren.is_selected() {
                                return;
                            }
                            let parent_dir = path_ren.parent().map(|p| p.to_path_buf());
                            let on_renamed = parent_dir.map(|dir| {
                                Rc::new(move |_new_path: PathBuf| {
                                    on_nav_ren(dir.clone());
                                }) as crate::views::RenameCallback
                            });
                            crate::views::show_rename_popover(
                                &row_ren, path_ren, is_dir, None, on_renamed,
                            );
                        },
                    );
                    pending_slow_click.set(Some(id));
                }
            } else if n_press >= 2 {
                g.set_state(gtk4::EventSequenceState::Claimed);
                if is_dir {
                    on_nav_click(path.clone());
                } else {
                    let _ = open_file(&path);
                }
            }
        } else if button == gdk::BUTTON_SECONDARY {
            g.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(lb) = row_for_menu
                .parent()
                .and_then(|p| p.downcast::<ListBox>().ok())
            {
                if !row_for_menu.is_selected() {
                    lb.unselect_all();
                    lb.select_row(Some(&row_for_menu));
                }
            }
            show_item_context_menu(
                &row_for_menu,
                &path,
                is_dir,
                Some((x, y)),
                Some(&on_nav_click),
                None,
            );
        }
    });

    row.add_controller(gesture);

    // Arrastrar archivo (Drag & Drop con soporte múltiple estilo macOS Finder)
    // Solo se activa si la fila ya está seleccionada o si el usuario agarra el icono/nombre,
    // dejando libre el espacio en blanco de las columnas para selección elástica por rango.
    let drag_source = gtk4::DragSource::new();
    drag_source.set_actions(gdk::DragAction::MOVE | gdk::DragAction::COPY);
    let path_for_drag = item.path.clone();
    let row_for_drag = row.clone();
    let icon_for_drag = icon.clone();
    let label_for_drag = label_name.clone();
    drag_source.connect_prepare(move |_, x, y| {
        if !row_for_drag.is_selected()
            && !point_on_row_drag_handle(&row_for_drag, &icon_for_drag, &label_for_drag, x, y)
        {
            return None;
        }
        Some(crate::views::prepare_list_row_drag(
            &row_for_drag,
            &path_for_drag,
            &items_ref.borrow(),
        ))
    });

    // Pre-adjuntar el icono para respuesta visual instantánea (sin lapso de cursor vacío)
    let display = gdk::Display::default();
    let icon_paintable = display.map(|d| {
        let theme = gtk4::IconTheme::for_display(&d);
        theme.lookup_by_gicon(
            &item.gicon,
            32,
            1,
            gtk4::TextDirection::Ltr,
            gtk4::IconLookupFlags::empty(),
        )
    });
    if let Some(ref paintable) = icon_paintable {
        drag_source.set_icon(Some(paintable), 16, 16);
    }

    let row_drag_begin = row.clone();
    let icon_paintable_begin = icon_paintable.clone();
    let cancel_slow_drag = pending_slow_rename;
    drag_source.connect_drag_begin(move |source, _| {
        if let Some(source_id) = cancel_slow_drag.take() {
            source_id.remove();
        }
        row_drag_begin.add_css_class("branches-icon-dragging");
        if let Some(ref paintable) = icon_paintable_begin {
            source.set_icon(Some(paintable), 16, 16);
        }
    });

    let row_drag_end = row.clone();
    let path_end = item.path.clone();
    let on_nav_end = on_navigate.clone();
    drag_source.connect_drag_end(move |_, drag, _| {
        row_drag_end.remove_css_class("branches-icon-dragging");
        if let Some(parent) = path_end.parent() {
            let _ = crate::views::refresh_if_moved_out(drag, &path_end, parent, &on_nav_end);
        }
    });
    row.add_controller(drag_source);

    // Si es carpeta, permitir soltar archivos encima con resaltado azul acrílico estilo Finder
    if is_dir {
        let folder_drop = gtk4::DropTarget::new(
            gdk::FileList::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let spring = crate::views::SpringLoadedState::new();
        let row_hover = row.clone();
        let spring_enter = spring.clone();
        let spring_dest = item.path.clone();
        let spring_nav = on_navigate.clone();
        folder_drop.connect_enter(move |_, _, _| {
            row_hover.add_css_class("folder-drop-hover");
            spring_enter.arm(&row_hover, spring_dest.clone(), spring_nav.clone());
            gdk::DragAction::MOVE
        });
        folder_drop.connect_motion(move |_, _, _| gdk::DragAction::MOVE);

        let row_leave = row.clone();
        let spring_leave = spring.clone();
        folder_drop.connect_leave(move |_| {
            row_leave.remove_css_class("folder-drop-hover");
            spring_leave.cancel(&row_leave);
        });

        let row_drop = row.clone();
        let target_dir = item.path.clone();
        let on_nav_reload = on_navigate.clone();
        let spring_drop = spring;
        folder_drop.connect_drop(move |_, value, _, _| {
            row_drop.remove_css_class("folder-drop-hover");
            spring_drop.cancel(&row_drop);
            if let Ok(file_list) = value.get::<gdk::FileList>() {
                let paths: Vec<PathBuf> = file_list.files().iter().filter_map(|f| f.path()).collect();
                if crate::operations::move_between_disks(&row_drop, &paths, &target_dir) {
                    return true;
                }
                let mut moved = false;
                for file in file_list.files() {
                    if let Some(src) = file.path() {
                        if let Some(fname) = src.file_name() {
                            let target = target_dir.join(fname);
                            if target != src {
                                let dest_file = gio::File::for_path(&target);
                                if file
                                    .move_(
                                        &dest_file,
                                        gio::FileCopyFlags::NONE,
                                        gio::Cancellable::NONE,
                                        None,
                                    )
                                    .is_ok()
                                    || std::fs::rename(&src, &target).is_ok()
                                {
                                    moved = true;
                                }
                            }
                        }
                    }
                }
                if moved {
                    if let Some(parent) = target_dir.parent() {
                        on_nav_reload(parent.to_path_buf());
                    }
                    return true;
                }
            }
            false
        });
        row.add_controller(folder_drop);
    }

    (row, icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(name: &str, size: u64) -> FileItem {
        FileItem {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            is_dir: false,
            is_hidden: false,
            is_symlink: false,
            size,
            size_str: format!("{size} B"),
            modified: None,
            accessed: None,
            added: None,
            created: None,
            modified_str: "--".to_string(),
            kind_str: "Archivo".to_string(),
            gicon: gtk4::gio::ThemedIcon::new("text-x-generic").upcast(),
        }
    }

    #[test]
    fn rows_match_in_place_allows_metadata_updates_without_rebuilding_rows() {
        let a = vec![mk_item("a.txt", 10), mk_item("b.txt", 20)];
        let b = vec![mk_item("a.txt", 10), mk_item("b.txt", 999)];
        let c = vec![mk_item("b.txt", 20), mk_item("a.txt", 10)];
        let d = vec![mk_item("a.txt", 10)];

        assert!(rows_match_in_place(&a, &b, None, None));
        assert!(!rows_match_in_place(&a, &c, None, None));
        assert!(!rows_match_in_place(&a, &d, None, None));
        let g1 = vec!["A".to_string(), "B".to_string()];
        let g2 = vec!["A".to_string(), "C".to_string()];
        assert!(rows_match_in_place(&a, &b, Some(&g1), Some(&g1)));
        assert!(!rows_match_in_place(&a, &b, Some(&g1), Some(&g2)));
    }

    #[test]
    fn selection_squircle_corners_matches_contiguous_selection_runs() {
        // Elemento aislado: redondeo squircle en las 4 esquinas
        assert_eq!(selection_squircle_corners(false, false), (true, true));
        // Inicio de selección continua: solo esquinas superiores
        assert_eq!(selection_squircle_corners(false, true), (true, false));
        // Centro de selección continua: sin redondeo para unión limpia
        assert_eq!(selection_squircle_corners(true, true), (false, false));
        // Final de selección continua: solo esquinas inferiores
        assert_eq!(selection_squircle_corners(true, false), (false, true));
    }

    #[test]
    fn column_sort_preserves_group_sections() {
        let mut items = vec![
            mk_item("b_dir", 10),
            mk_item("a_dir", 20),
            mk_item("small.txt", 100),
            mk_item("big.txt", 500),
        ];
        let groups = vec![
            "Carpetas".to_string(),
            "Carpetas".to_string(),
            "Texto".to_string(),
            "Texto".to_string(),
        ];
        sort_items_preserving_groups(&mut items, Some(&groups), Some((SortCol::Size, false)));
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["a_dir", "b_dir", "big.txt", "small.txt"]);
    }

    #[test]
    fn zebra_stripes_shade_only_even_rows_and_preserve_parity_after_header_margin() {
        // 1-based: fila 1 (idx 0) sin sombra, fila 2 (idx 1) con sombra, ..., fila 10 (idx 9) con sombra
        assert!(!is_even_display_row_shaded(0));
        assert!(is_even_display_row_shaded(1));
        assert!(!is_even_display_row_shaded(8)); // fila 9
        assert!(is_even_display_row_shaded(9)); // fila 10
        assert!(!is_even_display_row_shaded(10)); // fila 11

        // Con 10 filas (280 px) + 82 px de cabecera, el fondo vacío empieza en 362 px con idx 10 (fila 11 sin sombra)
        let (y, idx) = align_empty_zebra_start(82.0 + 10.0 * 28.0, 10, 28.0);
        assert_eq!(y, 362.0);
        assert_eq!(idx, 10);
        assert!(!is_even_display_row_shaded(idx));
        assert!(is_even_display_row_shaded(idx + 1));

        // Si el inicio estuviera arriba del viewport, avanza en pasos completos preservando la paridad
        let (y2, idx2) = align_empty_zebra_start(-60.0, 10, 28.0);
        assert_eq!(y2, -4.0);
        assert_eq!(idx2, 12);
    }
}

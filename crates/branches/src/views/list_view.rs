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

/// Anchos (px) de las columnas redimensionables: fecha, tamaño y clase.
type ColumnWidths = Rc<Cell<[i32; 3]>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SortCol {
    Name,
    Date,
    Size,
    Kind,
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
            SortCol::Date => a.modified.cmp(&b.modified).then_with(by_name),
            SortCol::Size => a.size.cmp(&b.size).then_with(by_name),
            SortCol::Kind => a
                .kind_str
                .to_lowercase()
                .cmp(&b.kind_str.to_lowercase())
                .then_with(by_name),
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
    on_navigate: NavigateCallback,
    populate_gen: Rc<Cell<u64>>,
    materialized_count: Rc<Cell<usize>>,
    target_limit: Rc<Cell<usize>>,
    idle_running: Rc<Cell<bool>>,
    last_group_rendered: Rc<RefCell<Option<String>>>,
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
                }
            }
            let (row, img) = create_list_row(
                item,
                self.items.clone(),
                icon_px,
                widths,
                &tags_guard,
                self.on_navigate.clone(),
            );
            unsafe {
                row.set_data("list_item_idx", idx);
            }
            self.list_box.append(&row);
            row_imgs.push((img, idx));
        }
        self.materialized_count.set(end);
    }

    fn request_visible_thumbnails(&self) {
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

const DEFAULT_COLUMN_WIDTHS: [i32; 3] = [170, 90, 150];
const MIN_COLUMN_WIDTH: i32 = 50;
const MAX_COLUMN_WIDTH: i32 = 600;
const LIST_ROW_INSET_X: f64 = 10.0;

/// Determina qué esquinas (superiores, inferiores) llevan curvatura squircle en una fila
/// seleccionada: los extremos de un bloque continuo se redondean y las uniones internas quedan rectas.
fn selection_squircle_corners(prev_selected: bool, next_selected: bool) -> (bool, bool) {
    (!prev_selected, !next_selected)
}

fn row_content_box(row: &ListBoxRow) -> Option<GtkBox> {
    let child = row.child()?;
    if let Some(ov) = child.downcast_ref::<Overlay>() {
        ov.last_child()?.downcast::<GtkBox>().ok()
    } else {
        child.downcast::<GtkBox>().ok()
    }
}

fn row_bg_area(row: &ListBoxRow) -> Option<DrawingArea> {
    let ov = row.child()?.downcast::<Overlay>().ok()?;
    ov.first_child()?.downcast::<DrawingArea>().ok()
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
    header: GtkBox,
    scrolled: ScrolledWindow,
    list_box: ListBox,
    zebra_bg: DrawingArea,
    items: Rc<RefCell<Vec<FileItem>>>,
    groups: Rc<RefCell<Option<Vec<String>>>>,
    current_folder: Rc<RefCell<Option<PathBuf>>>,
    pending_select_name: Rc<RefCell<Option<String>>>,
    icon_size: Rc<Cell<i32>>,
    #[allow(dead_code)]
    col_widths: ColumnWidths,
    sort_state: SortState,
    populate: ListPopulateState,
    #[allow(dead_code)]
    on_navigate: NavigateCallback,
    #[allow(dead_code)]
    on_selection_changed: SelectionCallback,
}

impl ListView {
    pub fn new(on_navigate: NavigateCallback, on_selection_changed: SelectionCallback) -> Self {
        let icon_size = Rc::new(Cell::new(BranchesConfig::load().clamped_list_icon_size()));
        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("branches-list-view");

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
        let groups = Rc::new(RefCell::new(None::<Vec<String>>));
        let pending_select_name = Rc::new(RefCell::new(None::<String>));

        let scrolled = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Automatic)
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
            zebra_bg.set_draw_func(move |area, cr, w, h| {
                let width = w as f64;
                let height = h as f64;
                if width <= LIST_ROW_INSET_X * 2.0 + 4.0 || height <= 2.0 {
                    return;
                }
                let Some(lb) = lb_weak.upgrade() else {
                    return;
                };
                let mut row_count = 0usize;
                let mut total_rows_h = 0.0f64;
                let mut sample_row_h = 0.0f64;
                let mut child = lb.first_child();
                while let Some(w_child) = child {
                    if w_child.is_visible() {
                        let ch = w_child.height() as f64;
                        total_rows_h += ch;
                        if sample_row_h <= 0.0
                            && w_child.has_css_class("branches-list-row")
                            && ch >= 16.0
                        {
                            sample_row_h = ch;
                        }
                        row_count += 1;
                    }
                    child = w_child.next_sibling();
                }
                let row_h = if sample_row_h >= 16.0 {
                    sample_row_h
                } else {
                    28.0
                };
                let start_y = (total_rows_h - vadj.value()).max(0.0);
                if start_y >= height {
                    return;
                }
                let fg = area.color();
                let draw_w = width - LIST_ROW_INSET_X * 2.0;
                let radius = (row_h * 0.38).clamp(7.0, 11.0);
                let mut idx = row_count;
                let mut y = start_y;
                while y < height {
                    if idx % 2 == 1 {
                        let _ = cr.save();
                        crate::app_window::squircle_path_corners(
                            cr,
                            LIST_ROW_INSET_X,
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
            on_navigate: on_navigate.clone(),
            populate_gen: Rc::new(Cell::new(0)),
            materialized_count: Rc::new(Cell::new(0)),
            target_limit: Rc::new(Cell::new(0)),
            idle_running: Rc::new(Cell::new(false)),
            last_group_rendered: Rc::new(RefCell::new(None)),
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

        // Reordenar al pulsar el nombre de una columna
        let on_sort: Rc<dyn Fn()> = {
            let list_box = list_box.clone();
            let zebra_bg = zebra_bg.clone();
            let items = items.clone();
            let groups = groups.clone();
            let state = sort_state.clone();
            let pop_sort = populate.clone();
            Rc::new(move || {
                let selected = crate::views::list_box_selected_items(&list_box, &items.borrow())
                    .into_iter()
                    .map(|i| i.path)
                    .collect::<Vec<_>>();
                {
                    let mut items_mut = items.borrow_mut();
                    let groups_ref = groups.borrow();
                    sort_items_preserving_groups(&mut items_mut, groups_ref.as_deref(), state.get());
                }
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

        // Cabecera de columnas (redimensionable y ordenable)
        let header = create_list_header(&col_widths, &list_box, &sort_state, on_sort);
        container.append(&header);

        let bg_click = GestureClick::new();
        bg_click.set_button(gdk::BUTTON_SECONDARY);
        let scrolled_menu = scrolled.clone();
        bg_click.connect_pressed(move |g, _n, x, y| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            crate::views::show_background_context_menu(&scrolled_menu, x, y);
        });
        scrolled.add_controller(bg_click);

        let body = Overlay::new();
        body.set_vexpand(true);
        body.set_child(Some(&zebra_bg));
        body.add_overlay(&scrolled);
        container.append(&body);

        Self {
            container,
            header,
            scrolled,
            list_box,
            zebra_bg,
            items,
            groups,
            current_folder,
            pending_select_name,
            icon_size,
            col_widths,
            sort_state,
            populate,
            on_navigate,
            on_selection_changed,
        }
    }

    pub fn set_current_folder(&self, folder: Option<&Path>) {
        *self.current_folder.borrow_mut() = folder.map(Path::to_path_buf);
    }

    pub fn set_icon_size(&self, size: i32) {
        let clamped = size.clamp(
            BranchesConfig::MIN_LIST_ICON_SIZE as i32,
            BranchesConfig::MAX_LIST_ICON_SIZE as i32,
        );
        self.icon_size.set(clamped);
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
        *self.items.borrow_mut() = sorted;
        *self.groups.borrow_mut() = active_groups;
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

        // Ruta rápida sin recrear filas: si las rutas y grupos coinciden exactamente,
        // actualizar solo las celdas de metadatos (fecha, tamaño, clase y miniatura) in-place.
        let same_structure = {
            let prev_items = self.items.borrow();
            let prev_groups = self.groups.borrow();
            rows_match_in_place(&prev_items, &sorted, prev_groups.as_deref(), active_groups.as_deref())
        };
        if same_structure {
            let icon_size = self.icon_size.get();
            let prev_items = self.items.borrow().clone();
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
                                update_list_row_metadata(row, new_it, icon_size);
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

        *self.items.borrow_mut() = sorted;
        *self.groups.borrow_mut() = active_groups;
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
fn update_list_row_metadata(row: &ListBoxRow, item: &FileItem, icon_size: i32) {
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
                        crate::views::update_item_image_thumbnail(
                            &img,
                            item,
                            icon_size,
                            Some("branches-row-thumb"),
                        );
                    }
                }
            }
            1 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    lbl.set_label(&item.modified_str);
                    lbl.set_tooltip_text(Some(&item.modified_str));
                }
            }
            2 => {
                if let Some(lbl) = w.downcast_ref::<Label>() {
                    lbl.set_label(&item.size_str);
                    lbl.set_tooltip_text(Some(&item.size_str));
                }
            }
            3 => {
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

/// Aplica `widths` a las columnas 2..4 de un `GtkBox` de fila o cabecera.
fn apply_widths_to_box(hbox: &GtkBox, widths: [i32; 3]) {
    let mut child = hbox.first_child();
    let mut idx = 0usize;
    while let Some(w) = child {
        if (1..=3).contains(&idx) {
            w.set_size_request(widths[idx - 1], -1);
        }
        child = w.next_sibling();
        idx += 1;
    }
}

fn apply_column_widths(header: &GtkBox, list_box: &ListBox, widths: [i32; 3]) {
    apply_widths_to_box(header, widths);
    let mut child = list_box.first_child();
    while let Some(w) = child {
        if let Some(row) = w.downcast_ref::<ListBoxRow>() {
            if let Some(hbox) = row_content_box(row) {
                apply_widths_to_box(&hbox, widths);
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

const HEADER_TITLES: [(&str, SortCol); 4] = [
    ("branches.views.col_name", SortCol::Name),
    ("branches.views.col_date_modified", SortCol::Date),
    ("branches.views.col_size", SortCol::Size),
    ("branches.views.col_kind", SortCol::Kind),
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

fn create_list_header(
    widths: &ColumnWidths,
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

    for i in 0..3 {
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
                    apply_column_widths(&header, &list_box, w);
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

    apply_widths_to_box(&hbox, widths.get());
    hbox
}

fn create_list_row(
    item: &FileItem,
    items_ref: Rc<RefCell<Vec<FileItem>>>,
    icon_size: i32,
    widths: [i32; 3],
    tags_map: &std::collections::HashMap<PathBuf, Vec<(String, String)>>,
    on_navigate: NavigateCallback,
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

    // Columna 1: Icono + Nombre
    let name_box = GtkBox::new(Orientation::Horizontal, 8);
    name_box.set_hexpand(true);
    name_box.set_halign(Align::Fill);
    name_box.add_css_class("branches-list-cell");

    let icon = crate::views::create_item_image_lazy(item, icon_size, Some("branches-row-thumb"));
    icon.set_size_request(icon_size, icon_size);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    name_box.append(&icon);

    let label_name = Label::builder()
        .label(&item.name)
        .halign(Align::Start)
        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
        .css_classes(["branches-list-name-label"])
        .build();
    name_box.append(&label_name);
    if let Some(tag_dots) = crate::views::create_item_tag_dots(&item.path, tags_map) {
        name_box.append(&tag_dots);
    }

    // Columnas 2-4: fecha, tamaño y clase (ancho fijo compartido con la cabecera)
    let label_date = create_cell_label(&item.modified_str, false);
    label_date.add_css_class("branches-list-meta-cell");
    let label_size = create_cell_label(&item.size_str, true);
    label_size.add_css_class("branches-list-meta-cell");
    let label_kind = create_cell_label(&item.kind_str, false);
    label_kind.add_css_class("branches-list-meta-cell");

    hbox.append(&name_box);
    hbox.append(&label_date);
    hbox.append(&label_size);
    hbox.append(&label_kind);
    apply_widths_to_box(&hbox, widths);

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
        let is_odd_stripe = r.index() >= 0 && r.index() % 2 == 1;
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
    row.set_child(Some(&overlay));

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
    let drag_source = gtk4::DragSource::new();
    drag_source.set_actions(gdk::DragAction::MOVE | gdk::DragAction::COPY);
    let path_for_drag = item.path.clone();
    let row_for_drag = row.clone();
    drag_source.connect_prepare(move |_, _x, _y| {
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
        let row_hover = row.clone();
        folder_drop.connect_enter(move |_, _, _| {
            row_hover.add_css_class("folder-drop-hover");
            gdk::DragAction::MOVE
        });
        folder_drop.connect_motion(move |_, _, _| gdk::DragAction::MOVE);

        let row_leave = row.clone();
        folder_drop.connect_leave(move |_| {
            row_leave.remove_css_class("folder-drop-hover");
        });

        let row_drop = row.clone();
        let target_dir = item.path.clone();
        let on_nav_reload = on_navigate.clone();
        folder_drop.connect_drop(move |_, value, _, _| {
            row_drop.remove_css_class("folder-drop-hover");
            if let Ok(file_list) = value.get::<gdk::FileList>() {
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
}

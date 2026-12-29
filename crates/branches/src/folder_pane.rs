use crate::fs_backend::{
    format_directory_error_ui, is_permission_error_message, DirectoryErrorKind, FileItem,
};
use crate::state::AppState;
use crate::views::column_view::ColumnView;
use crate::views::gallery_view::GalleryView;
use crate::views::icon_view::IconView;
use crate::views::list_view::ListView;
use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{Align, Box as GtkBox, Button, GestureClick, Image, Label, Orientation, Stack};
use malus_de_common::i18n::{t, tf};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

pub(crate) const SPLIT_PANE_OUTER_MARGIN: f64 = 6.0;
pub(crate) const SPLIT_PANE_ACTIVE_BORDER_WIDTH: f64 = 2.0;
pub(crate) const SPLIT_PANE_INACTIVE_BORDER_WIDTH: f64 = 1.0;

/// Calcula el radio squircle concéntrico de cada panel dividido restando al radio
/// de esquinas de la ventana el margen exterior de separación (`6 px`).
pub(crate) fn split_pane_squircle_radius_for(window_corner_radius: f64) -> f64 {
    (window_corner_radius - SPLIT_PANE_OUTER_MARGIN).max(0.0)
}

pub(crate) fn current_split_pane_squircle_radius() -> f64 {
    split_pane_squircle_radius_for(
        malus_de_common::config::DisplaysConfig::current_window_corner_radius(),
    )
}

mod split_pane_frame {
    use super::{
        current_split_pane_squircle_radius, SPLIT_PANE_ACTIVE_BORDER_WIDTH,
        SPLIT_PANE_INACTIVE_BORDER_WIDTH,
    };
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::Cell;

    mod imp {
        use super::*;

        pub struct SplitPaneFrame {
            pub split_mode: Cell<bool>,
            pub is_active: Cell<bool>,
        }

        impl Default for SplitPaneFrame {
            fn default() -> Self {
                Self {
                    split_mode: Cell::new(false),
                    is_active: Cell::new(false),
                }
            }
        }

        #[glib::object_subclass]
        impl ObjectSubclass for SplitPaneFrame {
            const NAME: &'static str = "MalusBranchesSplitPaneFrame";
            type Type = super::SplitPaneFrame;
            type ParentType = gtk4::Widget;

            fn class_init(klass: &mut Self::Class) {
                klass.set_layout_manager_type::<gtk4::BinLayout>();
            }
        }

        impl ObjectImpl for SplitPaneFrame {
            fn dispose(&self) {
                while let Some(child) = self.obj().first_child() {
                    child.unparent();
                }
            }
        }

        impl WidgetImpl for SplitPaneFrame {
            fn snapshot(&self, snapshot: &gtk4::Snapshot) {
                let obj = self.obj();
                let w = obj.width() as f32;
                let h = obj.height() as f32;
                if w <= 2.0 || h <= 2.0 {
                    return;
                }

                if !self.split_mode.get() {
                    if let Some(child) = obj.first_child() {
                        obj.snapshot_child(&child, snapshot);
                    }
                    return;
                }

                let bounds = gtk4::graphene::Rect::new(0.0, 0.0, w, h);
                let pane_radius = current_split_pane_squircle_radius();

                // 1. Enmascarar el contenido del panel (cabecera + vista) con squircle continuo (n = 4.2)
                let source_snap = gtk4::Snapshot::new();
                if let Some(child) = obj.first_child() {
                    obj.snapshot_child(&child, &source_snap);
                }

                let mask_snap = gtk4::Snapshot::new();
                {
                    let cr = mask_snap.append_cairo(&bounds);
                    crate::app_window::squircle_path(&cr, w as f64, h as f64, pane_radius);
                    cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
                    let _ = cr.fill();
                }

                if let (Some(source_node), Some(mask_node)) =
                    (source_snap.to_node(), mask_snap.to_node())
                {
                    let masked = gtk4::gsk::MaskNode::new(
                        source_node,
                        mask_node,
                        gtk4::gsk::MaskMode::Alpha,
                    );
                    snapshot.append_node(&masked);
                }

                // 2. Dibujar borde squircle por encima del contenido: color de énfasis en panel activo
                let cr = snapshot.append_cairo(&bounds);
                let (line_width, r, g, b, a) = if self.is_active.get() {
                    let (ar, ag, ab) = malus_de_common::config::load_accent_color();
                    (SPLIT_PANE_ACTIVE_BORDER_WIDTH, ar, ag, ab, 1.0)
                } else {
                    let is_dark = libadwaita::StyleManager::default().is_dark();
                    if is_dark {
                        (SPLIT_PANE_INACTIVE_BORDER_WIDTH, 1.0, 1.0, 1.0, 0.12)
                    } else {
                        (SPLIT_PANE_INACTIVE_BORDER_WIDTH, 0.0, 0.0, 0.0, 0.12)
                    }
                };
                let inset = line_width * 0.5;
                let inner_w = (w as f64 - line_width).max(1.0);
                let inner_h = (h as f64 - line_width).max(1.0);
                let inner_r = (pane_radius - inset).max(0.0);
                crate::app_window::squircle_path_corners(
                    &cr,
                    inset,
                    inset,
                    inner_w,
                    inner_h,
                    inner_r,
                    true,
                    true,
                );
                cr.set_source_rgba(r, g, b, a);
                cr.set_line_width(line_width);
                let _ = cr.stroke();
            }
        }
    }

    glib::wrapper! {
        pub struct SplitPaneFrame(ObjectSubclass<imp::SplitPaneFrame>)
            @extends gtk4::Widget;
    }

    impl SplitPaneFrame {
        pub fn new(child: &impl IsA<gtk4::Widget>, initially_active: bool) -> Self {
            let obj: Self = glib::Object::new();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            obj.set_overflow(gtk4::Overflow::Visible);
            obj.imp().is_active.set(initially_active);
            child.set_parent(&obj);

            let obj_weak = obj.downgrade();
            libadwaita::StyleManager::default().connect_dark_notify(move |_| {
                if let Some(frame) = obj_weak.upgrade() {
                    frame.queue_draw();
                }
            });

            obj
        }

        pub fn set_split_mode(&self, active: bool) {
            self.imp().split_mode.set(active);
            self.queue_draw();
        }

        pub fn set_is_active(&self, active: bool) {
            self.imp().is_active.set(active);
            self.queue_draw();
        }
    }
}

use split_pane_frame::SplitPaneFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneId {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VirtualFolder {
    Recents,
    Applications,
    Tag(String),
    AllTags,
    MalusLink,
}

struct DirectoryErrorView {
    root: GtkBox,
    icon_wrap: GtkBox,
    icon: Image,
    title_label: Label,
    desc_label: Label,
    path_label: Label,
    back_btn: Button,
    info_btn: Button,
    current_path: Rc<RefCell<Option<PathBuf>>>,
}

pub struct FolderPane {
    pub id: PaneId,
    pub state: Rc<RefCell<AppState>>,
    virtual_folder: RefCell<Option<VirtualFolder>>,
    frame: SplitPaneFrame,
    container: GtkBox,
    view_stack: Stack,
    error_view: DirectoryErrorView,
    all_tags_scroll: gtk4::ScrolledWindow,
    all_tags_box: GtkBox,
    malus_link_view: Rc<crate::malus_link_view::MalusLinkView>,
    icon_view: Rc<IconView>,
    list_view: Rc<ListView>,
    pub column_view: Rc<ColumnView>,
    pub gallery_view: Rc<GalleryView>,
    pane_header: GtkBox,
    pane_title: Label,
    items_cache: Rc<RefCell<Vec<FileItem>>>,
    groups_cache: Rc<RefCell<Option<Vec<String>>>>,
    synced_views: Cell<[bool; 4]>,
    folder_is_real: Cell<bool>,
    group_by: Rc<Cell<crate::state::GroupBy>>,
    last_active_group_by: Rc<Cell<crate::state::GroupBy>>,
    kind_filter: Rc<RefCell<Option<String>>>,
    /// Filtro adicional de elementos (tipos aceptados del panel Abrir/Guardar).
    item_filter: RefCell<Option<Rc<dyn Fn(&FileItem) -> bool>>>,
    self_weak_ref: RefCell<Weak<Self>>,
    dir_monitor: RefCell<Option<(PathBuf, gio::FileMonitor)>>,
    pending_sync: Rc<Cell<Option<glib::SourceId>>>,
    search_cancel: RefCell<Option<Arc<AtomicBool>>>,
    search_gen: Rc<Cell<u64>>,
    search_computer_scope: Cell<bool>,
    on_activated: Rc<dyn Fn(PaneId)>,
    on_path_changed: Rc<dyn Fn(PaneId, PathBuf)>,
    on_selection_changed: Rc<dyn Fn(PaneId, usize, usize, PathBuf)>,
    #[allow(dead_code)]
    on_close_split: Option<Rc<dyn Fn()>>,
}

impl FolderPane {
    pub fn new(
        id: PaneId,
        initial_path: PathBuf,
        on_activated: Rc<dyn Fn(PaneId)>,
        on_path_changed: Rc<dyn Fn(PaneId, PathBuf)>,
        on_selection_changed: Rc<dyn Fn(PaneId, usize, usize, PathBuf)>,
        on_close_split: Option<Rc<dyn Fn()>>,
    ) -> Rc<Self> {
        let state = Rc::new(RefCell::new(AppState::new(initial_path.clone())));
        let items_cache = Rc::new(RefCell::new(Vec::new()));

        let container = GtkBox::new(Orientation::Vertical, 0);
        container.add_css_class("branches-folder-pane-inner");

        let frame = SplitPaneFrame::new(&container, id == PaneId::Primary);
        frame.add_css_class("branches-folder-pane");
        match id {
            PaneId::Primary => {
                frame.add_css_class("branches-pane-primary");
                frame.add_css_class("branches-pane-active");
            }
            PaneId::Secondary => {
                frame.add_css_class("branches-pane-secondary");
            }
        }

        // Mini cabecera de panel (se muestra en modo Split View)
        let pane_header = GtkBox::new(Orientation::Horizontal, 6);
        pane_header.add_css_class("branches-pane-header");
        pane_header.set_visible(false); // Oculta por defecto en modo individual

        // Si es el panel secundario, añadir botón de cierre a la izquierda
        // con el mismo diseño y tamaño que el botón de cerrar pestaña
        let close_btn_ref = if let Some(close_cb) = on_close_split.clone() {
            let close_btn = Button::builder()
                .icon_name("window-close-symbolic")
                .tooltip_text(t("branches.toolbar.close_split_tooltip"))
                .valign(Align::Center)
                .has_frame(false)
                .css_classes(["branches-pane-close-btn"])
                .build();
            close_btn.connect_clicked(move |_| {
                close_cb();
            });
            pane_header.append(&close_btn);
            Some(close_btn)
        } else {
            None
        };

        let pane_icon = Image::from_icon_name("folder-symbolic");
        pane_icon.set_pixel_size(14);
        pane_header.append(&pane_icon);

        let pane_title = Label::builder()
            .label(t("branches.views.kind_folder"))
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["branches-pane-title"])
            .build();
        pane_header.append(&pane_title);

        container.append(&pane_header);

        // Vistas de contenido
        let self_weak: Rc<RefCell<Option<Rc<FolderPane>>>> = Rc::new(RefCell::new(None));
        let self_for_nav = self_weak.clone();

        let on_navigate = Rc::new(move |target: PathBuf| {
            if let Some(p) = self_for_nav.borrow().as_ref() {
                p.navigate_to(target);
            }
        });

        let self_for_sel = self_weak.clone();
        let on_selection = Rc::new(move |selected_count: usize| {
            if let Some(p) = self_for_sel.borrow().as_ref() {
                let curr = p.state.borrow().current_path.clone();
                let total = p.items_cache.borrow().len();
                (p.on_selection_changed)(p.id, total, selected_count, curr);
            }
        });

        let icon_view = Rc::new(IconView::new(on_navigate.clone(), on_selection.clone()));
        let list_view = Rc::new(ListView::new(on_navigate.clone(), on_selection.clone()));
        let column_view = Rc::new(ColumnView::new(on_navigate.clone(), on_selection.clone()));
        let gallery_view = GalleryView::new(on_navigate.clone(), on_selection.clone());

        let view_stack = Stack::builder()
            .vexpand(true)
            .hexpand(true)
            .css_classes(["branches-view-stack", "branches-content-area"])
            .build();

        view_stack.add_named(icon_view.widget(), Some("icons"));
        view_stack.add_named(list_view.widget(), Some("list"));
        view_stack.add_named(column_view.widget(), Some("columns"));
        view_stack.add_named(gallery_view.widget(), Some("gallery"));

        container.append(&view_stack);

        // Vista visual de error (permisos denegados EACCES, carpeta inexistente, fallo de E/S)
        let error_root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .halign(Align::Fill)
            .valign(Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .css_classes(["branches-error-view", "branches-content-area"])
            .build();

        let error_card = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["branches-error-card"])
            .build();

        let error_icon_wrap = GtkBox::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .width_request(56)
            .height_request(56)
            .css_classes(["branches-error-icon-wrap"])
            .build();
        let error_icon = Image::from_icon_name("system-lock-screen-symbolic");
        error_icon.set_pixel_size(28);
        error_icon.set_halign(Align::Center);
        error_icon.set_valign(Align::Center);
        error_icon.set_hexpand(true);
        error_icon.set_vexpand(true);
        error_icon.add_css_class("branches-error-icon");
        error_icon_wrap.append(&error_icon);
        error_card.append(&error_icon_wrap);

        let error_title_label = Label::builder()
            .halign(Align::Center)
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .max_width_chars(46)
            .css_classes(["branches-error-title"])
            .build();
        error_card.append(&error_title_label);

        let error_desc_label = Label::builder()
            .halign(Align::Center)
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .max_width_chars(52)
            .css_classes(["branches-error-desc"])
            .build();
        error_card.append(&error_desc_label);

        let error_path_label = Label::builder()
            .halign(Align::Center)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(56)
            .selectable(true)
            .css_classes(["branches-error-path"])
            .build();
        error_card.append(&error_path_label);

        let error_actions = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Center)
            .margin_top(6)
            .css_classes(["branches-error-actions"])
            .build();

        let error_back_btn = Button::builder()
            .label(t("branches.errors.action_go_back"))
            .css_classes(["branches-error-btn", "branches-error-btn-primary"])
            .build();
        let error_retry_btn = Button::builder()
            .label(t("branches.errors.action_retry"))
            .css_classes(["branches-error-btn"])
            .build();
        let error_info_btn = Button::builder()
            .label(t("branches.errors.action_get_info"))
            .css_classes(["branches-error-btn"])
            .build();

        error_actions.append(&error_back_btn);
        error_actions.append(&error_retry_btn);
        error_actions.append(&error_info_btn);
        error_card.append(&error_actions);
        error_root.append(&error_card);
        container.append(&error_root);

        // Vista dedicada «Todas las etiquetas» (estilo macOS Finder)
        let all_tags_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(20)
            .margin_end(20)
            .hexpand(true)
            .build();
        let all_tags_scroll = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .visible(false)
            .child(&all_tags_box)
            .css_classes(["branches-all-tags-view"])
            .build();
        container.append(&all_tags_scroll);

        // Vista integrada PollenDrop (estilo AirDrop de macOS Finder)
        let malus_link_view = crate::malus_link_view::MalusLinkView::new();
        container.append(malus_link_view.widget());

        let error_current_path: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
        {
            let self_for_back = self_weak.clone();
            let err_path_ref = error_current_path.clone();
            error_back_btn.connect_clicked(move |_| {
                if let Some(pane) = self_for_back.borrow().as_ref() {
                    if !pane.go_back() {
                        if let Some(parent) = err_path_ref
                            .borrow()
                            .as_ref()
                            .and_then(|p| p.parent())
                            .map(Path::to_path_buf)
                        {
                            pane.navigate_to(parent);
                        }
                    }
                }
            });
        }
        {
            let self_for_retry = self_weak.clone();
            error_retry_btn.connect_clicked(move |_| {
                if let Some(pane) = self_for_retry.borrow().as_ref() {
                    pane.reload();
                }
            });
        }
        {
            let container_for_info = container.clone();
            let err_path_ref = error_current_path.clone();
            error_info_btn.connect_clicked(move |_| {
                if let Some(path) = err_path_ref.borrow().as_ref() {
                    let path_str = path.to_string_lossy().to_string();
                    let _ = container_for_info
                        .activate_action("win.get_info_item", Some(&path_str.to_variant()));
                }
            });
        }

        let error_view = DirectoryErrorView {
            root: error_root,
            icon_wrap: error_icon_wrap,
            icon: error_icon,
            title_label: error_title_label,
            desc_label: error_desc_label,
            path_label: error_path_label,
            back_btn: error_back_btn,
            info_btn: error_info_btn,
            current_path: error_current_path,
        };

        // Gesto para activar el panel al hacer clic en cualquier parte de él (fase Capture)
        let click_gesture = GestureClick::new();
        click_gesture.set_button(0);
        click_gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let act_cb = on_activated.clone();
        let container_for_pick = container.clone();
        click_gesture.connect_pressed(move |_, _, x, y| {
            if let Some(ref close_btn) = close_btn_ref {
                if let Some(picked) = container_for_pick.pick(x, y, gtk4::PickFlags::DEFAULT) {
                    if picked == *close_btn || picked.is_ancestor(close_btn) {
                        return;
                    }
                }
            }
            act_cb(id);
        });
        container.add_controller(click_gesture);

        // Soporte de Drag & Drop: recibir archivos soltados en este panel
        setup_drop_target(&container, state.clone(), {
            let self_for_drop = self_weak.clone();
            move || {
                if let Some(p) = self_for_drop.borrow().as_ref() {
                    p.sync_from_filesystem();
                }
            }
        });

        let folder_pane = Rc::new(Self {
            id,
            state,
            virtual_folder: RefCell::new(None),
            frame,
            container,
            view_stack,
            error_view,
            all_tags_scroll,
            all_tags_box,
            malus_link_view,
            icon_view,
            list_view,
            column_view,
            gallery_view,
            pane_header,
            pane_title,
            items_cache,
            groups_cache: Rc::new(RefCell::new(None)),
            synced_views: Cell::new([false; 4]),
            folder_is_real: Cell::new(true),
            group_by: Rc::new(Cell::new(crate::state::GroupBy::None)),
            last_active_group_by: Rc::new(Cell::new(crate::state::GroupBy::Kind)),
            kind_filter: Rc::new(RefCell::new(None)),
            item_filter: RefCell::new(None),
            self_weak_ref: RefCell::new(Weak::new()),
            dir_monitor: RefCell::new(None),
            pending_sync: Rc::new(Cell::new(None)),
            search_cancel: RefCell::new(None),
            search_gen: Rc::new(Cell::new(0)),
            search_computer_scope: Cell::new(
                malus_de_common::config::BranchesConfig::load().search_scope
                    == malus_de_common::config::BranchesConfig::SEARCH_SCOPE_COMPUTER,
            ),
            on_activated,
            on_path_changed,
            on_selection_changed,
            on_close_split,
        });

        *folder_pane.self_weak_ref.borrow_mut() = Rc::downgrade(&folder_pane);
        *self_weak.borrow_mut() = Some(folder_pane.clone());
        if let Ok(conn) = crate::db::open_db() {
            let saved = crate::db::get_group_by(&conn, &initial_path);
            folder_pane.group_by.set(saved);
            if saved.is_active() {
                folder_pane.last_active_group_by.set(saved);
            }
        }
        folder_pane.reload();

        folder_pane
    }

    pub fn widget(&self) -> &gtk4::Widget {
        self.frame.upcast_ref()
    }

    pub fn queue_draw_frame(&self) {
        self.frame.queue_draw();
    }

    pub fn set_split_mode_active(&self, active: bool) {
        self.pane_header.set_visible(active);
        self.frame.set_split_mode(active);
        if active {
            self.frame.add_css_class("branches-split-mode");
        } else {
            self.frame.remove_css_class("branches-split-mode");
        }
    }

    pub fn set_is_active(&self, active: bool) {
        self.frame.set_is_active(active);
        if active {
            self.frame.add_css_class("branches-pane-active");
        } else {
            self.frame.remove_css_class("branches-pane-active");
        }
    }

    fn view_mode_index(mode_name: &str) -> usize {
        match mode_name {
            "list" => 1,
            "columns" => 2,
            "gallery" => 3,
            _ => 0,
        }
    }

    fn sync_active_view(&self, incremental_icons: bool) {
        let mode = self.view_mode();
        let idx = Self::view_mode_index(&mode);
        let mut flags = self.synced_views.get();
        if flags[idx] {
            return;
        }
        let items = self.items_cache.borrow();
        let groups = self.groups_cache.borrow();
        let (current_path, show_hidden, sort_by, sort_order) = {
            let s = self.state.borrow();
            (
                s.current_path.clone(),
                s.show_hidden,
                s.sort_by,
                s.sort_order,
            )
        };
        let folder_opt = if self.folder_is_real.get() {
            Some(current_path.as_path())
        } else {
            None
        };
        match idx {
            1 => {
                self.list_view.set_current_folder(folder_opt);
                if incremental_icons {
                    self.list_view
                        .sync_items_incremental(&items, groups.as_deref());
                } else {
                    self.list_view
                        .set_items_grouped(&items, groups.as_deref());
                }
            }
            2 => {
                self.column_view.set_current_folder(folder_opt);
                self.column_view.set_root(
                    &current_path,
                    &items,
                    show_hidden,
                    sort_by,
                    sort_order,
                );
            }
            3 => {
                self.gallery_view.set_current_folder(folder_opt);
                self.gallery_view.set_items(&items);
            }
            _ => {
                self.icon_view.set_current_folder(folder_opt);
                if incremental_icons && groups.is_none() {
                    self.icon_view.sync_items_incremental(&items);
                } else {
                    self.icon_view
                        .set_items_grouped(&items, groups.as_deref());
                }
            }
        }
        flags[idx] = true;
        self.synced_views.set(flags);
    }

    pub fn set_view_mode(&self, mode_name: &str) {
        self.view_stack.set_visible_child_name(mode_name);
        self.sync_active_view(false);
        self.refresh_cut_states();
        (self.on_selection_changed)(
            self.id,
            self.items_cache.borrow().len(),
            self.get_selected_items().len(),
            self.current_path(),
        );
    }

    pub fn view_mode(&self) -> String {
        self.view_stack
            .visible_child_name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| "icons".to_string())
    }

    pub fn search_query(&self) -> String {
        self.state.borrow().search_query.clone()
    }

    pub fn is_recents(&self) -> bool {
        matches!(&*self.virtual_folder.borrow(), Some(VirtualFolder::Recents))
    }

    pub fn is_applications(&self) -> bool {
        matches!(
            &*self.virtual_folder.borrow(),
            Some(VirtualFolder::Applications)
        )
    }

    pub fn is_all_tags(&self) -> bool {
        matches!(&*self.virtual_folder.borrow(), Some(VirtualFolder::AllTags))
    }

    pub fn is_malus_link(&self) -> bool {
        matches!(
            &*self.virtual_folder.borrow(),
            Some(VirtualFolder::MalusLink)
        )
    }

    pub fn active_tag(&self) -> Option<String> {
        match &*self.virtual_folder.borrow() {
            Some(VirtualFolder::Tag(tag_id)) => Some(tag_id.clone()),
            _ => None,
        }
    }

    /// Aplica cambios de configuración de Branches en vivo en todas las vistas (Iconos, Lista, Columnas, Galería).
    pub fn apply_branches_config(&self, cfg: &malus_de_common::config::BranchesConfig) {
        let icon_size = cfg.clamped_icon_size();
        let grid_spacing = cfg.clamped_grid_spacing();
        {
            let mut s = self.state.borrow_mut();
            s.icon_size = icon_size;
            s.grid_spacing = grid_spacing;
        }
        self.icon_view.set_view_options(cfg);
        self.list_view.set_view_options(cfg);
        self.column_view.set_view_options(cfg);
        self.gallery_view.set_view_options(cfg);
    }

    /// Ajusta el desplazamiento superior del contenido bajo la barra de herramientas flotante
    /// para que los archivos puedan desplazarse verticalmente detrás del desenfoque progresivo.
    pub fn set_top_inset(&self, inset: i32) {
        let next = inset.max(0);
        self.icon_view.set_top_inset(next);
        self.list_view.set_top_inset(next);
        self.column_view.set_top_inset(next);
        self.gallery_view.set_top_inset(next);
        self.all_tags_scroll.set_margin_top(next);
        self.malus_link_view.set_top_inset(next);
    }

    /// Margen inferior para que el contenido pueda desplazarse por debajo del pie translúcido
    /// (barra de estado / ruta) sin que el último elemento quede tapado.
    pub fn set_bottom_inset(&self, inset: i32) {
        let next = inset.max(0);
        self.icon_view.set_bottom_inset(next);
        self.list_view.set_bottom_inset(next);
        self.column_view.set_bottom_inset(next);
        self.gallery_view.set_bottom_inset(next);
        self.all_tags_scroll.set_margin_bottom(next);
        self.malus_link_view.set_bottom_inset(next);
    }

    /// Ajusta el desplazamiento izquierdo del contenido bajo la barra lateral translúcida
    /// para que los archivos puedan desplazarse horizontalmente detrás del vidrio esmerilado.
    pub fn set_sidebar_inset(&self, inset: i32) {
        let next = inset.max(0);
        self.icon_view.set_sidebar_inset(next);
        self.list_view.set_sidebar_inset(next);
        self.column_view.set_sidebar_inset(next);
        self.gallery_view.set_sidebar_inset(next);
        self.all_tags_scroll.set_margin_start(next);
        self.malus_link_view.set_sidebar_inset(next);
    }

    fn apply_saved_view_mode_for_folder(&self, target: &Path) {
        if let Ok(conn) = crate::db::open_db() {
            if let Some(pinned) = crate::db::get_folder_always_open_view(&conn, target) {
                if self.view_mode() != pinned {
                    self.view_stack.set_visible_child_name(&pinned);
                }
                return;
            }
        }
        let browse = malus_de_common::config::BranchesConfig::load().browse_in_view_mode;
        if matches!(browse.as_str(), "icons" | "list" | "columns" | "gallery")
            && self.view_mode() != browse
        {
            self.view_stack.set_visible_child_name(&browse);
        }
    }

    pub fn navigate_to(&self, target: PathBuf) {
        if !target.exists() && target.ends_with("Trash/files") {
            let _ = std::fs::create_dir_all(&target);
        }
        let was_virtual = self.virtual_folder.borrow_mut().take().is_some();
        let changed = self.state.borrow_mut().navigate_to(target.clone());
        if let Ok(conn) = crate::db::open_db() {
            let saved = crate::db::get_group_by(&conn, &target);
            self.group_by.set(saved);
            if saved.is_active() {
                self.last_active_group_by.set(saved);
            }
        }
        self.apply_saved_view_mode_for_folder(&target);
        if changed || was_virtual {
            (self.on_activated)(self.id);
            self.reload();
            (self.on_path_changed)(self.id, target);
        } else {
            (self.on_activated)(self.id);
            self.reload();
        }
    }

    fn step_history(&self, target: Option<PathBuf>) -> bool {
        let Some(path) = target else {
            return false;
        };
        *self.virtual_folder.borrow_mut() = None;
        if let Ok(conn) = crate::db::open_db() {
            let saved = crate::db::get_group_by(&conn, &path);
            self.group_by.set(saved);
            if saved.is_active() {
                self.last_active_group_by.set(saved);
            }
        }
        self.apply_saved_view_mode_for_folder(&path);
        self.reload();
        (self.on_path_changed)(self.id, path);
        true
    }

    pub fn has_pointer(&self) -> bool {
        self.container.is_mapped() && self.container.state_flags().contains(gtk4::StateFlags::PRELIGHT)
    }

    pub fn go_back(&self) -> bool {
        if self.is_malus_link() {
            *self.virtual_folder.borrow_mut() = None;
            self.malus_link_view.deactivate();
            let curr = self.current_path();
            self.reload();
            (self.on_path_changed)(self.id, curr);
            return true;
        }
        // Soltar el RefMut antes de reload() y callbacks para evitar RefCell already mutably borrowed.
        let prev = self.state.borrow_mut().go_back();
        self.step_history(prev)
    }

    pub fn go_forward(&self) -> bool {
        let next = self.state.borrow_mut().go_forward();
        self.step_history(next)
    }

    pub fn go_back_steps(&self, steps: usize) -> bool {
        let target = self.state.borrow_mut().go_back_steps(steps);
        self.step_history(target)
    }

    pub fn go_forward_steps(&self, steps: usize) -> bool {
        let target = self.state.borrow_mut().go_forward_steps(steps);
        self.step_history(target)
    }

    pub fn history_back_list(&self) -> Vec<PathBuf> {
        self.state
            .borrow()
            .history_back
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    pub fn history_forward_list(&self) -> Vec<PathBuf> {
        self.state
            .borrow()
            .history_forward
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    pub fn sort_settings(&self) -> (crate::state::SortBy, crate::state::SortOrder) {
        let s = self.state.borrow();
        (s.sort_by, s.sort_order)
    }

    pub fn set_sort(&self, sort_by: crate::state::SortBy, sort_order: crate::state::SortOrder) {
        {
            let mut s = self.state.borrow_mut();
            s.sort_by = sort_by;
            s.sort_order = sort_order;
        }
        // Al elegir un criterio de ordenación, salir de colocación libre/manual para que
        // la vista de íconos refleje el nuevo orden inmediatamente (igual que Finder).
        if self.icon_view.layout_mode() != crate::db::LayoutMode::Auto {
            self.icon_view
                .set_layout_mode_in_db(crate::db::LayoutMode::Auto);
        }
        self.icon_view.request_animated_reorder();
        self.list_view.clear_sort_state();
        self.reload();
    }

    pub fn group_by(&self) -> crate::state::GroupBy {
        self.group_by.get()
    }

    pub fn set_group_by(&self, group_by: crate::state::GroupBy) {
        self.group_by.set(group_by);
        if group_by.is_active() {
            self.last_active_group_by.set(group_by);
        }
        if self.virtual_folder.borrow().is_none() {
            let folder = self.current_path();
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::set_group_by(&conn, &folder, group_by);
            }
        }
        self.icon_view.request_animated_reorder();
        self.reload();
    }

    pub fn use_groups(&self) -> bool {
        self.group_by.get().is_active()
    }

    pub fn set_use_groups(&self, enabled: bool) {
        let next = if enabled {
            let remembered = self.last_active_group_by.get();
            if remembered.is_active() {
                remembered
            } else {
                crate::state::GroupBy::Kind
            }
        } else {
            crate::state::GroupBy::None
        };
        self.set_group_by(next);
    }

    /// Fija un filtro de elementos adicional y recarga la carpeta.
    pub fn set_item_filter(&self, filter: Option<Rc<dyn Fn(&FileItem) -> bool>>) {
        *self.item_filter.borrow_mut() = filter;
        self.reload();
    }

    pub fn kind_filter(&self) -> Option<String> {
        self.kind_filter.borrow().clone()
    }

    pub fn set_kind_filter(&self, filter: Option<String>) {
        let normalized = filter.filter(|s| !s.is_empty() && s != "all");
        *self.kind_filter.borrow_mut() = normalized;
        self.reload();
    }

    pub fn icon_layout_mode(&self) -> crate::db::LayoutMode {
        self.icon_view.layout_mode()
    }

    pub fn set_icon_layout_mode(&self, mode: crate::db::LayoutMode) {
        self.icon_view.set_layout_mode(mode);
    }

    pub fn align_icon_grid(&self) {
        self.icon_view.align_to_grid();
    }

    #[allow(dead_code)]
    pub fn rearrange_icon_grid(&self) {
        self.icon_view.rearrange_grid();
    }

    pub fn set_show_hidden(&self, show: bool) {
        self.state.borrow_mut().show_hidden = show;
        self.reload();
    }

    pub fn show_hidden(&self) -> bool {
        self.state.borrow().show_hidden
    }

    /// Restaura ocultos y ordenación guardados (panel Abrir/Guardar) con una sola recarga y
    /// sin los efectos de `set_sort`, que pasa la carpeta a colocación automática en la base.
    pub fn restore_view_settings(
        &self,
        show_hidden: bool,
        sort_by: crate::state::SortBy,
        sort_order: crate::state::SortOrder,
    ) {
        {
            let mut s = self.state.borrow_mut();
            if s.show_hidden == show_hidden && s.sort_by == sort_by && s.sort_order == sort_order {
                return;
            }
            s.show_hidden = show_hidden;
            s.sort_by = sort_by;
            s.sort_order = sort_order;
        }
        self.reload();
    }

    fn prepare_items(
        &self,
        mut items: Vec<FileItem>,
        sort_by: crate::state::SortBy,
        sort_order: crate::state::SortOrder,
    ) -> (Vec<FileItem>, Option<Vec<String>>) {
        let filter = self.kind_filter.borrow().clone();
        if let Some(ref f) = filter {
            items.retain(|it| crate::fs_backend::item_matches_kind_filter(it, Some(f.as_str())));
        }
        if let Some(pred) = self.item_filter.borrow().clone() {
            items.retain(|it| pred(it));
        }
        let group_by = self.group_by.get();
        let tags_map = if group_by == crate::state::GroupBy::Tags
            || sort_by == crate::state::SortBy::Tags
        {
            crate::views::load_tags_map()
        } else {
            std::collections::HashMap::new()
        };
        crate::fs_backend::sort_file_items_with_group(
            &mut items,
            group_by,
            sort_by,
            sort_order,
            &tags_map,
        );
        let groups = if group_by.is_active() {
            let es = malus_de_common::is_spanish_locale();
            Some(
                items
                    .iter()
                    .map(|it| {
                        crate::fs_backend::item_group_label_for(it, group_by, &tags_map, es)
                            .unwrap_or_default()
                    })
                    .collect(),
            )
        } else {
            None
        };
        (items, groups)
    }

    pub fn go_up(&self) -> bool {
        let parent = self.state.borrow_mut().go_up();
        self.step_history(parent)
    }

    pub fn toggle_hidden(&self) {
        let curr = self.state.borrow().show_hidden;
        self.state.borrow_mut().show_hidden = !curr;
        self.reload();
    }

    pub fn set_search_query(&self, query: String) {
        self.state.borrow_mut().search_query = query;
        self.reload();
    }

    pub fn search_recursive(&self) -> bool {
        self.state.borrow().search_recursive
    }

    pub fn set_search_recursive(&self, recursive: bool) {
        self.state.borrow_mut().search_recursive = recursive;
        if !self.state.borrow().search_query.trim().is_empty() {
            self.reload();
        }
    }

    pub fn search_computer_scope(&self) -> bool {
        self.search_computer_scope.get()
    }

    pub fn set_search_computer_scope(&self, computer: bool) {
        self.search_computer_scope.set(computer);
        if computer {
            self.state.borrow_mut().search_recursive = true;
        }
        if !self.state.borrow().search_query.trim().is_empty() {
            self.reload();
        }
    }

    pub fn items_snapshot(&self) -> Vec<FileItem> {
        self.items_cache.borrow().clone()
    }

    fn show_directory_error(&self, path: &Path, err: &std::io::Error) {
        let ui = format_directory_error_ui(err, path);
        self.items_cache.borrow_mut().clear();
        *self.groups_cache.borrow_mut() = None;
        self.synced_views.set([false; 4]);
        self.clear_directory_monitor();

        self.error_view.icon.set_icon_name(Some(ui.icon_name));
        if matches!(ui.kind, DirectoryErrorKind::PermissionDenied) {
            self.error_view
                .icon_wrap
                .add_css_class("branches-error-icon-locked");
        } else {
            self.error_view
                .icon_wrap
                .remove_css_class("branches-error-icon-locked");
        }
        self.error_view.title_label.set_label(&ui.title);
        self.error_view.desc_label.set_label(&ui.description);
        self.error_view.path_label.set_label(&ui.path_display);
        *self.error_view.current_path.borrow_mut() = Some(path.to_path_buf());

        let has_back_or_parent = self.can_go_back() || path.parent().is_some();
        self.error_view.back_btn.set_visible(has_back_or_parent);
        let show_info = matches!(ui.kind, DirectoryErrorKind::PermissionDenied)
            && (path.exists() || path.symlink_metadata().is_ok());
        self.error_view.info_btn.set_visible(show_info);

        self.view_stack.set_visible(false);
        self.all_tags_scroll.set_visible(false);
        self.malus_link_view.deactivate();
        self.error_view.root.set_visible(true);
        (self.on_selection_changed)(self.id, 0, 0, path.to_path_buf());
    }

    fn hide_directory_error(&self) {
        let hide_all_tags = !self.is_all_tags();
        let hide_malus_link = !self.is_malus_link();
        if self.error_view.root.is_visible() {
            self.error_view.root.set_visible(false);
        }
        if hide_all_tags && self.all_tags_scroll.is_visible() {
            self.all_tags_scroll.set_visible(false);
        }
        if hide_malus_link && self.malus_link_view.is_visible() {
            self.malus_link_view.deactivate();
        }
        if hide_all_tags && hide_malus_link && !self.view_stack.is_visible() {
            self.view_stack.set_visible(true);
        }
        *self.error_view.current_path.borrow_mut() = None;
    }

    fn cancel_pending_search(&self) {
        if let Some(flag) = self.search_cancel.borrow_mut().take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn reload(&self) {
        self.cancel_pending_search();
        let next_gen = self.search_gen.get().wrapping_add(1);
        self.search_gen.set(next_gen);

        let active_virtual = self.virtual_folder.borrow().clone();
        match active_virtual {
            Some(VirtualFolder::Applications) => {
                self.clear_directory_monitor();
                self.reload_applications();
                return;
            }
            Some(VirtualFolder::Recents) => {
                self.clear_directory_monitor();
                self.reload_recents();
                return;
            }
            Some(VirtualFolder::Tag(tag_id)) => {
                self.clear_directory_monitor();
                self.reload_tag_filter(&tag_id);
                return;
            }
            Some(VirtualFolder::AllTags) => {
                self.clear_directory_monitor();
                self.reload_all_tags_view();
                return;
            }
            Some(VirtualFolder::MalusLink) => {
                self.clear_directory_monitor();
                self.reload_malus_link_view();
                return;
            }
            None => {}
        }

        let (current_path, show_hidden, sort_by, sort_order, search_query, search_recursive) = {
            let s = self.state.borrow();
            (
                s.current_path.clone(),
                s.show_hidden,
                s.sort_by,
                s.sort_order,
                s.search_query.clone(),
                s.search_recursive,
            )
        };

        let folder_name = if current_path == PathBuf::from("/") {
            t("branches.app.root_disk_name").to_string()
        } else if current_path.ends_with("Trash/files") {
            t("branches.sidebar.trash").to_string()
        } else {
            current_path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| t("branches.views.kind_folder").to_string())
        };
        self.pane_title.set_label(&folder_name);

        let search_computer = self.search_computer_scope.get();
        if (search_recursive || search_computer) && !search_query.trim().is_empty() {
            let cancel_flag = Arc::new(AtomicBool::new(false));
            *self.search_cancel.borrow_mut() = Some(cancel_flag.clone());
            let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
            let root = if search_computer {
                let home = std::env::var("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|_| PathBuf::from("/"));
                if current_path.starts_with(&home) {
                    home
                } else {
                    PathBuf::from("/")
                }
            } else {
                current_path.clone()
            };
            std::thread::spawn(move || {
                let paths = crate::fs_backend::search_paths_recursive(
                    &root,
                    &search_query,
                    show_hidden,
                    250,
                    &cancel_flag,
                );
                let _ = tx.send(paths);
            });
            let weak_self = self.self_weak_ref.borrow().clone();
            let gen_ref = self.search_gen.clone();
            glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
                if gen_ref.get() != next_gen {
                    return glib::ControlFlow::Break;
                }
                match rx.try_recv() {
                    Ok(paths) => {
                        if let Some(pane) = weak_self.upgrade() {
                            if pane.search_gen.get() == next_gen {
                                let items: Vec<FileItem> = paths
                                    .into_iter()
                                    .filter_map(|p| FileItem::from_path(&p))
                                    .collect();
                                pane.apply_items_snapshot(items);
                            }
                        }
                        glib::ControlFlow::Break
                    }
                    Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                }
            });
            return;
        }

        crate::views::bump_thumbnail_epoch();

        let (tx, rx) =
            mpsc::channel::<Result<Vec<crate::fs_backend::SendFileItem>, std::io::Error>>();
        let load_path = current_path.clone();
        let load_query = search_query.clone();
        std::thread::spawn(move || {
            let res = crate::fs_backend::load_directory_send(
                &load_path,
                show_hidden,
                sort_by,
                sort_order,
                &load_query,
            );
            let _ = tx.send(res);
        });
        let weak_self = self.self_weak_ref.borrow().clone();
        let gen_ref = self.search_gen.clone();
        let expected_path = current_path;
        glib::timeout_add_local(std::time::Duration::from_millis(12), move || {
            if gen_ref.get() != next_gen {
                return glib::ControlFlow::Break;
            }
            match rx.try_recv() {
                Ok(Ok(send_items)) => {
                    let items = crate::fs_backend::materialize_send_items(send_items);
                    if let Some(pane) = weak_self.upgrade() {
                        if pane.search_gen.get() == next_gen
                            && pane.virtual_folder.borrow().is_none()
                            && pane.state.borrow().current_path == expected_path
                        {
                            let (items, groups) = pane.prepare_items(items, sort_by, sort_order);
                            let count = items.len();
                            *pane.items_cache.borrow_mut() = items;
                            *pane.groups_cache.borrow_mut() = groups;
                            pane.folder_is_real.set(true);
                            pane.hide_directory_error();
                            pane.synced_views.set([false; 4]);
                            pane.sync_active_view(false);
                            (pane.on_selection_changed)(
                                pane.id,
                                count,
                                pane.get_selected_items().len(),
                                expected_path.clone(),
                            );
                            pane.ensure_directory_monitor(&expected_path);
                        }
                    }
                    glib::ControlFlow::Break
                }
                Ok(Err(e)) => {
                    if let Some(pane) = weak_self.upgrade() {
                        if pane.search_gen.get() == next_gen
                            && pane.virtual_folder.borrow().is_none()
                            && pane.state.borrow().current_path == expected_path
                        {
                            tracing::error!(
                                "Error al listar directorio en panel {:?} ({}): {}",
                                pane.id,
                                expected_path.display(),
                                e
                            );
                            pane.show_directory_error(&expected_path, &e);
                        }
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    fn clear_directory_monitor(&self) {
        if let Some(id) = self.pending_sync.take() {
            id.remove();
        }
        *self.dir_monitor.borrow_mut() = None;
    }

    fn ensure_directory_monitor(&self, dir: &Path) {
        if self
            .dir_monitor
            .borrow()
            .as_ref()
            .is_some_and(|(watched, _)| watched == dir)
        {
            return;
        }
        self.clear_directory_monitor();

        let weak_pane = self.self_weak_ref.borrow().clone();
        if weak_pane.strong_count() == 0 {
            return;
        }

        let gfile = gio::File::for_path(dir);
        let monitor =
            match gfile.monitor_directory(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!("No se puede vigilar {}: {e}", dir.display());
                    return;
                }
            };
        tracing::debug!("Vigilando {}", dir.display());

        let watched_dir = dir.to_path_buf();
        let pending_sync_ref = self.pending_sync.clone();
        monitor.connect_changed(move |_, file, _other_file, event_type| {
            let Some(pane) = weak_pane.upgrade() else {
                return;
            };
            tracing::debug!(
                "Cambio en la carpeta vigilada {}: {:?} {:?}",
                watched_dir.display(),
                event_type,
                file.path()
            );
            if pane.virtual_folder.borrow().is_some()
                || pane.state.borrow().current_path != watched_dir
            {
                return;
            }
            let event_path = file.path();
            if event_path.as_ref() == Some(&watched_dir)
                && matches!(
                    event_type,
                    gio::FileMonitorEvent::Changed
                        | gio::FileMonitorEvent::ChangesDoneHint
                        | gio::FileMonitorEvent::AttributeChanged
                )
            {
                return;
            }
            if !pane.state.borrow().show_hidden {
                if let Some(name) = event_path
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                {
                    if name.starts_with('.') {
                        return;
                    }
                }
            }

            if let Some(prev) = pending_sync_ref.take() {
                prev.remove();
            }
            let weak_for_timer = Rc::downgrade(&pane);
            let pending_for_timer = pending_sync_ref.clone();
            let source_id =
                glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
                    pending_for_timer.set(None);
                    if let Some(p) = weak_for_timer.upgrade() {
                        p.sync_from_filesystem();
                    }
                });
            pending_sync_ref.set(Some(source_id));
        });

        *self.dir_monitor.borrow_mut() = Some((dir.to_path_buf(), monitor));
    }

    pub fn sync_from_filesystem(&self) {
        if self.virtual_folder.borrow().is_some() {
            return;
        }
        let expected_gen = self.search_gen.get();
        let (current_path, show_hidden, sort_by, sort_order, search_query) = {
            let s = self.state.borrow();
            (
                s.current_path.clone(),
                s.show_hidden,
                s.sort_by,
                s.sort_order,
                s.search_query.clone(),
            )
        };
        let (tx, rx) =
            mpsc::channel::<Result<Vec<crate::fs_backend::SendFileItem>, std::io::Error>>();
        let load_path = current_path.clone();
        let load_query = search_query.clone();
        std::thread::spawn(move || {
            let res = crate::fs_backend::load_directory_send(
                &load_path,
                show_hidden,
                sort_by,
                sort_order,
                &load_query,
            );
            let _ = tx.send(res);
        });
        let weak_self = self.self_weak_ref.borrow().clone();
        let gen_ref = self.search_gen.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            if gen_ref.get() != expected_gen {
                return glib::ControlFlow::Break;
            }
            match rx.try_recv() {
                Ok(Ok(send_items)) => {
                    let items = crate::fs_backend::materialize_send_items(send_items);
                    if let Some(pane) = weak_self.upgrade() {
                        if pane.search_gen.get() == expected_gen
                            && pane.virtual_folder.borrow().is_none()
                            && pane.state.borrow().current_path == current_path
                        {
                            let (items, groups) = pane.prepare_items(items, sort_by, sort_order);
                            let same_snapshot = {
                                let prev = pane.items_cache.borrow();
                                snapshots_equal(&prev, &items)
                            };
                            let was_error = pane.error_view.root.is_visible();
                            if !same_snapshot || was_error {
                                let count = items.len();
                                *pane.items_cache.borrow_mut() = items;
                                *pane.groups_cache.borrow_mut() = groups;
                                pane.folder_is_real.set(true);
                                pane.hide_directory_error();
                                pane.synced_views.set([false; 4]);
                                pane.sync_active_view(!was_error);
                                (pane.on_selection_changed)(
                                    pane.id,
                                    count,
                                    pane.get_selected_items().len(),
                                    current_path.clone(),
                                );
                            }
                        }
                    }
                    glib::ControlFlow::Break
                }
                Ok(Err(e)) => {
                    if let Some(pane) = weak_self.upgrade() {
                        if pane.search_gen.get() == expected_gen
                            && pane.virtual_folder.borrow().is_none()
                            && pane.state.borrow().current_path == current_path
                        {
                            pane.show_directory_error(&current_path, &e);
                        }
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            }
        });
    }

    pub fn current_path(&self) -> PathBuf {
        self.state.borrow().current_path.clone()
    }

    pub fn can_go_back(&self) -> bool {
        self.is_malus_link() || self.state.borrow().can_go_back()
    }

    pub fn can_go_forward(&self) -> bool {
        self.state.borrow().can_go_forward()
    }

    pub fn items_count(&self) -> usize {
        self.items_cache.borrow().len()
    }

    fn get_selected_item_and_widget(&self) -> Option<(FileItem, gtk4::Widget)> {
        let mode = self.view_stack.visible_child_name().unwrap_or_default();
        match mode.as_str() {
            "icons" => self
                .icon_view
                .get_selected_item_and_widget(&self.items_cache.borrow()),
            "list" => self.list_view.get_selected_item_and_widget(),
            "columns" => self.column_view.get_selected_item_and_widget(),
            "gallery" => self.gallery_view.get_selected_item_and_widget(),
            _ => None,
        }
    }

    /// Rectángulo del icono de `item` (coordenadas de superficie de la ventana) si es el elemento
    /// seleccionado y está visible: origen y destino del zoom de Quick Look.
    pub fn quick_look_source_rect(&self, item: &FileItem) -> Option<(f64, f64, f64, f64)> {
        let (selected, widget) = self.get_selected_item_and_widget()?;
        if selected.path != item.path {
            return None;
        }
        malus_de_ui::quicklook_zoom::source_rect_for_widget(&widget)
    }

    pub fn get_selected_item(&self) -> Option<FileItem> {
        self.get_selected_item_and_widget()
            .map(|(item, _)| item)
            .or_else(|| self.items_cache.borrow().first().cloned())
    }

    pub fn open_selected(&self) {
        if let Some((item, _)) = self.get_selected_item_and_widget() {
            if item.is_dir {
                self.navigate_to(item.path);
            } else {
                let _ = crate::fs_backend::open_file(&item.path);
            }
        }
    }

    pub fn is_icon_view_active(&self) -> bool {
        self.view_stack.visible_child_name().as_deref() == Some("icons")
    }

    pub fn navigate_icon_grid(&self, key: gdk::Key) -> bool {
        if self.is_icon_view_active() {
            self.icon_view.navigate_by_arrow(key)
        } else {
            false
        }
    }

    /// Flechas con Quick Look abierto (la ventana de Quick Look tiene el foco): en la vista de
    /// iconos navegan la rejilla en las cuatro direcciones; en lista, columnas y galería pasan
    /// al elemento anterior (`←`/`↑`) o siguiente (`→`/`↓`). Devuelve `true` si movió la selección.
    pub fn navigate_selection_for_quick_look(&self, key: gdk::Key) -> bool {
        if self.is_icon_view_active() {
            return self.icon_view.navigate_by_arrow(key);
        }
        let delta: isize = match key {
            gdk::Key::Left | gdk::Key::Up => -1,
            gdk::Key::Right | gdk::Key::Down => 1,
            _ => return false,
        };
        let (names, current) = match self.view_stack.visible_child_name().as_deref() {
            Some("list") => (
                self.list_view.item_names_ordered(),
                self.list_view.selected_item_name(),
            ),
            Some("columns") => (
                self.column_view.active_column_names(),
                self.column_view.selected_item_name(),
            ),
            Some("gallery") => (
                self.gallery_view.item_names_ordered(),
                self.gallery_view.selected_item_name(),
            ),
            _ => return false,
        };
        if names.is_empty() {
            return false;
        }
        let next = match current.and_then(|c| names.iter().position(|n| *n == c)) {
            // Como en Finder: al llegar al primero o al último no da la vuelta.
            Some(i) => (i as isize + delta).clamp(0, names.len() as isize - 1) as usize,
            None => 0,
        };
        self.select_item_by_name_active(&names[next]);
        true
    }

    pub fn queue_select_name_active(&self, name: &str) {
        match self.view_stack.visible_child_name().as_deref() {
            Some("icons") => self.icon_view.queue_select_name(name),
            Some("list") => self.list_view.queue_select_name(name),
            Some("columns") => self.column_view.queue_select_name(name),
            Some("gallery") => self.gallery_view.queue_select_name(name),
            _ => self.icon_view.queue_select_name(name),
        }
    }

    pub fn select_item_by_name_active(&self, name: &str) -> bool {
        match self.view_stack.visible_child_name().as_deref() {
            Some("icons") => self.icon_view.select_item_by_name(name),
            Some("list") => self.list_view.select_item_by_name(name),
            Some("columns") => self.column_view.select_item_by_name(name),
            Some("gallery") => self.gallery_view.select_item_by_name(name),
            _ => false,
        }
    }

    /// Prepara y selecciona uno o más elementos por nombre en la vista activa (usado por
    /// `org.freedesktop.FileManager1.ShowItems`), mostrando archivos ocultos si corresponde.
    pub fn reveal_items(&self, item_names: &[String], force_reload_if_missing: bool) {
        if item_names.is_empty() {
            return;
        }
        let needs_hidden = item_names.iter().any(|n| n.starts_with('.'));
        let enabled_hidden = needs_hidden && !self.show_hidden();

        for name in item_names {
            self.queue_select_name_active(name);
        }

        if enabled_hidden {
            self.set_show_hidden(true);
            return;
        }

        let already_loaded = {
            let cache = self.items_cache.borrow();
            item_names
                .first()
                .is_some_and(|first| cache.iter().any(|it| it.name == *first))
        };
        if already_loaded {
            if let Some(first) = item_names.first() {
                let _ = self.select_item_by_name_active(first);
            }
        } else if force_reload_if_missing {
            self.reload();
        }
    }

    pub fn create_new_folder_and_rename(self: &Rc<Self>) {
        let current_path = self.current_path();
        let parent_win = self
            .container
            .root()
            .and_then(|r| r.downcast::<gtk4::Window>().ok());
        if !crate::views::can_create_in_folder(&current_path) {
            if self.virtual_folder.borrow().is_none() && !current_path.ends_with("Trash/files") {
                let folder_name = current_path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| current_path.to_string_lossy().to_string());
                let detail = tf(
                    "branches.errors.operation_permission_create_folder",
                    &[("name", folder_name.as_str())],
                );
                crate::app_window::show_branches_alert_modal(
                    parent_win.as_ref(),
                    t("branches.errors.operation_permission_title"),
                    &detail,
                    true,
                );
            }
            return;
        }
        let default_name = t("branches.jobs.new_folder_default");
        match crate::operations::create_new_folder(&current_path, default_name) {
            Ok(created_path) => {
                let created_str = created_path.to_string_lossy().to_string();
                let _ = self.container.activate_action(
                    "win.record_undo_created",
                    Some(&vec![created_str].to_variant()),
                );
                if let Some(new_name) = created_path.file_name() {
                    self.queue_select_name_active(&new_name.to_string_lossy());
                }
                self.reload();

                let pane_lookup = Rc::clone(self);
                let pane_rename = Rc::clone(self);
                let target_path = created_path;
                let on_renamed: crate::views::RenameCallback = Rc::new(move |new_path| {
                    if let Some(new_name) = new_path.file_name() {
                        pane_rename.queue_select_name_active(&new_name.to_string_lossy());
                    }
                    pane_rename.reload();
                });
                crate::views::schedule_inline_rename(
                    move || {
                        let (item, widget) = pane_lookup.get_selected_item_and_widget()?;
                        if item.path != target_path {
                            return None;
                        }
                        Some((item.path, item.is_dir, widget))
                    },
                    Some(on_renamed),
                );
            }
            Err(e) => {
                tracing::error!("Error al crear carpeta: {}", e);
                let detail = e.to_string();
                let is_perm = is_permission_error_message(&detail);
                let title = if is_perm {
                    t("branches.errors.operation_permission_title")
                } else {
                    t("branches.errors.operation_failed_title")
                };
                crate::app_window::show_branches_alert_modal(
                    parent_win.as_ref(),
                    title,
                    &detail,
                    is_perm,
                );
            }
        }
    }

    pub fn rename_selected(self: &Rc<Self>) {
        if self.current_path().ends_with("Trash/files") {
            return;
        }
        let Some((item, widget)) = self.get_selected_item_and_widget() else {
            return;
        };
        let pane = Rc::clone(self);
        crate::views::show_rename_popover(
            &widget,
            item.path,
            item.is_dir,
            None,
            Some(Rc::new(move |new_path| {
                if let Some(new_name) = new_path.file_name() {
                    pane.queue_select_name_active(&new_name.to_string_lossy());
                }
                pane.reload();
            })),
        );
    }

    pub fn get_selected_items(&self) -> Vec<FileItem> {
        let mode = self.view_stack.visible_child_name().unwrap_or_default();
        match mode.as_str() {
            "icons" => self
                .icon_view
                .get_selected_items(&self.items_cache.borrow()),
            "list" => self.list_view.get_selected_items(),
            "columns" => self.column_view.get_selected_items(),
            "gallery" => self.gallery_view.get_selected_items(),
            _ => self
                .get_selected_item_and_widget()
                .map(|(item, _)| vec![item])
                .unwrap_or_default(),
        }
    }

    pub fn select_all(&self) {
        let mode = self.view_stack.visible_child_name().unwrap_or_default();
        match mode.as_str() {
            "icons" => self.icon_view.select_all(),
            "list" => self.list_view.select_all(),
            "columns" => self.column_view.select_all(),
            "gallery" => self.gallery_view.select_all(),
            _ => {}
        }
    }

    pub fn typeahead_select(
        &self,
        ch: char,
        state: &mut crate::views::TypeAheadState,
    ) -> bool {
        let mode = self.view_stack.visible_child_name().unwrap_or_default();
        let (names, current) = match mode.as_str() {
            "icons" => (
                self.icon_view.item_names_ordered(),
                self.icon_view.selected_item_name(),
            ),
            "list" => (
                self.list_view.item_names_ordered(),
                self.list_view.selected_item_name(),
            ),
            "columns" => (
                self.column_view.active_column_names(),
                self.column_view.selected_item_name(),
            ),
            "gallery" => (
                self.gallery_view.item_names_ordered(),
                self.gallery_view.selected_item_name(),
            ),
            _ => return false,
        };
        let Some(idx) = state.step(ch, &names, current.as_deref()) else {
            return false;
        };
        let Some(target) = names.get(idx) else {
            return false;
        };
        match mode.as_str() {
            "icons" => self.icon_view.select_item_by_name(target),
            "list" => self.list_view.select_item_by_name(target),
            "columns" => self.column_view.select_item_by_name(target),
            "gallery" => self.gallery_view.select_item_by_name(target),
            _ => false,
        }
    }

    #[allow(dead_code)]
    pub fn duplicate_selected(&self) {
        let items = self.get_selected_items();
        let mut changed = false;
        for item in items {
            if crate::operations::duplicate_item(&item.path).is_ok() {
                changed = true;
            }
        }
        if changed {
            self.reload();
        }
    }

    pub fn copy_selected(&self) -> bool {
        let paths: Vec<PathBuf> = self
            .get_selected_items()
            .into_iter()
            .map(|i| i.path)
            .collect();
        if paths.is_empty() {
            return false;
        }
        crate::operations::set_clipboard(crate::operations::ClipboardAction::Copy, paths);
        true
    }

    pub fn cut_selected(&self) -> bool {
        let paths: Vec<PathBuf> = self
            .get_selected_items()
            .into_iter()
            .map(|i| i.path)
            .collect();
        if paths.is_empty() {
            return false;
        }
        crate::operations::set_clipboard(crate::operations::ClipboardAction::Cut, paths);
        true
    }

    pub fn refresh_cut_states(&self) {
        self.icon_view.refresh_cut_states();
        self.list_view.refresh_cut_states();
        self.column_view.refresh_cut_states();
        self.gallery_view.refresh_cut_states();
    }

    #[allow(dead_code)]
    pub fn trash_selected(&self) {
        let items = self.get_selected_items();
        let mut changed = false;
        for item in items {
            if crate::operations::trash_item(&item.path).is_ok() {
                changed = true;
            }
        }
        if changed {
            self.reload();
        }
    }

    fn apply_items_snapshot(&self, items: Vec<FileItem>) {
        let (current_path, _show_hidden, sort_by, sort_order) = {
            let s = self.state.borrow();
            (
                s.current_path.clone(),
                s.show_hidden,
                s.sort_by,
                s.sort_order,
            )
        };
        let (items, groups) = self.prepare_items(items, sort_by, sort_order);
        let count = items.len();
        *self.items_cache.borrow_mut() = items;
        *self.groups_cache.borrow_mut() = groups;
        self.folder_is_real.set(false);
        self.hide_directory_error();
        self.synced_views.set([false; 4]);
        self.sync_active_view(false);
        (self.on_selection_changed)(
            self.id,
            count,
            self.get_selected_items().len(),
            current_path,
        );
    }

    pub fn show_tag_filter(&self, tag_name: &str) {
        let canonical = crate::db::canonical_tag_id(tag_name);
        *self.virtual_folder.borrow_mut() = Some(VirtualFolder::Tag(canonical.clone()));
        self.clear_directory_monitor();
        self.set_view_mode("list");
        self.reload_tag_filter(&canonical);
    }

    pub fn show_all_tags(&self) {
        *self.virtual_folder.borrow_mut() = Some(VirtualFolder::AllTags);
        self.clear_directory_monitor();
        self.reload_all_tags_view();
    }

    pub fn show_malus_link(&self) {
        *self.virtual_folder.borrow_mut() = Some(VirtualFolder::MalusLink);
        self.clear_directory_monitor();
        self.reload_malus_link_view();
    }

    fn reload_malus_link_view(&self) {
        self.error_view.root.set_visible(false);
        self.view_stack.set_visible(false);
        self.all_tags_scroll.set_visible(false);
        self.pane_title.set_label(t("branches.malus_link_view.title"));
        self.malus_link_view.activate();
    }

    fn reload_all_tags_view(&self) {
        self.error_view.root.set_visible(false);
        self.view_stack.set_visible(false);
        self.malus_link_view.deactivate();
        self.all_tags_scroll.set_visible(true);
        self.pane_title.set_label(t("branches.finder_extra.all_tags_title"));

        while let Some(child) = self.all_tags_box.first_child() {
            self.all_tags_box.remove(&child);
        }

        let header = GtkBox::new(Orientation::Horizontal, 10);
        let title_lbl = Label::builder()
            .label(t("branches.finder_extra.all_tags_title"))
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["branches-group-title"])
            .build();
        let filter_entry = gtk4::SearchEntry::builder()
            .placeholder_text(t("branches.finder_extra.all_tags_search"))
            .width_request(200)
            .build();
        let new_tag_btn = Button::builder()
            .label(t("branches.finder_extra.all_tags_new_btn"))
            .build();
        header.append(&title_lbl);
        header.append(&filter_entry);
        header.append(&new_tag_btn);
        self.all_tags_box.append(&header);

        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .css_classes(["branches-all-tags-list"])
            .build();
        self.all_tags_box.append(&list);

        let weak_self = self.self_weak_ref.borrow().clone();
        let populate_list: Rc<dyn Fn(&str)> = {
            let list_ref = list.clone();
            let weak_s = weak_self.clone();
            Rc::new(move |filter_str: &str| {
                while let Some(c) = list_ref.first_child() {
                    list_ref.remove(&c);
                }
                let es = malus_de_common::is_spanish_locale();
                let filter_low = filter_str.trim().to_lowercase();
                let (tags, counts) = if let Ok(conn) = crate::db::open_db() {
                    let all = crate::db::get_all_configured_tags(&conn, es);
                    let cnts: Vec<usize> = all
                        .iter()
                        .map(|tm| crate::db::get_files_by_tag(&conn, &tm.tag_id).len())
                        .collect();
                    (all, cnts)
                } else {
                    (Vec::new(), Vec::new())
                };

                for (tm, count) in tags.into_iter().zip(counts.into_iter()) {
                    if !filter_low.is_empty()
                        && !tm.label.to_lowercase().contains(&filter_low)
                        && !tm.tag_id.to_lowercase().contains(&filter_low)
                    {
                        continue;
                    }
                    let row_box = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(10)
                        .margin_top(6)
                        .margin_bottom(6)
                        .margin_start(10)
                        .margin_end(10)
                        .build();
                    let dot = gtk4::DrawingArea::builder()
                        .content_width(12)
                        .content_height(12)
                        .valign(Align::Center)
                        .build();
                    let hex = crate::db::tag_color_hex(&tm.color_id).to_string();
                    dot.set_draw_func(move |_, cr, w, h| {
                        let c = hex.trim_start_matches('#');
                        let (r, g, b) = if c.len() == 6 {
                            (
                                u8::from_str_radix(&c[0..2], 16).unwrap_or(142) as f64 / 255.0,
                                u8::from_str_radix(&c[2..4], 16).unwrap_or(142) as f64 / 255.0,
                                u8::from_str_radix(&c[4..6], 16).unwrap_or(147) as f64 / 255.0,
                            )
                        } else {
                            (0.56, 0.56, 0.58)
                        };
                        cr.set_source_rgb(r, g, b);
                        cr.arc(
                            w as f64 * 0.5,
                            h as f64 * 0.5,
                            (w.min(h) as f64) * 0.44,
                            0.0,
                            std::f64::consts::TAU,
                        );
                        let _ = cr.fill();
                    });
                    let name_lbl = Label::builder()
                        .label(&tm.label)
                        .halign(Align::Start)
                        .hexpand(true)
                        .build();
                    let count_txt = if count == 0 {
                        t("branches.finder_extra.all_tags_empty").to_string()
                    } else if count == 1 {
                        t("branches.finder_extra.all_tags_one_item").to_string()
                    } else {
                        malus_de_common::i18n::tf(
                            "branches.finder_extra.all_tags_items_count",
                            &[("count", &count.to_string())],
                        )
                    };
                    let count_lbl = Label::builder()
                        .label(&count_txt)
                        .css_classes(["branches-list-meta-cell"])
                        .build();
                    row_box.append(&dot);
                    row_box.append(&name_lbl);
                    row_box.append(&count_lbl);

                    let row = gtk4::ListBoxRow::builder()
                        .activatable(true)
                        .child(&row_box)
                        .css_classes(["branches-all-tags-row"])
                        .build();
                    let click = GestureClick::new();
                    click.set_button(gdk::BUTTON_PRIMARY);
                    let ws_c = weak_s.clone();
                    let tid_c = tm.tag_id.clone();
                    click.connect_released(move |_, _, _, _| {
                        if let Some(pane) = ws_c.upgrade() {
                            pane.show_tag_filter(&tid_c);
                            (pane.on_path_changed)(pane.id, pane.current_path());
                        }
                    });
                    row.add_controller(click);
                    list_ref.append(&row);
                }
            })
        };

        populate_list("");
        {
            let pop_s = populate_list.clone();
            filter_entry.connect_search_changed(move |e| {
                pop_s(&e.text());
            });
        }
        {
            let pop_n = populate_list.clone();
            let entry_n = filter_entry.clone();
            let anchor = self.all_tags_box.clone();
            new_tag_btn.connect_clicked(move |_| {
                let raw = entry_n.text().trim().to_string();
                let name = if raw.is_empty() {
                    if malus_de_common::is_spanish_locale() {
                        "Nueva etiqueta".to_string()
                    } else {
                        "New Tag".to_string()
                    }
                } else {
                    raw
                };
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::create_custom_tag(&conn, &name, "blue");
                }
                crate::sidebar::refresh_all_sidebars();
                entry_n.set_text("");
                pop_n("");
                let _ = anchor.activate_action("win.reload", None);
            });
        }

        (self.on_selection_changed)(self.id, 0, 0, self.current_path());
    }

    fn reload_tag_filter(&self, tag_name: &str) {
        let query = self.state.borrow().search_query.trim().to_lowercase();
        let es = malus_de_common::is_spanish_locale();
        let (items, display) = if let Ok(conn) = crate::db::open_db() {
            let paths = crate::db::get_files_by_tag(&conn, tag_name);
            let mut items = Vec::new();
            for p in paths {
                if let Some(item) = FileItem::from_path(&p) {
                    if query.is_empty() || item.name.to_lowercase().contains(&query) {
                        items.push(item);
                    }
                }
            }
            let display = crate::db::tag_effective_label(&conn, tag_name, es);
            (items, display)
        } else {
            (Vec::new(), crate::db::tag_display_label(tag_name, es))
        };
        self.pane_title.set_label(&display);
        self.apply_items_snapshot(items);
    }

    pub fn show_recents(&self) {
        *self.virtual_folder.borrow_mut() = Some(VirtualFolder::Recents);
        self.reload_recents();
    }

    fn reload_recents(&self) {
        let query = self.state.borrow().search_query.trim().to_lowercase();
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/"));
        let search_dirs = [
            home.join("Escritorio"),
            home.join("Desktop"),
            home.join("Documentos"),
            home.join("Documents"),
            home.join("Descargas"),
            home.join("Downloads"),
            home.join("Imágenes"),
            home.join("Pictures"),
            home.join("Música"),
            home.join("Music"),
            home.join("Vídeos"),
            home.join("Videos"),
        ];
        // Ajustes > Privacidad y seguridad > Análisis y mejoras.
        let remembers = gtk4::Settings::default().is_none_or(|settings| settings.is_gtk_recent_files_enabled());
        let mut items = if remembers { crate::fs_backend::load_recent_files(&home, &search_dirs, 60) } else { Vec::new() };
        if !query.is_empty() {
            items.retain(|item| item.name.to_lowercase().contains(&query));
        }
        let title = t("branches.sidebar.recents");
        self.pane_title.set_label(title);
        self.apply_items_snapshot(items);
    }

    pub fn show_applications(&self) {
        *self.virtual_folder.borrow_mut() = Some(VirtualFolder::Applications);
        self.reload_applications();
    }

    fn reload_applications(&self) {
        let query = self.state.borrow().search_query.clone();
        let items = crate::fs_backend::load_applications_items(&query);
        let title = t("branches.sidebar.applications");
        self.pane_title.set_label(title);
        self.apply_items_snapshot(items);
    }

    pub fn toggle_tag_on_paths(&self, tag_id: &str, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        if let Ok(conn) = crate::db::open_db() {
            for path in paths {
                let _ = crate::db::toggle_file_tag(&conn, path, tag_id);
            }
        }
        self.reload();
    }

    pub fn clear_tags_on_paths(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        if let Ok(conn) = crate::db::open_db() {
            for path in paths {
                let _ = crate::db::clear_file_tags(&conn, path);
            }
        }
        self.reload();
    }
}

fn setup_drop_target<F: Fn() + 'static>(
    widget: &impl IsA<gtk4::Widget>,
    state: Rc<RefCell<AppState>>,
    on_reload: F,
) {
    let drop_target = gtk4::DropTarget::new(
        gdk::FileList::static_type(),
        gdk::DragAction::MOVE | gdk::DragAction::COPY,
    );
    drop_target.connect_enter(move |_, _, _| gdk::DragAction::MOVE);
    drop_target.connect_motion(move |_, _, _| gdk::DragAction::MOVE);
    let on_reload = Rc::new(on_reload);

    let widget_for_action = widget.as_ref().clone();
    drop_target.connect_drop(move |drop, value, _x, _y| {
        if let Ok(file_list) = value.get::<gdk::FileList>() {
            let dest_dir = state.borrow().current_path.clone();
            let paths: Vec<PathBuf> = file_list
                .files()
                .into_iter()
                .filter_map(|f| f.path())
                .filter(|src| src != &dest_dir && !(src.is_dir() && dest_dir.starts_with(src)))
                .collect();
            if paths.is_empty() {
                return false;
            }
            let is_copy = drop
                .current_drop()
                .is_some_and(|d| d.actions() == gdk::DragAction::COPY);
            let action_name = if is_copy {
                "win.copy_paths_to"
            } else {
                "win.move_paths_to"
            };
            let dest_str = dest_dir.to_string_lossy().to_string();
            let path_strs: Vec<String> = paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            if widget_for_action
                .activate_action(action_name, Some(&(dest_str, path_strs).to_variant()))
                .is_ok()
            {
                return true;
            }

            if crate::operations::move_paths_into_folder(&paths, &dest_dir) {
                on_reload();
                return true;
            }
        }
        false
    });

    widget.add_controller(drop_target);
}

impl Drop for FolderPane {
    fn drop(&mut self) {
        self.clear_directory_monitor();
    }
}

fn snapshots_equal(prev: &[FileItem], next: &[FileItem]) -> bool {
    if prev.len() != next.len() {
        return false;
    }
    prev.iter().zip(next.iter()).all(|(a, b)| {
        a.name == b.name
            && a.path == b.path
            && a.is_dir == b.is_dir
            && a.is_symlink == b.is_symlink
            && a.size == b.size
            && a.modified == b.modified
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_equal_detects_content_and_metadata_changes() {
        let mk = |name: &str, size: u64| FileItem {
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
            gicon: gio::ThemedIcon::new("text-x-generic").upcast(),
        };
        let a = vec![mk("uno.txt", 10), mk("dos.txt", 20)];
        let b = vec![mk("uno.txt", 10), mk("dos.txt", 20)];
        let c = vec![mk("uno.txt", 10), mk("dos.txt", 25)];
        let d = vec![mk("uno.txt", 10)];

        assert!(super::snapshots_equal(&a, &b));
        assert!(!super::snapshots_equal(&a, &c));
        assert!(!super::snapshots_equal(&a, &d));
    }

    #[test]
    fn history_navigation_releases_borrow_before_reload() {
        let src = include_str!("folder_pane.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_default();
        assert!(!src.contains("if let Some(prev) = self.state.borrow_mut().go_back()"));
        assert!(!src.contains("if let Some(next) = self.state.borrow_mut().go_forward()"));
        assert!(!src.contains("if let Some(parent) = self.state.borrow_mut().go_up()"));

        let state = RefCell::new(AppState::new(PathBuf::from("/tmp/a")));
        assert!(state.borrow_mut().navigate_to(PathBuf::from("/tmp/a/b")));

        let prev = state.borrow_mut().go_back();
        assert_eq!(prev, Some(PathBuf::from("/tmp/a")));
        assert!(!state.borrow().can_go_back());
        assert!(state.borrow().can_go_forward());

        let next = state.borrow_mut().go_forward();
        assert_eq!(next, Some(PathBuf::from("/tmp/a/b")));
        assert!(state.borrow().can_go_back());

        let parent = state.borrow_mut().go_up();
        assert_eq!(parent, Some(PathBuf::from("/tmp/a")));
        assert_eq!(state.borrow().current_path, PathBuf::from("/tmp/a"));
    }
}

use crate::db::LayoutMode;
use crate::state::{GroupBy, SortBy};
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DrawingArea, DropDown, GestureClick, Label,
    Orientation, Scale, Separator, Stack, StackTransitionType, Window, WindowHandle,
};
use malus_de_common::config::{
    default_bundled_wallpaper_path, malus_wallpaper_config_dir, parse_wallpaper_hex_color,
    BranchesConfig, WallpaperConfig, WallpaperMode,
};
use malus_de_common::i18n::t;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const VIEW_OPTIONS_WIDTH: i32 = 314;
const VIEW_OPTIONS_VIEW_TRANSITION_MS: u32 = 220;
const VIEW_OPTIONS_STATE_TRANSITION_MS: u32 = 140;

/// Instantánea del estado activo de la pestaña/panel de Branches para sincronizar la ventana
/// «Opciones de visualización» en vivo.
#[derive(Clone, Debug)]
pub struct ViewOptionsSnapshot {
    pub folder_name: String,
    pub folder_path: PathBuf,
    pub view_mode: String,
    pub group_by: GroupBy,
    pub sort_by: SortBy,
    pub icon_layout_mode: LayoutMode,
    pub always_open_view: Option<String>,
}

/// Callbacks desde la ventana «Opciones de visualización» hacia `BranchesWindow`.
#[derive(Clone)]
pub struct ViewOptionsCallbacks {
    pub on_group_by: Rc<dyn Fn(GroupBy)>,
    pub on_sort_by: Rc<dyn Fn(Option<SortBy>)>,
    pub on_config_preview: Rc<dyn Fn(BranchesConfig)>,
    pub on_config_save_defaults: Rc<dyn Fn(BranchesConfig)>,
    pub on_always_open_changed: Rc<dyn Fn(PathBuf, Option<String>)>,
    pub on_closed: Rc<dyn Fn()>,
}

/// Inspector flotante «Opciones de visualización» estilo macOS Finder (⌘J), adaptable al modo
/// de visualización activo (Íconos, Lista, Columnas, Galería) y a la carpeta actual.
pub struct ViewOptionsWindow {
    window: Window,
    title_label: Label,
    content_stack: Stack,
    page_gen: Cell<u64>,
    working_cfg: Rc<RefCell<BranchesConfig>>,
    saved_cfg: Rc<RefCell<BranchesConfig>>,
    snapshot: Rc<RefCell<ViewOptionsSnapshot>>,
    callbacks: ViewOptionsCallbacks,
    closing_guard: Rc<Cell<bool>>,
}

impl ViewOptionsWindow {
    pub fn new(
        parent: &gtk4::ApplicationWindow,
        initial: ViewOptionsSnapshot,
        callbacks: ViewOptionsCallbacks,
    ) -> Rc<Self> {
        let cfg = BranchesConfig::load();
        let mut builder = Window::builder()
            .title(&initial.folder_name)
            .resizable(false)
            .default_width(VIEW_OPTIONS_WIDTH)
            .css_classes(["branches-view-options-window"]);
        if let Some(app) = parent.application() {
            builder = builder.application(&app);
        }
        let window = builder.build();

        // Barra de título compacta estilo panel utilitario de macOS (botón rojo de cierre + título centrado)
        let header_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::Fill)
            .valign(Align::Center)
            .hexpand(true)
            .css_classes(["branches-vo-header"])
            .build();

        let close_btn = Button::builder()
            .has_frame(false)
            .halign(Align::Start)
            .valign(Align::Center)
            .width_request(12)
            .height_request(12)
            .css_classes(["branches-vo-close-dot"])
            .build();
        {
            let win_c = window.downgrade();
            close_btn.connect_clicked(move |_| {
                if let Some(w) = win_c.upgrade() {
                    w.close();
                }
            });
        }

        let title_label = Label::builder()
            .label(&initial.folder_name)
            .halign(Align::Center)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["branches-vo-title"])
            .build();

        let right_spacer = GtkBox::new(Orientation::Horizontal, 0);
        right_spacer.set_size_request(12, 12);

        header_box.append(&close_btn);
        header_box.append(&title_label);
        header_box.append(&right_spacer);

        let header_handle = WindowHandle::new();
        header_handle.set_child(Some(&header_box));
        header_handle.add_css_class("branches-vo-titlebar");
        window.set_titlebar(Some(&header_handle));

        let content_stack = Stack::builder()
            .hexpand(true)
            .vexpand(false)
            .valign(Align::Start)
            .width_request(VIEW_OPTIONS_WIDTH)
            .hhomogeneous(true)
            .vhomogeneous(false)
            .interpolate_size(true)
            .transition_type(StackTransitionType::Crossfade)
            .transition_duration(VIEW_OPTIONS_VIEW_TRANSITION_MS)
            .css_classes(["branches-vo-body"])
            .build();
        content_stack.set_overflow(gtk4::Overflow::Hidden);
        content_stack.connect_transition_running_notify(|stack| {
            if !stack.is_transition_running() {
                prune_inactive_stack_pages(stack);
            }
        });
        window.set_child(Some(&content_stack));

        let closing_guard = Rc::new(Cell::new(false));
        {
            let on_closed = callbacks.on_closed.clone();
            let guard = closing_guard.clone();
            window.connect_close_request(move |_| {
                if !guard.replace(true) {
                    on_closed();
                }
                glib::Propagation::Proceed
            });
        }

        let this = Rc::new(Self {
            window,
            title_label,
            content_stack,
            page_gen: Cell::new(0),
            working_cfg: Rc::new(RefCell::new(cfg.clone())),
            saved_cfg: Rc::new(RefCell::new(cfg)),
            snapshot: Rc::new(RefCell::new(initial)),
            callbacks,
            closing_guard,
        });

        this.rebuild_body(0);
        this
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn close(&self) {
        if !self.closing_guard.replace(true) {
            (self.callbacks.on_closed)();
        }
        self.window.close();
    }

    /// Actualiza la ventana en vivo cuando cambia la carpeta, la vista o el orden/agrupación.
    pub fn refresh(self: &Rc<Self>, next: ViewOptionsSnapshot) {
        self.title_label.set_label(&next.folder_name);
        self.window.set_title(Some(&next.folder_name));
        let prev_mode = self.snapshot.borrow().view_mode.clone();
        let prev_path = self.snapshot.borrow().folder_path.clone();
        let prev_group = self.snapshot.borrow().group_by;
        let prev_sort = self.snapshot.borrow().sort_by;
        let prev_layout = self.snapshot.borrow().icon_layout_mode;
        let prev_always = self.snapshot.borrow().always_open_view.clone();

        *self.snapshot.borrow_mut() = next.clone();

        if prev_mode != next.view_mode {
            self.rebuild_body(VIEW_OPTIONS_VIEW_TRANSITION_MS);
        } else if prev_path != next.folder_path
            || prev_group != next.group_by
            || prev_sort != next.sort_by
            || prev_layout != next.icon_layout_mode
            || prev_always != next.always_open_view
        {
            self.rebuild_body(VIEW_OPTIONS_STATE_TRANSITION_MS);
        }
    }

    fn apply_cfg_change(
        self: &Rc<Self>,
        save_immediately: bool,
        defaults_btn: Option<&Button>,
        mutator: impl FnOnce(&mut BranchesConfig),
    ) {
        let updated = {
            let mut cfg = self.working_cfg.borrow_mut();
            mutator(&mut cfg);
            cfg.clone()
        };
        if save_immediately {
            let _ = updated.save();
            *self.saved_cfg.borrow_mut() = updated.clone();
        }
        (self.callbacks.on_config_preview)(updated.clone());
        if let Some(btn) = defaults_btn {
            btn.set_sensitive(*self.saved_cfg.borrow() != updated);
        }
    }

    fn rebuild_body(self: &Rc<Self>, animate_duration_ms: u32) {
        let page = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(0)
            .hexpand(true)
            .vexpand(false)
            .valign(Align::Start)
            .css_classes(["branches-vo-page"])
            .build();

        let snap = self.snapshot.borrow().clone();
        match snap.view_mode.as_str() {
            "list" => self.build_list_view_body(&page, &snap),
            "columns" => self.build_columns_view_body(&page, &snap),
            "gallery" => self.build_gallery_view_body(&page, &snap),
            _ => self.build_icons_view_body(&page, &snap),
        }

        let gen = self.page_gen.get().wrapping_add(1);
        self.page_gen.set(gen);
        let name = format!("vo-page-{gen}");
        self.content_stack.add_named(&page, Some(&name));

        if animate_duration_ms > 0 && self.content_stack.visible_child().is_some() {
            self.content_stack
                .set_transition_type(StackTransitionType::Crossfade);
            self.content_stack
                .set_transition_duration(animate_duration_ms);
            self.content_stack.set_visible_child(&page);
        } else {
            self.content_stack
                .set_transition_type(StackTransitionType::None);
            self.content_stack.set_transition_duration(0);
            self.content_stack.set_visible_child(&page);
            prune_inactive_stack_pages(&self.content_stack);
        }
    }

    fn append_divider(page: &GtkBox) {
        let sep = Separator::new(Orientation::Horizontal);
        sep.add_css_class("branches-vo-divider");
        page.append(&sep);
    }

    fn append_top_view_checkboxes(
        self: &Rc<Self>,
        page: &GtkBox,
        snap: &ViewOptionsSnapshot,
        mode_id: &'static str,
        always_key: &str,
        browse_key: &str,
    ) {
        let sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(5)
            .css_classes(["branches-vo-section"])
            .build();

        let is_always = snap.always_open_view.as_deref() == Some(mode_id);
        let chk_always = CheckButton::builder()
            .label(t(always_key))
            .active(is_always)
            .css_classes(["branches-vo-check"])
            .build();
        {
            let on_always = self.callbacks.on_always_open_changed.clone();
            let folder = snap.folder_path.clone();
            let snap_ref = self.snapshot.clone();
            chk_always.connect_toggled(move |cb| {
                let next_val = if cb.is_active() {
                    Some(mode_id.to_string())
                } else {
                    None
                };
                snap_ref.borrow_mut().always_open_view = next_val.clone();
                on_always(folder.clone(), next_val);
            });
        }

        let is_browse = self.working_cfg.borrow().browse_in_view_mode == mode_id;
        let chk_browse = CheckButton::builder()
            .label(t(browse_key))
            .active(is_browse)
            .margin_start(14)
            .css_classes(["branches-vo-check"])
            .build();
        {
            let this = self.clone();
            chk_browse.connect_toggled(move |cb| {
                let val = if cb.is_active() {
                    mode_id.to_string()
                } else {
                    String::new()
                };
                this.apply_cfg_change(true, None, move |c| {
                    c.browse_in_view_mode = val;
                });
            });
        }

        sec.append(&chk_always);
        sec.append(&chk_browse);
        page.append(&sec);
    }

    fn append_group_and_sort_section(
        self: &Rc<Self>,
        page: &GtkBox,
        snap: &ViewOptionsSnapshot,
        include_group: bool,
        allow_sort_none: bool,
    ) {
        let sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(7)
            .css_classes(["branches-vo-section"])
            .build();

        if include_group {
            let group_options: [(GroupBy, &'static str); 10] = [
                (GroupBy::None, "branches.menu.group_none"),
                (GroupBy::Name, "branches.menu.sort_name"),
                (GroupBy::Kind, "branches.menu.sort_kind"),
                (GroupBy::Application, "branches.menu.sort_application"),
                (
                    GroupBy::DateLastOpened,
                    "branches.menu.sort_date_last_opened",
                ),
                (GroupBy::DateAdded, "branches.menu.sort_date_added"),
                (GroupBy::DateModified, "branches.menu.sort_date_modified"),
                (GroupBy::DateCreated, "branches.menu.sort_date_created"),
                (GroupBy::Size, "branches.menu.sort_size"),
                (GroupBy::Tags, "branches.menu.sort_tags"),
            ];
            let labels: Vec<&str> = group_options.iter().map(|(_, k)| t(k)).collect();
            let dd = DropDown::from_strings(&labels);
            malus_de_ui::dropdown::style(&dd);
            dd.add_css_class("branches-vo-dropdown");
            dd.set_hexpand(true);
            if let Some(pos) = group_options.iter().position(|(g, _)| *g == snap.group_by) {
                dd.set_selected(pos as u32);
            }
            {
                let on_gb = self.callbacks.on_group_by.clone();
                let snap_ref = self.snapshot.clone();
                let ids: Vec<GroupBy> = group_options.iter().map(|(g, _)| *g).collect();
                dd.connect_selected_notify(move |d| {
                    if let Some(&gb) = ids.get(d.selected() as usize) {
                        snap_ref.borrow_mut().group_by = gb;
                        on_gb(gb);
                    }
                });
            }
            sec.append(&make_labeled_control_row(t("branches.view_options.group_by"), &dd));
        }

        let mut sort_options: Vec<(Option<SortBy>, &'static str)> = Vec::new();
        if allow_sort_none {
            sort_options.push((None, "branches.menu.group_none"));
        }
        sort_options.extend_from_slice(&[
            (Some(SortBy::Name), "branches.menu.sort_name"),
            (Some(SortBy::Kind), "branches.menu.sort_kind"),
            (
                Some(SortBy::DateLastOpened),
                "branches.menu.sort_date_last_opened",
            ),
            (Some(SortBy::DateAdded), "branches.menu.sort_date_added"),
            (
                Some(SortBy::DateModified),
                "branches.menu.sort_date_modified",
            ),
            (
                Some(SortBy::DateCreated),
                "branches.menu.sort_date_created",
            ),
            (Some(SortBy::Size), "branches.menu.sort_size"),
            (Some(SortBy::Tags), "branches.menu.sort_tags"),
        ]);
        let sort_labels: Vec<&str> = sort_options.iter().map(|(_, k)| t(k)).collect();
        let sort_dd = DropDown::from_strings(&sort_labels);
        malus_de_ui::dropdown::style(&sort_dd);
        sort_dd.add_css_class("branches-vo-dropdown");
        sort_dd.set_hexpand(true);
        let active_sort = if allow_sort_none && snap.icon_layout_mode == LayoutMode::Freeform {
            None
        } else {
            Some(snap.sort_by)
        };
        if let Some(pos) = sort_options.iter().position(|(s, _)| *s == active_sort) {
            sort_dd.set_selected(pos as u32);
        }
        {
            let on_sb = self.callbacks.on_sort_by.clone();
            let snap_ref = self.snapshot.clone();
            let ids: Vec<Option<SortBy>> = sort_options.iter().map(|(s, _)| *s).collect();
            sort_dd.connect_selected_notify(move |d| {
                if let Some(&sb) = ids.get(d.selected() as usize) {
                    if let Some(real_sb) = sb {
                        snap_ref.borrow_mut().sort_by = real_sb;
                        snap_ref.borrow_mut().icon_layout_mode = LayoutMode::Auto;
                    } else {
                        snap_ref.borrow_mut().icon_layout_mode = LayoutMode::Freeform;
                    }
                    on_sb(sb);
                }
            });
        }
        sec.append(&make_labeled_control_row(
            t("branches.view_options.sort_by"),
            &sort_dd,
        ));
        page.append(&sec);
    }

    fn make_defaults_footer(self: &Rc<Self>) -> Button {
        let btn = Button::builder()
            .label(t("branches.view_options.use_as_defaults"))
            .halign(Align::Center)
            .valign(Align::Center)
            .sensitive(*self.working_cfg.borrow() != *self.saved_cfg.borrow())
            .css_classes(["branches-vo-defaults-btn"])
            .build();
        let this = self.clone();
        let btn_c = btn.clone();
        btn.connect_clicked(move |_| {
            let current = this.working_cfg.borrow().clone();
            *this.saved_cfg.borrow_mut() = current.clone();
            (this.callbacks.on_config_save_defaults)(current);
            btn_c.set_sensitive(false);
        });
        btn
    }

    fn append_defaults_footer(page: &GtkBox, btn: &Button) {
        let footer = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .hexpand(true)
            .css_classes(["branches-vo-footer"])
            .build();
        btn.set_hexpand(true);
        btn.set_halign(Align::Center);
        footer.append(btn);
        page.append(&footer);
    }

    fn build_icons_view_body(self: &Rc<Self>, page: &GtkBox, snap: &ViewOptionsSnapshot) {
        let cfg = self.working_cfg.borrow().clone();
        let defaults_btn = self.make_defaults_footer();

        self.append_top_view_checkboxes(
            page,
            snap,
            "icons",
            "branches.view_options.always_open_icons",
            "branches.view_options.browse_icons",
        );
        Self::append_divider(page);
        self.append_group_and_sort_section(page, snap, true, true);
        Self::append_divider(page);

        // Sección: Tamaño de íconos + Espaciado de la cuadrícula
        let sliders_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .css_classes(["branches-vo-section"])
            .build();

        // 1) Tamaño de íconos: 64×64
        {
            let block = GtkBox::new(Orientation::Vertical, 4);
            let top = GtkBox::new(Orientation::Horizontal, 8);
            top.append(
                &Label::builder()
                    .label(t("branches.view_options.icon_size"))
                    .halign(Align::Start)
                    .css_classes(["branches-vo-label"])
                    .build(),
            );
            let sz = cfg.clamped_icon_size();
            let val_lbl = Label::builder()
                .label(format!("{sz}×{sz}"))
                .halign(Align::Start)
                .css_classes(["branches-vo-value"])
                .build();
            top.append(&val_lbl);
            block.append(&top);

            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.append(&create_doc_icon_glyph(14, 17));
            let scale = Scale::with_range(
                Orientation::Horizontal,
                BranchesConfig::MIN_ICON_SIZE as f64,
                BranchesConfig::MAX_ICON_SIZE as f64,
                4.0,
            );
            malus_de_ui::range::style(&scale);
            scale.set_value(sz as f64);
            scale.set_draw_value(false);
            scale.set_hexpand(true);
            scale.add_css_class("branches-vo-slider");
            for mark in [32.0, 48.0, 64.0, 80.0, 96.0, 112.0, 128.0] {
                scale.add_mark(mark, gtk4::PositionType::Bottom, None);
            }
            {
                let this = self.clone();
                let val_c = val_lbl.clone();
                let def_c = defaults_btn.clone();
                scale.connect_value_changed(move |s| {
                    let v = (s.value() / 4.0).round() as u32 * 4;
                    let v = v.clamp(BranchesConfig::MIN_ICON_SIZE, BranchesConfig::MAX_ICON_SIZE);
                    val_c.set_label(&format!("{v}×{v}"));
                    this.apply_cfg_change(false, Some(&def_c), move |c| {
                        c.icon_size = v;
                    });
                });
            }
            row.append(&scale);
            row.append(&create_doc_icon_glyph(22, 27));
            block.append(&row);
            sliders_sec.append(&block);
        }

        // 2) Espaciado de la cuadrícula
        {
            let block = GtkBox::new(Orientation::Vertical, 4);
            block.append(
                &Label::builder()
                    .label(t("branches.view_options.grid_spacing"))
                    .halign(Align::Start)
                    .css_classes(["branches-vo-label"])
                    .build(),
            );
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.append(&create_grid_glyph(2, 16));
            let scale = Scale::with_range(
                Orientation::Horizontal,
                BranchesConfig::MIN_GRID_SPACING as f64,
                BranchesConfig::MAX_GRID_SPACING as f64,
                2.0,
            );
            malus_de_ui::range::style(&scale);
            scale.set_value(cfg.clamped_grid_spacing() as f64);
            scale.set_draw_value(false);
            scale.set_hexpand(true);
            scale.add_css_class("branches-vo-slider");
            for mark in [0.0, 8.0, 16.0, 24.0, 32.0, 40.0, 48.0] {
                scale.add_mark(mark, gtk4::PositionType::Bottom, None);
            }
            {
                let this = self.clone();
                let def_c = defaults_btn.clone();
                scale.connect_value_changed(move |s| {
                    let v = (s.value().round() as u32)
                        .clamp(BranchesConfig::MIN_GRID_SPACING, BranchesConfig::MAX_GRID_SPACING);
                    this.apply_cfg_change(false, Some(&def_c), move |c| {
                        c.grid_spacing = v;
                    });
                });
            }
            row.append(&scale);
            row.append(&create_grid_glyph(3, 22));
            block.append(&row);
            sliders_sec.append(&block);
        }
        page.append(&sliders_sec);
        Self::append_divider(page);

        // Sección: Tamaño del texto + Posición de la etiqueta
        let text_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .css_classes(["branches-vo-section"])
            .build();
        {
            let text_dd = make_text_size_dropdown(cfg.text_size);
            let this = self.clone();
            let def_c = defaults_btn.clone();
            text_dd.connect_selected_notify(move |d| {
                let sz = 10 + d.selected();
                this.apply_cfg_change(false, Some(&def_c), move |c| {
                    c.text_size = sz.clamp(10, 16);
                });
            });
            text_sec.append(&make_compact_dropdown_row(
                t("branches.view_options.text_size"),
                &text_dd,
            ));
        }
        {
            let pos_block = GtkBox::new(Orientation::Vertical, 6);
            pos_block.append(
                &Label::builder()
                    .label(t("branches.view_options.label_position"))
                    .halign(Align::Start)
                    .css_classes(["branches-vo-label"])
                    .build(),
            );
            let radio_row = GtkBox::new(Orientation::Horizontal, 16);
            let rb_bottom = CheckButton::builder()
                .label(t("branches.view_options.label_bottom"))
                .active(cfg.icon_label_position != "right")
                .css_classes(["branches-vo-radio"])
                .build();
            let rb_right = CheckButton::builder()
                .label(t("branches.view_options.label_right"))
                .group(&rb_bottom)
                .active(cfg.icon_label_position == "right")
                .css_classes(["branches-vo-radio"])
                .build();
            {
                let this = self.clone();
                let def_c = defaults_btn.clone();
                rb_bottom.connect_toggled(move |rb| {
                    if rb.is_active() {
                        this.apply_cfg_change(false, Some(&def_c), |c| {
                            c.icon_label_position = "bottom".to_string();
                        });
                    }
                });
            }
            {
                let this = self.clone();
                let def_c = defaults_btn.clone();
                rb_right.connect_toggled(move |rb| {
                    if rb.is_active() {
                        this.apply_cfg_change(false, Some(&def_c), |c| {
                            c.icon_label_position = "right".to_string();
                        });
                    }
                });
            }
            radio_row.append(&rb_bottom);
            radio_row.append(&rb_right);
            pos_block.append(&radio_row);
            text_sec.append(&pos_block);
        }
        page.append(&text_sec);
        Self::append_divider(page);

        // Sección: Mostrar información + Mostrar ícono de vista previa
        let toggles_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .css_classes(["branches-vo-section"])
            .build();
        {
            let chk_info = CheckButton::builder()
                .label(t("branches.view_options.show_item_info"))
                .active(cfg.show_item_info)
                .css_classes(["branches-vo-check"])
                .build();
            let this = self.clone();
            let def_c = defaults_btn.clone();
            chk_info.connect_toggled(move |cb| {
                let on = cb.is_active();
                this.apply_cfg_change(false, Some(&def_c), move |c| {
                    c.show_item_info = on;
                });
            });
            toggles_sec.append(&chk_info);

            let chk_prev = CheckButton::builder()
                .label(t("branches.view_options.show_icon_preview"))
                .active(cfg.icon_show_preview)
                .css_classes(["branches-vo-check"])
                .build();
            let this2 = self.clone();
            let def_c2 = defaults_btn.clone();
            chk_prev.connect_toggled(move |cb| {
                let on = cb.is_active();
                this2.apply_cfg_change(false, Some(&def_c2), move |c| {
                    c.icon_show_preview = on;
                });
            });
            toggles_sec.append(&chk_prev);
        }
        page.append(&toggles_sec);
        Self::append_divider(page);

        // Sección: Fondo (Predeterminado / Color / Imagen)
        let bg_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .css_classes(["branches-vo-section"])
            .build();
        bg_sec.append(
            &Label::builder()
                .label(t("branches.view_options.background"))
                .halign(Align::Start)
                .css_classes(["branches-vo-label"])
                .build(),
        );

        let rb_default = CheckButton::builder()
            .label(t("branches.view_options.bg_default"))
            .active(cfg.icon_bg_mode != "color" && cfg.icon_bg_mode != "image")
            .css_classes(["branches-vo-radio"])
            .build();
        let rb_color = CheckButton::builder()
            .label(t("branches.view_options.bg_color"))
            .group(&rb_default)
            .active(cfg.icon_bg_mode == "color")
            .css_classes(["branches-vo-radio"])
            .build();
        let rb_image = CheckButton::builder()
            .label(t("branches.view_options.bg_image"))
            .group(&rb_default)
            .active(cfg.icon_bg_mode == "image")
            .css_classes(["branches-vo-radio"])
            .build();

        // Botón selector de color (visible cuando Color está seleccionado)
        let color_swatch = DrawingArea::builder()
            .content_width(28)
            .content_height(18)
            .valign(Align::Center)
            .build();
        {
            let working = self.working_cfg.clone();
            color_swatch.set_draw_func(move |_, cr, w, h| {
                let hex = working.borrow().icon_bg_color.clone();
                let (r, g, b) = parse_hex_color(&hex);
                let _ = cr.save();
                cr.translate(0.5, 0.5);
                crate::app_window::squircle_path(cr, w as f64 - 1.0, h as f64 - 1.0, 4.0);
                cr.set_source_rgb(r, g, b);
                let _ = cr.fill_preserve();
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.25);
                cr.set_line_width(1.0);
                let _ = cr.stroke();
                let _ = cr.restore();
            });
        }
        let color_btn = Button::builder()
            .child(&color_swatch)
            .has_frame(false)
            .valign(Align::Center)
            .visible(cfg.icon_bg_mode == "color")
            .css_classes(["branches-vo-swatch-btn"])
            .build();
        {
            let this = self.clone();
            let sw = color_swatch.clone();
            let def_c = defaults_btn.clone();
            color_btn.connect_clicked(move |_| {
                let dlg = gtk4::ColorDialog::builder().with_alpha(false).build();
                let hex = this.working_cfg.borrow().icon_bg_color.clone();
                let (r, g, b) = parse_hex_color(&hex);
                let initial = gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0);
                let this2 = this.clone();
                let sw2 = sw.clone();
                let def_c2 = def_c.clone();
                dlg.choose_rgba(
                    Some(&this.window),
                    Some(&initial),
                    gio::Cancellable::NONE,
                    move |res| {
                        if let Ok(rgba) = res {
                            let hex_out = format!(
                                "#{:02x}{:02x}{:02x}",
                                (rgba.red() * 255.0).round() as u8,
                                (rgba.green() * 255.0).round() as u8,
                                (rgba.blue() * 255.0).round() as u8
                            );
                            this2.apply_cfg_change(false, Some(&def_c2), move |c| {
                                c.icon_bg_mode = "color".to_string();
                                c.icon_bg_color = hex_out;
                            });
                            sw2.queue_draw();
                        }
                    },
                );
            });
        }

        // Botón selector de imagen (visible cuando Imagen está seleccionado)
        let img_btn = Button::builder()
            .label(t("branches.view_options.bg_choose_image"))
            .valign(Align::Center)
            .visible(cfg.icon_bg_mode == "image")
            .css_classes(["branches-vo-mini-btn"])
            .build();
        {
            let this = self.clone();
            let def_c = defaults_btn.clone();
            img_btn.connect_clicked(move |_| {
                let request = malus_de_common::file_chooser::ChooserRequest::open(t(
                    "branches.view_options.bg_choose_image",
                ))
                .filter(
                    if malus_de_common::is_spanish_locale() { "Imágenes" } else { "Images" },
                    &[(1, "image/*")],
                );
                let this2 = this.clone();
                let def_c2 = def_c.clone();
                malus_de_common::file_chooser::choose(Some(this.window.upcast_ref()), request, move |paths| {
                    if let Some(path) = paths.into_iter().next() {
                        let p_str = path.to_string_lossy().to_string();
                        this2.apply_cfg_change(false, Some(&def_c2), move |c| {
                            c.icon_bg_mode = "image".to_string();
                            c.icon_bg_image = p_str;
                        });
                    }
                });
            });
        }

        {
            let this = self.clone();
            let cb_c = color_btn.clone();
            let ib_c = img_btn.clone();
            let def_c = defaults_btn.clone();
            rb_default.connect_toggled(move |rb| {
                if rb.is_active() {
                    cb_c.set_visible(false);
                    ib_c.set_visible(false);
                    this.apply_cfg_change(false, Some(&def_c), |c| {
                        c.icon_bg_mode = "default".to_string();
                    });
                }
            });
        }
        {
            let this = self.clone();
            let cb_c = color_btn.clone();
            let ib_c = img_btn.clone();
            let def_c = defaults_btn.clone();
            rb_color.connect_toggled(move |rb| {
                if rb.is_active() {
                    cb_c.set_visible(true);
                    ib_c.set_visible(false);
                    this.apply_cfg_change(false, Some(&def_c), |c| {
                        c.icon_bg_mode = "color".to_string();
                    });
                }
            });
        }
        {
            let this = self.clone();
            let cb_c = color_btn.clone();
            let ib_c = img_btn.clone();
            let def_c = defaults_btn.clone();
            rb_image.connect_toggled(move |rb| {
                if rb.is_active() {
                    cb_c.set_visible(false);
                    ib_c.set_visible(true);
                    this.apply_cfg_change(false, Some(&def_c), |c| {
                        c.icon_bg_mode = "image".to_string();
                    });
                }
            });
        }

        let color_row = GtkBox::new(Orientation::Horizontal, 10);
        color_row.append(&rb_color);
        color_row.append(&color_btn);

        let image_row = GtkBox::new(Orientation::Horizontal, 10);
        image_row.append(&rb_image);
        image_row.append(&img_btn);

        bg_sec.append(&rb_default);
        bg_sec.append(&color_row);
        bg_sec.append(&image_row);
        page.append(&bg_sec);
        Self::append_divider(page);
        Self::append_defaults_footer(page, &defaults_btn);
    }

    fn build_list_view_body(self: &Rc<Self>, page: &GtkBox, snap: &ViewOptionsSnapshot) {
        let cfg = self.working_cfg.borrow().clone();
        let defaults_btn = self.make_defaults_footer();

        self.append_top_view_checkboxes(
            page,
            snap,
            "list",
            "branches.view_options.always_open_list",
            "branches.view_options.browse_list",
        );
        Self::append_divider(page);
        self.append_group_and_sort_section(page, snap, true, false);
        Self::append_divider(page);

        // Sección: Tamaño de íconos (Pequeño / Grande) + Tamaño del texto + Mostrar columnas
        let cols_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .css_classes(["branches-vo-section"])
            .build();

        // Selector visual de tamaño de íconos en lista (18 px vs 32 px)
        {
            let row = GtkBox::new(Orientation::Horizontal, 12);
            row.append(
                &Label::builder()
                    .label(t("branches.view_options.icon_size"))
                    .halign(Align::Start)
                    .valign(Align::Center)
                    .css_classes(["branches-vo-label"])
                    .build(),
            );

            let is_large = cfg.clamped_list_icon_size() >= 26;
            let rb_small = CheckButton::builder()
                .active(!is_large)
                .halign(Align::Center)
                .css_classes(["branches-vo-radio", "no-label"])
                .build();
            let rb_large = CheckButton::builder()
                .group(&rb_small)
                .active(is_large)
                .halign(Align::Center)
                .css_classes(["branches-vo-radio", "no-label"])
                .build();

            let small_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .halign(Align::Center)
                .valign(Align::End)
                .margin_start(8)
                .build();
            let small_glyph = create_doc_icon_glyph(16, 20);
            attach_click_to_activate(&small_glyph, &rb_small);
            small_col.append(&small_glyph);
            small_col.append(&rb_small);

            let large_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(4)
                .halign(Align::Center)
                .valign(Align::End)
                .margin_start(10)
                .build();
            let large_glyph = create_doc_icon_glyph(26, 32);
            attach_click_to_activate(&large_glyph, &rb_large);
            large_col.append(&large_glyph);
            large_col.append(&rb_large);

            {
                let this = self.clone();
                let def_c = defaults_btn.clone();
                rb_small.connect_toggled(move |rb| {
                    if rb.is_active() {
                        this.apply_cfg_change(false, Some(&def_c), |c| {
                            c.list_icon_size = 18;
                        });
                    }
                });
            }
            {
                let this = self.clone();
                let def_c = defaults_btn.clone();
                rb_large.connect_toggled(move |rb| {
                    if rb.is_active() {
                        this.apply_cfg_change(false, Some(&def_c), |c| {
                            c.list_icon_size = 32;
                        });
                    }
                });
            }

            row.append(&small_col);
            row.append(&large_col);
            cols_sec.append(&row);
        }

        // Tamaño del texto
        {
            let text_dd = make_text_size_dropdown(cfg.list_text_size);
            let this = self.clone();
            let def_c = defaults_btn.clone();
            text_dd.connect_selected_notify(move |d| {
                let sz = (10 + d.selected()).clamp(10, 16);
                this.apply_cfg_change(false, Some(&def_c), move |c| {
                    c.list_text_size = sz;
                });
            });
            cols_sec.append(&make_compact_dropdown_row(
                t("branches.view_options.text_size"),
                &text_dd,
            ));
        }

        // Mostrar columnas
        {
            let col_box = GtkBox::new(Orientation::Vertical, 5);
            col_box.append(
                &Label::builder()
                    .label(t("branches.view_options.show_columns"))
                    .halign(Align::Start)
                    .css_classes(["branches-vo-label"])
                    .build(),
            );

            let add_col_check =
                |key: &str, active: bool, setter: fn(&mut BranchesConfig, bool)| {
                    let cb = CheckButton::builder()
                        .label(t(key))
                        .active(active)
                        .css_classes(["branches-vo-check"])
                        .build();
                    let this = self.clone();
                    let def_c = defaults_btn.clone();
                    cb.connect_toggled(move |c| {
                        let on = c.is_active();
                        this.apply_cfg_change(false, Some(&def_c), move |cfg| setter(cfg, on));
                    });
                    col_box.append(&cb);
                };

            add_col_check(
                "branches.view_options.col_date_modified",
                cfg.list_col_date_modified,
                |c, v| c.list_col_date_modified = v,
            );
            add_col_check(
                "branches.view_options.col_date_created",
                cfg.list_col_date_created,
                |c, v| c.list_col_date_created = v,
            );
            add_col_check(
                "branches.view_options.col_date_last_opened",
                cfg.list_col_date_last_opened,
                |c, v| c.list_col_date_last_opened = v,
            );
            add_col_check(
                "branches.view_options.col_date_added",
                cfg.list_col_date_added,
                |c, v| c.list_col_date_added = v,
            );
            add_col_check("branches.view_options.col_size", cfg.list_col_size, |c, v| {
                c.list_col_size = v
            });
            add_col_check("branches.view_options.col_kind", cfg.list_col_kind, |c, v| {
                c.list_col_kind = v
            });
            add_col_check("branches.view_options.col_tags", cfg.list_col_tags, |c, v| {
                c.list_col_tags = v
            });
            cols_sec.append(&col_box);
        }
        page.append(&cols_sec);
        Self::append_divider(page);

        // Sección: Usar fechas relativas / Calcular todos los tamaños / Mostrar ícono de vista previa
        let extra_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .css_classes(["branches-vo-section"])
            .build();
        let add_list_toggle = |key: &str, active: bool, setter: fn(&mut BranchesConfig, bool)| {
            let cb = CheckButton::builder()
                .label(t(key))
                .active(active)
                .css_classes(["branches-vo-check"])
                .build();
            let this = self.clone();
            let def_c = defaults_btn.clone();
            cb.connect_toggled(move |c| {
                let on = c.is_active();
                this.apply_cfg_change(false, Some(&def_c), move |cfg| setter(cfg, on));
            });
            extra_sec.append(&cb);
        };
        add_list_toggle(
            "branches.view_options.use_relative_dates",
            cfg.list_use_relative_dates,
            |c, v| c.list_use_relative_dates = v,
        );
        add_list_toggle(
            "branches.view_options.calculate_all_sizes",
            cfg.list_calculate_all_sizes,
            |c, v| c.list_calculate_all_sizes = v,
        );
        add_list_toggle(
            "branches.view_options.show_icon_preview",
            cfg.list_show_icon_preview,
            |c, v| c.list_show_icon_preview = v,
        );
        page.append(&extra_sec);
        Self::append_divider(page);
        Self::append_defaults_footer(page, &defaults_btn);
    }

    fn build_columns_view_body(self: &Rc<Self>, page: &GtkBox, snap: &ViewOptionsSnapshot) {
        let cfg = self.working_cfg.borrow().clone();

        self.append_top_view_checkboxes(
            page,
            snap,
            "columns",
            "branches.view_options.always_open_columns",
            "branches.view_options.browse_columns",
        );
        Self::append_divider(page);
        self.append_group_and_sort_section(page, snap, true, false);
        Self::append_divider(page);

        let sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(8)
            .css_classes(["branches-vo-section", "branches-vo-section-bottom"])
            .build();

        let text_dd = make_text_size_dropdown(cfg.column_text_size);
        {
            let this = self.clone();
            text_dd.connect_selected_notify(move |d| {
                let sz = (10 + d.selected()).clamp(10, 16);
                this.apply_cfg_change(true, None, move |c| {
                    c.column_text_size = sz;
                });
            });
        }
        sec.append(&make_compact_dropdown_row(
            t("branches.view_options.text_size"),
            &text_dd,
        ));

        let add_col_toggle = |key: &str, active: bool, setter: fn(&mut BranchesConfig, bool)| {
            let cb = CheckButton::builder()
                .label(t(key))
                .active(active)
                .css_classes(["branches-vo-check"])
                .build();
            let this = self.clone();
            cb.connect_toggled(move |c| {
                let on = c.is_active();
                this.apply_cfg_change(true, None, move |cfg| setter(cfg, on));
            });
            sec.append(&cb);
        };

        add_col_toggle(
            "branches.view_options.show_icons",
            cfg.column_show_icons,
            |c, v| c.column_show_icons = v,
        );
        add_col_toggle(
            "branches.view_options.show_icon_preview",
            cfg.column_show_icon_preview,
            |c, v| c.column_show_icon_preview = v,
        );
        add_col_toggle(
            "branches.view_options.show_preview_column",
            cfg.column_show_preview_column,
            |c, v| c.column_show_preview_column = v,
        );
        add_col_toggle(
            "branches.view_options.auto_resize_columns",
            cfg.column_auto_resize,
            |c, v| c.column_auto_resize = v,
        );
        page.append(&sec);
    }

    fn build_gallery_view_body(self: &Rc<Self>, page: &GtkBox, snap: &ViewOptionsSnapshot) {
        let cfg = self.working_cfg.borrow().clone();
        let defaults_btn = self.make_defaults_footer();

        self.append_top_view_checkboxes(
            page,
            snap,
            "gallery",
            "branches.view_options.always_open_gallery",
            "branches.view_options.browse_gallery",
        );
        Self::append_divider(page);
        self.append_group_and_sort_section(page, snap, false, false);
        Self::append_divider(page);

        // Sección: Tamaño de miniatura (3 tarjetas visuales: pequeño / mediano / grande)
        let thumb_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(10)
            .css_classes(["branches-vo-section"])
            .build();
        thumb_sec.append(
            &Label::builder()
                .label(t("branches.view_options.thumbnail_size"))
                .halign(Align::Start)
                .css_classes(["branches-vo-label"])
                .build(),
        );

        let cards_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(22)
            .halign(Align::Center)
            .build();

        let rb_small = CheckButton::builder()
            .active(cfg.gallery_thumb_size == "small")
            .halign(Align::Center)
            .css_classes(["branches-vo-radio", "no-label"])
            .build();
        let rb_medium = CheckButton::builder()
            .group(&rb_small)
            .active(cfg.gallery_thumb_size != "small" && cfg.gallery_thumb_size != "large")
            .halign(Align::Center)
            .css_classes(["branches-vo-radio", "no-label"])
            .build();
        let rb_large = CheckButton::builder()
            .group(&rb_small)
            .active(cfg.gallery_thumb_size == "large")
            .halign(Align::Center)
            .css_classes(["branches-vo-radio", "no-label"])
            .build();

        let wallpaper_source = Rc::new(load_primary_wallpaper_thumb());

        for (size_id, w, h, rb) in [
            ("small", 34, 26, rb_small),
            ("medium", 52, 40, rb_medium),
            ("large", 70, 54, rb_large),
        ] {
            let col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(6)
                .halign(Align::Center)
                .valign(Align::End)
                .build();
            let thumb = create_wallpaper_thumb_preview(w, h, wallpaper_source.clone());
            attach_click_to_activate(&thumb, &rb);
            col.append(&thumb);
            col.append(&rb);

            let this = self.clone();
            let def_c = defaults_btn.clone();
            rb.connect_toggled(move |r| {
                if r.is_active() {
                    this.apply_cfg_change(false, Some(&def_c), move |c| {
                        c.gallery_thumb_size = size_id.to_string();
                    });
                }
            });
            cards_row.append(&col);
        }
        thumb_sec.append(&cards_row);
        page.append(&thumb_sec);
        Self::append_divider(page);

        // Sección: Mostrar columna de vista previa / ícono de vista previa / nombre de archivo
        let toggles_sec = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(6)
            .css_classes(["branches-vo-section"])
            .build();
        let add_gal_toggle = |key: &str, active: bool, setter: fn(&mut BranchesConfig, bool)| {
            let cb = CheckButton::builder()
                .label(t(key))
                .active(active)
                .css_classes(["branches-vo-check"])
                .build();
            let this = self.clone();
            let def_c = defaults_btn.clone();
            cb.connect_toggled(move |c| {
                let on = c.is_active();
                this.apply_cfg_change(false, Some(&def_c), move |cfg| setter(cfg, on));
            });
            toggles_sec.append(&cb);
        };
        add_gal_toggle(
            "branches.view_options.show_preview_column",
            cfg.gallery_show_preview_column,
            |c, v| c.gallery_show_preview_column = v,
        );
        add_gal_toggle(
            "branches.view_options.show_icon_preview",
            cfg.gallery_show_icon_preview,
            |c, v| c.gallery_show_icon_preview = v,
        );
        add_gal_toggle(
            "branches.view_options.show_filename",
            cfg.gallery_show_filename,
            |c, v| c.gallery_show_filename = v,
        );
        page.append(&toggles_sec);
        Self::append_divider(page);
        Self::append_defaults_footer(page, &defaults_btn);
    }
}

fn prune_inactive_stack_pages(stack: &Stack) {
    let visible = stack.visible_child();
    let mut to_remove = Vec::new();
    let mut child = stack.first_child();
    while let Some(w) = child {
        let next = w.next_sibling();
        if visible.as_ref() != Some(&w) {
            to_remove.push(w);
        }
        child = next;
    }
    for w in to_remove {
        stack.remove(&w);
    }
}

fn attach_click_to_activate(widget: &impl IsA<gtk4::Widget>, target: &CheckButton) {
    let click = GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    let rb = target.clone();
    click.connect_released(move |_, _, _, _| {
        rb.set_active(true);
    });
    widget.add_controller(click);
}

fn make_labeled_control_row(label: &str, control: &impl IsA<gtk4::Widget>) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lbl = Label::builder()
        .label(label)
        .halign(Align::Start)
        .xalign(0.0)
        .width_request(86)
        .css_classes(["branches-vo-label"])
        .build();
    row.append(&lbl);
    row.append(control);
    row
}

fn make_compact_dropdown_row(label: &str, dropdown: &DropDown) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 10);
    let lbl = Label::builder()
        .label(label)
        .halign(Align::Start)
        .css_classes(["branches-vo-label"])
        .build();
    row.append(&lbl);
    row.append(dropdown);
    row
}

fn make_text_size_dropdown(current: u32) -> DropDown {
    let dd = DropDown::from_strings(&["10", "11", "12", "13", "14", "15", "16"]);
    malus_de_ui::dropdown::style(&dd);
    dd.add_css_class("branches-vo-dropdown");
    dd.add_css_class("compact");
    dd.set_selected(current.clamp(10, 16) - 10);
    dd
}

fn parse_hex_color(hex: &str) -> (f64, f64, f64) {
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

/// Glifo vectorial de página doblada (pequeña o grande) para el selector de tamaño de íconos.
fn create_doc_icon_glyph(w: i32, h: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(w)
        .content_height(h)
        .valign(Align::Center)
        .halign(Align::Center)
        .build();
    area.set_draw_func(|area, cr, iw, ih| {
        let wf = iw as f64;
        let hf = ih as f64;
        let fold = (wf * 0.30).max(4.0);
        let fg = area.color();
        let _ = cr.save();
        cr.move_to(1.0, 1.0);
        cr.line_to(wf - fold - 1.0, 1.0);
        cr.line_to(wf - 1.0, fold + 1.0);
        cr.line_to(wf - 1.0, hf - 1.0);
        cr.line_to(1.0, hf - 1.0);
        cr.close_path();
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.85);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.28);
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        // Doblez superior derecho
        cr.move_to(wf - fold - 1.0, 1.0);
        cr.line_to(wf - fold - 1.0, fold + 1.0);
        cr.line_to(wf - 1.0, fold + 1.0);
        cr.close_path();
        cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.14);
        let _ = cr.fill();
        let _ = cr.restore();
    });
    area
}

/// Glifo vectorial de cuadrícula (`2×2` compacto o `3×3` amplio) para el slider de espaciado.
fn create_grid_glyph(cells: i32, size: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(Align::Center)
        .halign(Align::Center)
        .build();
    area.set_draw_func(move |area, cr, iw, ih| {
        let fg = area.color();
        let gap = 2.0;
        let n = cells as f64;
        let cell_w = ((iw as f64) - gap * (n + 1.0)) / n;
        let cell_h = ((ih as f64) - gap * (n + 1.0)) / n;
        cr.set_source_rgba(fg.red() as f64, fg.green() as f64, fg.blue() as f64, 0.55);
        cr.set_line_width(1.0);
        for r in 0..cells {
            for c in 0..cells {
                let x = gap + c as f64 * (cell_w + gap);
                let y = gap + r as f64 * (cell_h + gap);
                cr.rectangle(x + 0.5, y + 0.5, (cell_w - 1.0).max(1.0), (cell_h - 1.0).max(1.0));
                let _ = cr.stroke();
            }
        }
    });
    area
}

#[derive(Clone)]
enum WallpaperThumbSource {
    Image(gdk_pixbuf::Pixbuf),
    Color(f64, f64, f64),
    Gradient,
}

fn find_fallback_wallpaper_file() -> Option<PathBuf> {
    let dir = malus_wallpaper_config_dir();
    for ext in ["webp", "jpg", "jpeg", "png"] {
        let candidate = dir.join(format!("wallpaper.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    default_bundled_wallpaper_path()
}

fn load_primary_wallpaper_thumb() -> Option<WallpaperThumbSource> {
    let wp = WallpaperConfig::load();
    match wp.mode {
        WallpaperMode::SolidColor => {
            let (r, g, b) = parse_wallpaper_hex_color(&wp.color_hex).unwrap_or((0x4D, 0xA6, 0xC2));
            Some(WallpaperThumbSource::Color(
                r as f64 / 255.0,
                g as f64 / 255.0,
                b as f64 / 255.0,
            ))
        }
        WallpaperMode::Gradient => Some(WallpaperThumbSource::Gradient),
        WallpaperMode::DynamicPair => {
            let is_dark = libadwaita::StyleManager::default().is_dark();
            let primary = if is_dark {
                wp.dark_image_path.as_deref()
            } else {
                wp.light_image_path.as_deref()
            };
            let secondary = if is_dark {
                wp.light_image_path.as_deref()
            } else {
                wp.dark_image_path.as_deref()
            };
            let path = primary
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .or_else(|| secondary.map(PathBuf::from).filter(|p| p.is_file()))
                .or_else(find_fallback_wallpaper_file)?;
            gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 200, 150, true)
                .ok()
                .map(|pb| WallpaperThumbSource::Image(pb.apply_embedded_orientation().unwrap_or(pb)))
        }
        WallpaperMode::Image => {
            let path = wp
                .image_path
                .as_deref()
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .or_else(find_fallback_wallpaper_file)?;
            gdk_pixbuf::Pixbuf::from_file_at_scale(&path, 200, 150, true)
                .ok()
                .map(|pb| WallpaperThumbSource::Image(pb.apply_embedded_orientation().unwrap_or(pb)))
        }
    }
}

/// Miniatura del fondo de pantalla principal (con respaldo paisajístico en Cairo) para el
/// selector de «Tamaño de miniatura» en Vista como galería.
fn create_wallpaper_thumb_preview(
    w: i32,
    h: i32,
    source: Rc<Option<WallpaperThumbSource>>,
) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(w)
        .content_height(h)
        .valign(Align::End)
        .halign(Align::Center)
        .build();
    area.set_draw_func(move |_, cr, iw, ih| {
        let wf = iw as f64;
        let hf = ih as f64;
        if wf <= 2.0 || hf <= 2.0 {
            return;
        }
        let _ = cr.save();
        crate::app_window::squircle_path(cr, wf, hf, 2.5);
        cr.clip();

        match source.as_ref() {
            Some(WallpaperThumbSource::Image(pb)) => {
                let sw = pb.width().max(1) as f64;
                let sh = pb.height().max(1) as f64;
                let scale = (wf / sw).max(hf / sh);
                let ox = (wf - sw * scale) * 0.5;
                let oy = (hf - sh * scale) * 0.5;
                cr.translate(ox, oy);
                cr.scale(scale, scale);
                cr.set_source_pixbuf(pb, 0.0, 0.0);
                cr.source().set_filter(gtk4::cairo::Filter::Best);
                let _ = cr.paint();
            }
            Some(WallpaperThumbSource::Color(r, g, b)) => {
                cr.set_source_rgb(*r, *g, *b);
                let _ = cr.paint();
            }
            Some(WallpaperThumbSource::Gradient) => {
                let pat = gtk4::cairo::LinearGradient::new(0.0, 0.0, wf, hf);
                pat.add_color_stop_rgb(0.0, 0.11, 0.17, 0.38);
                pat.add_color_stop_rgb(0.5, 0.18, 0.48, 0.56);
                pat.add_color_stop_rgb(1.0, 0.40, 0.25, 0.54);
                let _ = cr.set_source(&pat);
                let _ = cr.paint();
            }
            None => {
                // Respaldo paisajístico si no hay imagen de fondo disponible
                cr.set_source_rgb(0.69, 0.78, 0.94);
                cr.rectangle(0.0, 0.0, wf, hf * 0.44);
                let _ = cr.fill();

                cr.set_source_rgb(0.18, 0.25, 0.44);
                cr.rectangle(0.0, hf * 0.44, wf, hf * 0.20);
                let _ = cr.fill();

                cr.set_source_rgb(0.84, 0.90, 0.96);
                cr.rectangle(0.0, hf * 0.64, wf, hf * 0.36);
                let _ = cr.fill();

                cr.set_source_rgb(0.24, 0.27, 0.34);
                cr.move_to(0.0, hf * 0.72);
                cr.line_to(wf * 0.28, hf * 0.58);
                cr.line_to(wf * 0.45, hf * 0.76);
                cr.line_to(0.0, hf * 0.85);
                cr.close_path();
                let _ = cr.fill();

                cr.set_source_rgb(0.55, 0.47, 0.36);
                cr.move_to(wf * 0.58, hf);
                cr.line_to(wf * 0.80, hf * 0.74);
                cr.line_to(wf, hf * 0.78);
                cr.line_to(wf, hf);
                cr.close_path();
                let _ = cr.fill();
            }
        }

        let _ = cr.restore();

        // Marco sutil
        let _ = cr.save();
        cr.translate(0.5, 0.5);
        crate::app_window::squircle_path(cr, wf - 1.0, hf - 1.0, 2.5);
        if libadwaita::StyleManager::default().is_dark() {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
        }
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let _ = cr.restore();
    });
    area
}

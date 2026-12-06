use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DragIcon, DragSource, DrawingArea, DropDown, DropTarget,
    FlowBox, GestureClick, Image, Justification, Label, Orientation, Overlay, PolicyType, Popover,
    PositionType, ScrolledWindow, SelectionMode, StringList,
};
use malus_de_common::config::BranchesConfig;
use malus_de_common::i18n::t;
use std::cell::Cell;
use std::rc::Rc;

/// Identificadores tipados de los elementos disponibles en la barra de herramientas de Branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolbarItemKind {
    BackForward,
    Title,
    Path,
    Group,
    View,
    Split,
    Action,
    Eject,
    Space,
    FlexibleSpace,
    NewFolder,
    Delete,
    Connect,
    GetInfo,
    Search,
    QuickLook,
    Share,
    Tags,
    MalusLink,
    Terminal,
    HiddenFiles,
    NewTab,
}

/// Orden en el que se presentan los elementos en la paleta de personalización (inspirado en macOS Finder).
pub const PALETTE_ITEMS: &[ToolbarItemKind] = &[
    ToolbarItemKind::BackForward,
    ToolbarItemKind::Path,
    ToolbarItemKind::Group,
    ToolbarItemKind::View,
    ToolbarItemKind::Action,
    ToolbarItemKind::Eject,
    ToolbarItemKind::Split,
    ToolbarItemKind::Space,
    ToolbarItemKind::FlexibleSpace,
    ToolbarItemKind::NewFolder,
    ToolbarItemKind::Delete,
    ToolbarItemKind::Connect,
    ToolbarItemKind::GetInfo,
    ToolbarItemKind::Search,
    ToolbarItemKind::QuickLook,
    ToolbarItemKind::Share,
    ToolbarItemKind::Tags,
    ToolbarItemKind::MalusLink,
    ToolbarItemKind::Terminal,
    ToolbarItemKind::HiddenFiles,
    ToolbarItemKind::NewTab,
];

impl ToolbarItemKind {
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "back_forward" => Some(Self::BackForward),
            "title" => Some(Self::Title),
            "path" => Some(Self::Path),
            "group" => Some(Self::Group),
            "view" => Some(Self::View),
            "split" => Some(Self::Split),
            "action" => Some(Self::Action),
            "eject" => Some(Self::Eject),
            "space" => Some(Self::Space),
            "flexible_space" => Some(Self::FlexibleSpace),
            "new_folder" => Some(Self::NewFolder),
            "delete" => Some(Self::Delete),
            "connect" => Some(Self::Connect),
            "get_info" => Some(Self::GetInfo),
            "search" => Some(Self::Search),
            "quick_look" => Some(Self::QuickLook),
            "share" => Some(Self::Share),
            "tags" => Some(Self::Tags),
            "malus_link" => Some(Self::MalusLink),
            "terminal" => Some(Self::Terminal),
            "hidden_files" => Some(Self::HiddenFiles),
            "new_tab" => Some(Self::NewTab),
            _ => None,
        }
    }

    pub const fn as_id(self) -> &'static str {
        match self {
            Self::BackForward => "back_forward",
            Self::Title => "title",
            Self::Path => "path",
            Self::Group => "group",
            Self::View => "view",
            Self::Split => "split",
            Self::Action => "action",
            Self::Eject => "eject",
            Self::Space => "space",
            Self::FlexibleSpace => "flexible_space",
            Self::NewFolder => "new_folder",
            Self::Delete => "delete",
            Self::Connect => "connect",
            Self::GetInfo => "get_info",
            Self::Search => "search",
            Self::QuickLook => "quick_look",
            Self::Share => "share",
            Self::Tags => "tags",
            Self::MalusLink => "malus_link",
            Self::Terminal => "terminal",
            Self::HiddenFiles => "hidden_files",
            Self::NewTab => "new_tab",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::BackForward => t("branches.toolbar_customizer.item_back_forward"),
            Self::Title => "",
            Self::Path => t("branches.toolbar_customizer.item_path"),
            Self::Group => t("branches.toolbar_customizer.item_group"),
            Self::View => t("branches.toolbar_customizer.item_view"),
            Self::Split => t("branches.toolbar_customizer.item_split"),
            Self::Action => t("branches.toolbar_customizer.item_action"),
            Self::Eject => t("branches.toolbar_customizer.item_eject"),
            Self::Space => t("branches.toolbar_customizer.item_space"),
            Self::FlexibleSpace => t("branches.toolbar_customizer.item_flexible_space"),
            Self::NewFolder => t("branches.toolbar_customizer.item_new_folder"),
            Self::Delete => t("branches.toolbar_customizer.item_delete"),
            Self::Connect => t("branches.toolbar_customizer.item_connect"),
            Self::GetInfo => t("branches.toolbar_customizer.item_get_info"),
            Self::Search => t("branches.toolbar_customizer.item_search"),
            Self::QuickLook => t("branches.toolbar_customizer.item_quick_look"),
            Self::Share => t("branches.toolbar_customizer.item_share"),
            Self::Tags => t("branches.toolbar_customizer.item_tags"),
            Self::MalusLink => t("branches.toolbar_customizer.item_malus_link"),
            Self::Terminal => t("branches.toolbar_customizer.item_terminal"),
            Self::HiddenFiles => t("branches.toolbar_customizer.item_hidden_files"),
            Self::NewTab => t("branches.toolbar_customizer.item_new_tab"),
        }
    }

    pub const fn icon_name(self) -> &'static str {
        match self {
            Self::BackForward => "go-previous-symbolic",
            Self::Title => "folder-symbolic",
            Self::Path => "folder-symbolic",
            Self::Group => "view-sort-ascending-symbolic",
            Self::View => "view-grid-symbolic",
            Self::Split => "sidebar-show-right-symbolic",
            Self::Action => "view-more-symbolic",
            Self::Eject => "media-eject-symbolic",
            Self::Space => "view-grid-symbolic",
            Self::FlexibleSpace => "view-grid-symbolic",
            Self::NewFolder => "folder-new-symbolic",
            Self::Delete => "user-trash-symbolic",
            Self::Connect => "network-server-symbolic",
            Self::GetInfo => "dialog-information-symbolic",
            Self::Search => "system-search-symbolic",
            Self::QuickLook => "view-reveal-symbolic",
            Self::Share => "document-send-symbolic",
            Self::Tags => "tag-symbolic",
            Self::MalusLink => "network-wireless-symbolic",
            Self::Terminal => "utilities-terminal-symbolic",
            Self::HiddenFiles => "view-conceal-symbolic",
            Self::NewTab => "tab-new-symbolic",
        }
    }

    pub const fn is_repeatable(self) -> bool {
        matches!(self, Self::Space | Self::FlexibleSpace)
    }

    pub const fn is_removable(self) -> bool {
        !matches!(self, Self::Title)
    }

    pub const fn shows_caption_in_toolbar(self) -> bool {
        !matches!(self, Self::Title | Self::Space | Self::FlexibleSpace)
    }

    /// Indica si este botón puede fundirse automáticamente en una cápsula compartida
    /// con otros botones de acción adyacentes (ej. `Compartir | Editar etiquetas | Acción` en Finder).
    pub const fn is_pill_groupable(self) -> bool {
        matches!(
            self,
            Self::Share
                | Self::Tags
                | Self::GetInfo
                | Self::Action
                | Self::Eject
                | Self::NewFolder
                | Self::Delete
                | Self::Connect
                | Self::QuickLook
                | Self::MalusLink
                | Self::Terminal
                | Self::HiddenFiles
                | Self::NewTab
        )
    }
}

/// Modo de presentación de botones en la barra de herramientas de Branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarDisplayMode {
    IconAndText,
    IconOnly,
    TextOnly,
}

impl ToolbarDisplayMode {
    pub fn from_config_str(raw: &str) -> Self {
        match raw.trim() {
            BranchesConfig::TOOLBAR_DISPLAY_ICON_AND_TEXT => Self::IconAndText,
            BranchesConfig::TOOLBAR_DISPLAY_TEXT_ONLY => Self::TextOnly,
            _ => Self::IconOnly,
        }
    }

    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::IconAndText => BranchesConfig::TOOLBAR_DISPLAY_ICON_AND_TEXT,
            Self::IconOnly => BranchesConfig::TOOLBAR_DISPLAY_ICON_ONLY,
            Self::TextOnly => BranchesConfig::TOOLBAR_DISPLAY_TEXT_ONLY,
        }
    }

    pub const fn dropdown_index(self) -> u32 {
        match self {
            Self::IconAndText => 0,
            Self::IconOnly => 1,
            Self::TextOnly => 2,
        }
    }

    pub const fn from_dropdown_index(idx: u32) -> Self {
        match idx {
            0 => Self::IconAndText,
            2 => Self::TextOnly,
            _ => Self::IconOnly,
        }
    }
}

/// Carga útil serializada para Drag & Drop durante la personalización de la barra de herramientas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolbarDragPayload {
    Add(String),
    Move(usize),
    DefaultSet,
}

impl ToolbarDragPayload {
    const PREFIX_ADD: &'static str = "branches-tb:add:";
    const PREFIX_MOVE: &'static str = "branches-tb:move:";
    const TOKEN_DEFAULT: &'static str = "branches-tb:default";

    pub fn encode(&self) -> String {
        match self {
            Self::Add(id) => format!("{}{}", Self::PREFIX_ADD, id),
            Self::Move(idx) => format!("{}{}", Self::PREFIX_MOVE, idx),
            Self::DefaultSet => Self::TOKEN_DEFAULT.to_string(),
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed == Self::TOKEN_DEFAULT {
            return Some(Self::DefaultSet);
        }
        if let Some(id) = trimmed.strip_prefix(Self::PREFIX_ADD) {
            if BranchesConfig::is_known_toolbar_item_id(id) {
                return Some(Self::Add(id.to_string()));
            }
            return None;
        }
        if let Some(idx_str) = trimmed.strip_prefix(Self::PREFIX_MOVE) {
            if let Ok(idx) = idx_str.parse::<usize>() {
                return Some(Self::Move(idx));
            }
        }
        None
    }
}

/// Inserta un elemento nuevo en `target_index`, o lo mueve si ya existía y no es repetible.
pub fn insert_or_move_item(items: &mut Vec<String>, item_id: &str, target_index: usize) -> bool {
    let Some(kind) = ToolbarItemKind::from_id(item_id) else {
        return false;
    };
    if !kind.is_repeatable() {
        if let Some(existing_idx) = items.iter().position(|id| id == item_id) {
            return move_item_index(items, existing_idx, target_index);
        }
    }
    let idx = target_index.min(items.len());
    items.insert(idx, item_id.to_string());
    true
}

/// Reordena un elemento existente de `from_index` hacia el hueco `to_index` (`0..=items.len()`).
pub fn move_item_index(items: &mut Vec<String>, from_index: usize, to_index: usize) -> bool {
    if from_index >= items.len() {
        return false;
    }
    let clamped_to = to_index.min(items.len());
    if clamped_to == from_index || clamped_to == from_index + 1 {
        return false;
    }
    let item = items.remove(from_index);
    let adjusted = if clamped_to > from_index {
        clamped_to - 1
    } else {
        clamped_to
    };
    items.insert(adjusted.min(items.len()), item);
    true
}

/// Elimina el elemento en `index` si es removible (el título de carpeta nunca se elimina).
pub fn remove_item_at(items: &mut Vec<String>, index: usize) -> bool {
    let Some(id) = items.get(index) else {
        return false;
    };
    if !ToolbarItemKind::from_id(id).is_some_and(ToolbarItemKind::is_removable) {
        return false;
    }
    items.remove(index);
    true
}

/// Indica si un elemento ya está colocado en la barra (espacios nunca se marcan como usados).
pub fn is_item_used(items: &[String], item_id: &str) -> bool {
    let Some(kind) = ToolbarItemKind::from_id(item_id) else {
        return false;
    };
    if kind.is_repeatable() {
        return false;
    }
    items.iter().any(|id| id == item_id)
}

/// Calcula el índice de inserción `0..=item_centers.len()` dado `cursor_x` y los centros X de cada ranura.
pub fn compute_drop_index(cursor_x: f64, item_centers: &[f64]) -> usize {
    for (idx, center) in item_centers.iter().enumerate() {
        if cursor_x < *center {
            return idx;
        }
    }
    item_centers.len()
}

/// Dibuja el glifo vectorial de «Espacio flexible» (`|←→|`) estilo macOS Finder.
pub fn create_flexible_space_graphic(width: i32, height: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(width)
        .content_height(height)
        .valign(Align::Center)
        .halign(Align::Center)
        .build();
    area.set_draw_func(|area, cr, w, h| {
        let color = area.color();
        cr.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            (color.alpha() as f64) * 0.70,
        );
        cr.set_line_width(1.35);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        cr.set_line_join(gtk4::cairo::LineJoin::Round);

        let wf = w as f64;
        let hf = h as f64;
        let mid_y = hf * 0.5;
        let left_x = 3.0;
        let right_x = (wf - 3.0).max(left_x + 12.0);

        // Barras verticales izquierda y derecha
        let bar_h = (hf * 0.56).clamp(10.0, 18.0);
        cr.move_to(left_x, mid_y - bar_h * 0.5);
        cr.line_to(left_x, mid_y + bar_h * 0.5);
        cr.move_to(right_x, mid_y - bar_h * 0.5);
        cr.line_to(right_x, mid_y + bar_h * 0.5);

        // Línea horizontal central
        let arrow_l = left_x + 3.5;
        let arrow_r = right_x - 3.5;
        cr.move_to(arrow_l, mid_y);
        cr.line_to(arrow_r, mid_y);

        // Punta izquierda
        cr.move_to(arrow_l + 4.0, mid_y - 3.5);
        cr.line_to(arrow_l, mid_y);
        cr.line_to(arrow_l + 4.0, mid_y + 3.5);

        // Punta derecha
        cr.move_to(arrow_r - 4.0, mid_y - 3.5);
        cr.line_to(arrow_r, mid_y);
        cr.line_to(arrow_r - 4.0, mid_y + 3.5);

        let _ = cr.stroke();
    });
    area
}

/// Construye una vista previa fiel del control para la paleta, la tira predeterminada o el icono de arrastre.
pub fn build_item_preview(kind: ToolbarItemKind, compact: bool) -> gtk4::Widget {
    let icon_px = if compact { 13 } else { 15 };
    match kind {
        ToolbarItemKind::BackForward => {
            let pill = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(if compact { 4 } else { 6 })
                .valign(Align::Center)
                .halign(Align::Center)
                .css_classes(if compact {
                    &["branches-customizer-pill", "compact"][..]
                } else {
                    &["branches-customizer-pill"][..]
                })
                .build();
            let prev = Image::from_icon_name("go-previous-symbolic");
            prev.set_pixel_size(icon_px);
            let div = GtkBox::new(Orientation::Vertical, 0);
            div.add_css_class("branches-pill-divider");
            div.set_valign(Align::Center);
            let next = Image::from_icon_name("go-next-symbolic");
            next.set_pixel_size(icon_px);
            pill.append(&prev);
            pill.append(&div);
            pill.append(&next);
            pill.upcast()
        }
        ToolbarItemKind::Path | ToolbarItemKind::Group | ToolbarItemKind::View => {
            let pill = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(2)
                .valign(Align::Center)
                .halign(Align::Center)
                .css_classes(if compact {
                    &["branches-customizer-pill", "compact"][..]
                } else {
                    &["branches-customizer-pill"][..]
                })
                .build();
            let img = Image::from_icon_name(kind.icon_name());
            img.set_pixel_size(icon_px);
            let chev = Image::from_icon_name("pan-down-symbolic");
            chev.set_pixel_size(10);
            chev.set_opacity(0.75);
            pill.append(&img);
            pill.append(&chev);
            pill.upcast()
        }
        ToolbarItemKind::Search => {
            let pill = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(5)
                .valign(Align::Center)
                .halign(Align::Center)
                .css_classes(if compact {
                    &["branches-customizer-search-pill", "compact"][..]
                } else {
                    &["branches-customizer-search-pill"][..]
                })
                .build();
            let img = Image::from_icon_name("system-search-symbolic");
            img.set_pixel_size(icon_px - 1);
            let lbl = Label::builder()
                .label(t("branches.toolbar.search_placeholder"))
                .css_classes(["branches-customizer-search-placeholder"])
                .build();
            pill.append(&img);
            pill.append(&lbl);
            pill.upcast()
        }
        ToolbarItemKind::Space => {
            let box_w = GtkBox::builder()
                .width_request(if compact { 20 } else { 28 })
                .height_request(if compact { 20 } else { 28 })
                .valign(Align::Center)
                .halign(Align::Center)
                .css_classes(["branches-customizer-space-box"])
                .build();
            box_w.upcast()
        }
        ToolbarItemKind::FlexibleSpace => {
            let area = create_flexible_space_graphic(if compact { 32 } else { 44 }, 26);
            area.upcast()
        }
        ToolbarItemKind::Title => {
            let lbl = Label::builder()
                .label("Branches")
                .css_classes(["branches-header-title"])
                .valign(Align::Center)
                .build();
            lbl.upcast()
        }
        _ => {
            let pill = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .valign(Align::Center)
                .halign(Align::Center)
                .css_classes(if compact {
                    &["branches-customizer-pill", "solo", "compact"][..]
                } else {
                    &["branches-customizer-pill", "solo"][..]
                })
                .build();
            let img = Image::from_icon_name(kind.icon_name());
            img.set_pixel_size(icon_px);
            pill.append(&img);
            pill.upcast()
        }
    }
}

/// Construye el widget visual que sigue al cursor durante el arrastre, con insignia verde `+` al añadir.
pub fn build_drag_icon_widget(preview: gtk4::Widget, show_plus_badge: bool) -> gtk4::Widget {
    let wrap = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .css_classes(["branches-customizer-drag-ghost"])
        .build();
    if show_plus_badge {
        let overlay = Overlay::new();
        overlay.set_child(Some(&preview));
        let badge = Label::builder()
            .label("+")
            .halign(Align::End)
            .valign(Align::End)
            .css_classes(["branches-customizer-plus-badge"])
            .build();
        overlay.add_overlay(&badge);
        wrap.append(&overlay);
    } else {
        wrap.append(&preview);
    }
    wrap.upcast()
}

#[allow(deprecated)]
fn draw_toolbar_sheet_surface(
    area: &DrawingArea,
    cr: &gtk4::cairo::Context,
    width: i32,
    height: i32,
) {
    let w = width as f64;
    let h = height as f64;
    if w <= 2.0 || h <= 2.0 {
        return;
    }

    let style = area.style_context();
    let surface = style.color();
    let border = style
        .lookup_color("window_fg_color")
        .unwrap_or_else(|| style.color());
    let radius = malus_de_common::config::DisplaysConfig::current_window_corner_radius();

    let _ = cr.save();
    cr.translate(0.5, 0.5);
    crate::app_window::squircle_path(cr, w - 1.0, h - 1.0, radius);
    cr.set_source_rgba(
        surface.red() as f64,
        surface.green() as f64,
        surface.blue() as f64,
        surface.alpha() as f64,
    );
    let _ = cr.fill_preserve();
    cr.set_source_rgba(
        border.red() as f64,
        border.green() as f64,
        border.blue() as f64,
        0.12 * border.alpha() as f64,
    );
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// Hoja desplegable «Personalizar barra de herramientas…» anclada justo debajo de la barra viva
/// de Branches mediante un `Popover` (`xdg_popup`) para poder extenderse más ancha que la ventana
/// padre cuando Branches se reduce de tamaño, sin recortarse nunca.
pub struct ToolbarCustomizerSheet {
    top_scrim: GtkBox,
    backdrop: GtkBox,
    sheet_popover: Popover,
    surface: DrawingArea,
    palette_tiles: Vec<(ToolbarItemKind, GtkBox)>,
    default_title_label: Label,
    display_dropdown: DropDown,
    syncing_dropdown: Rc<Cell<bool>>,
    is_open: Rc<Cell<bool>>,
}

impl ToolbarCustomizerSheet {
    pub fn new(
        on_quick_add_item: Rc<dyn Fn(String)>,
        on_restore_default: Rc<dyn Fn()>,
        on_remove_toolbar_index: Rc<dyn Fn(usize)>,
        on_display_mode_changed: Rc<dyn Fn(ToolbarDisplayMode)>,
        on_done: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        // Velo superior passthrough (`can_target(false)`): oscurece la barra superior completa
        // (semáforo + barra de herramientas) igual que en Ajustes sin bloquear el Drag & Drop
        // sobre la barra viva de herramientas.
        let top_scrim = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .halign(Align::Fill)
            .valign(Align::Start)
            .hexpand(true)
            .vexpand(false)
            .visible(false)
            .can_target(false)
            .css_classes(["branches-alert-backdrop", "branches-toolbar-top-scrim"])
            .build();

        let backdrop = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Fill)
            .valign(Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .visible(false)
            .css_classes(["branches-alert-backdrop", "branches-toolbar-sheet-backdrop"])
            .build();

        // Soltar un elemento arrastrado desde la barra sobre la hoja o el fondo lo elimina de la barra.
        // Fase Capture + solo DragAction::MOVE para aceptar ítems de la barra sobre cualquier parte
        // del modal (paleta, scroll, tira, fondo) sin interferir con arrastres COPY desde la paleta.
        let remove_drop = DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        remove_drop.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let bd = backdrop.clone();
            remove_drop.connect_enter(move |target, _, _| {
                let is_move = target
                    .current_drop()
                    .is_some_and(|d| d.actions().contains(gdk::DragAction::MOVE));
                if is_move {
                    bd.add_css_class("drop-remove-active");
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::empty()
                }
            });
            let bd_m = backdrop.clone();
            remove_drop.connect_motion(move |target, _, _| {
                let is_move = target
                    .current_drop()
                    .is_some_and(|d| d.actions().contains(gdk::DragAction::MOVE));
                if is_move {
                    bd_m.add_css_class("drop-remove-active");
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::empty()
                }
            });
            let bd_leave = backdrop.clone();
            remove_drop.connect_leave(move |_| {
                bd_leave.remove_css_class("drop-remove-active");
            });
            let on_rm = on_remove_toolbar_index.clone();
            let bd_drop = backdrop.clone();
            remove_drop.connect_drop(move |_, value, _, _| {
                bd_drop.remove_css_class("drop-remove-active");
                if let Ok(raw) = value.get::<String>() {
                    if let Some(ToolbarDragPayload::Move(idx)) = ToolbarDragPayload::parse(&raw) {
                        let on_rm_c = on_rm.clone();
                        glib::idle_add_local_once(move || {
                            on_rm_c(idx);
                        });
                        return true;
                    }
                }
                false
            });
        }
        backdrop.add_controller(remove_drop);

        let sheet = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .halign(Align::Center)
            .valign(Align::Start)
            .css_classes(["branches-toolbar-sheet"])
            .build();

        // 1. Título instructivo superior
        let drag_hint = Label::builder()
            .label(t("branches.toolbar_customizer.drag_hint"))
            .halign(Align::Start)
            .css_classes(["branches-customizer-heading"])
            .build();
        sheet.append(&drag_hint);

        // 2. Cuadrícula de paleta de elementos arrastrables
        let palette_flow = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .homogeneous(false)
            .max_children_per_line(8)
            .min_children_per_line(5)
            .row_spacing(12)
            .column_spacing(10)
            .halign(Align::Fill)
            .hexpand(true)
            .css_classes(["branches-customizer-palette"])
            .build();

        let mut palette_tiles: Vec<(ToolbarItemKind, GtkBox)> = Vec::new();
        for &kind in PALETTE_ITEMS {
            let tile = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(6)
                .halign(Align::Center)
                .valign(Align::Start)
                .width_request(86)
                .css_classes(["branches-customizer-tile"])
                .build();

            let preview_slot = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .halign(Align::Center)
                .valign(Align::Center)
                .height_request(34)
                .build();
            preview_slot.append(&build_item_preview(kind, false));

            let caption = Label::builder()
                .label(kind.label())
                .halign(Align::Center)
                .justify(Justification::Center)
                .wrap(true)
                .lines(2)
                .max_width_chars(13)
                .css_classes(["branches-customizer-caption"])
                .build();

            tile.append(&preview_slot);
            tile.append(&caption);

            // Fuente de arrastre hacia la barra de herramientas
            tile.set_cursor_from_name(Some("grab"));
            let drag_source = DragSource::builder()
                .actions(gdk::DragAction::COPY)
                .build();
            drag_source.set_propagation_phase(gtk4::PropagationPhase::Capture);
            {
                let item_id = kind.as_id().to_string();
                drag_source.connect_prepare(move |_, _, _| {
                    let payload = ToolbarDragPayload::Add(item_id.clone()).encode();
                    Some(gdk::ContentProvider::for_value(&payload.to_value()))
                });
            }
            {
                drag_source.connect_drag_begin(move |_, drag| {
                    let icon = DragIcon::for_drag(drag);
                    let ghost = build_drag_icon_widget(build_item_preview(kind, false), true);
                    icon.set_child(Some(&ghost));
                });
            }
            tile.add_controller(drag_source);

            // Doble clic en un mosaico de paleta también lo añade rápidamente
            let dbl_click = GestureClick::new();
            dbl_click.set_button(1);
            {
                let on_add = on_quick_add_item.clone();
                let item_id = kind.as_id().to_string();
                dbl_click.connect_pressed(move |_, n_press, _, _| {
                    if n_press == 2 {
                        on_add(item_id.clone());
                    }
                });
            }
            tile.add_controller(dbl_click);

            palette_flow.insert(&tile, -1);
            palette_tiles.push((kind, tile));
        }

        let palette_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Never)
            .vscrollbar_policy(PolicyType::Automatic)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(260)
            .child(&palette_flow)
            .build();
        sheet.append(&palette_scroll);

        // 3. Tira de conjunto predeterminado arrastrable
        let default_hint = Label::builder()
            .label(t("branches.toolbar_customizer.default_set_hint"))
            .halign(Align::Start)
            .margin_top(4)
            .css_classes(["branches-customizer-heading"])
            .build();
        sheet.append(&default_hint);

        let default_strip = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .halign(Align::Fill)
            .hexpand(true)
            .css_classes(["branches-customizer-default-strip"])
            .build();

        let default_title_label = Label::builder()
            .label("Branches")
            .valign(Align::Center)
            .margin_start(6)
            .margin_end(6)
            .css_classes(["branches-customizer-default-title"])
            .build();
        default_strip.append(&default_title_label);

        let default_spacer = GtkBox::new(Orientation::Horizontal, 0);
        default_spacer.set_hexpand(true);
        default_strip.append(&default_spacer);

        let default_kinds: Vec<ToolbarItemKind> = BranchesConfig::default_toolbar_items()
            .into_iter()
            .filter_map(|id| ToolbarItemKind::from_id(&id))
            .filter(|k| !matches!(k, ToolbarItemKind::Title | ToolbarItemKind::FlexibleSpace))
            .collect();
        let mut idx = 0usize;
        while idx < default_kinds.len() {
            let kind = default_kinds[idx];
            if kind.is_pill_groupable() {
                let start = idx;
                while idx < default_kinds.len() && default_kinds[idx].is_pill_groupable() {
                    idx += 1;
                }
                let run = &default_kinds[start..idx];
                if run.len() > 1 {
                    let group_col = GtkBox::builder()
                        .orientation(Orientation::Vertical)
                        .spacing(3)
                        .halign(Align::Center)
                        .valign(Align::Center)
                        .build();
                    let pill = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(7)
                        .valign(Align::Center)
                        .halign(Align::Center)
                        .css_classes(["branches-customizer-pill", "compact"])
                        .build();
                    for &rk in run {
                        let ic = Image::from_icon_name(rk.icon_name());
                        ic.set_pixel_size(13);
                        pill.append(&ic);
                    }
                    group_col.append(&pill);
                    let captions = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(6)
                        .halign(Align::Center)
                        .build();
                    for &rk in run {
                        let lbl = Label::builder()
                            .label(rk.label())
                            .halign(Align::Center)
                            .css_classes(["branches-customizer-mini-caption"])
                            .build();
                        captions.append(&lbl);
                    }
                    group_col.append(&captions);
                    default_strip.append(&group_col);
                    continue;
                }
            } else {
                idx += 1;
            }
            let mini_col = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(3)
                .halign(Align::Center)
                .valign(Align::Center)
                .build();
            mini_col.append(&build_item_preview(kind, true));
            let mini_lbl = Label::builder()
                .label(kind.label())
                .halign(Align::Center)
                .css_classes(["branches-customizer-mini-caption"])
                .build();
            mini_col.append(&mini_lbl);
            default_strip.append(&mini_col);
        }

        // Arrastre de la tira predeterminada completa hacia la barra de herramientas
        default_strip.set_cursor_from_name(Some("grab"));
        let default_drag = DragSource::builder()
            .actions(gdk::DragAction::COPY)
            .build();
        default_drag.set_propagation_phase(gtk4::PropagationPhase::Capture);
        default_drag.connect_prepare(|_, _, _| {
            let payload = ToolbarDragPayload::DefaultSet.encode();
            Some(gdk::ContentProvider::for_value(&payload.to_value()))
        });
        default_drag.connect_drag_begin(|_, drag| {
            let icon = DragIcon::for_drag(drag);
            let pill = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .css_classes(["branches-customizer-default-strip", "dragging-preview"])
                .build();
            for kind in [
                ToolbarItemKind::BackForward,
                ToolbarItemKind::View,
                ToolbarItemKind::Group,
                ToolbarItemKind::Share,
                ToolbarItemKind::Action,
                ToolbarItemKind::Search,
            ] {
                pill.append(&build_item_preview(kind, true));
            }
            let ghost = build_drag_icon_widget(pill.upcast(), true);
            icon.set_child(Some(&ghost));
        });
        default_strip.add_controller(default_drag);

        // Doble clic en la tira predeterminada restaura el conjunto por defecto
        let default_dbl = GestureClick::new();
        default_dbl.set_button(1);
        {
            let on_reset = on_restore_default.clone();
            default_dbl.connect_pressed(move |_, n_press, _, _| {
                if n_press == 2 {
                    on_reset();
                }
            });
        }
        default_strip.add_controller(default_dbl);
        sheet.append(&default_strip);

        // 4. Barra inferior: «Mostrar [Sólo iconos ▾]» + botón primario «OK»
        let footer = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .margin_top(4)
            .halign(Align::Fill)
            .hexpand(true)
            .build();

        let show_lbl = Label::builder()
            .label(t("branches.toolbar_customizer.show_label"))
            .valign(Align::Center)
            .css_classes(["branches-customizer-show-label"])
            .build();

        let mode_list = StringList::new(&[
            t("branches.toolbar_customizer.mode_icon_and_text"),
            t("branches.toolbar_customizer.mode_icon_only"),
            t("branches.toolbar_customizer.mode_text_only"),
        ]);
        let display_dropdown = DropDown::builder()
            .model(&mode_list)
            .selected(ToolbarDisplayMode::IconOnly.dropdown_index())
            .valign(Align::Center)
            .css_classes(["branches-customizer-dropdown"])
            .build();

        let syncing_dropdown = Rc::new(Cell::new(false));
        {
            let syncing = syncing_dropdown.clone();
            let on_mode = on_display_mode_changed.clone();
            display_dropdown.connect_selected_notify(move |dd| {
                if syncing.get() {
                    return;
                }
                on_mode(ToolbarDisplayMode::from_dropdown_index(dd.selected()));
            });
        }

        let footer_spacer = GtkBox::new(Orientation::Horizontal, 0);
        footer_spacer.set_hexpand(true);

        let ok_btn = Button::builder()
            .label(t("branches.toolbar_customizer.done_btn"))
            .has_frame(false)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .css_classes(["branches-alert-ok-btn", "branches-customizer-ok-btn"])
            .build();
        {
            let on_done_c = on_done.clone();
            ok_btn.connect_clicked(move |_| on_done_c());
        }

        let ok_bg = DrawingArea::new();
        ok_bg.set_can_target(false);
        ok_bg.set_hexpand(true);
        ok_bg.set_vexpand(true);
        let ok_weak = ok_btn.downgrade();
        ok_bg.set_draw_func(move |_, cr, w, h| {
            let width = w as f64;
            let height = h as f64;
            if width <= 2.0 || height <= 2.0 {
                return;
            }
            let flags = ok_weak
                .upgrade()
                .map(|b| b.state_flags())
                .unwrap_or(gtk4::StateFlags::empty());
            let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
            let active = flags.contains(gtk4::StateFlags::ACTIVE);
            let (r, g, b) = malus_de_common::config::load_accent_color();

            let _ = cr.save();
            cr.translate(0.5, 0.5);
            let btn_r = 9.0_f64.min((height - 1.0) * 0.45).max(4.0);
            crate::app_window::squircle_path(cr, width - 1.0, height - 1.0, btn_r);
            if active {
                cr.set_source_rgba(r * 0.80, g * 0.80, b * 0.80, 1.0);
            } else if hovered {
                cr.set_source_rgba(
                    r + (1.0 - r) * 0.08,
                    g + (1.0 - g) * 0.08,
                    b + (1.0 - b) * 0.08,
                    1.0,
                );
            } else {
                cr.set_source_rgba(r, g, b, 1.0);
            }
            let _ = cr.fill_preserve();
            cr.set_source_rgba(r * 0.72, g * 0.72, b * 0.72, 0.28);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
            let _ = cr.restore();
        });
        {
            let bg_state = ok_bg.clone();
            ok_btn.connect_state_flags_changed(move |_, _| {
                bg_state.queue_draw();
            });
        }

        let ok_wrap = Overlay::builder()
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(false)
            .vexpand(false)
            .build();
        ok_wrap.set_child(Some(&ok_bg));
        ok_wrap.add_overlay(&ok_btn);
        ok_wrap.set_measure_overlay(&ok_btn, true);

        footer.append(&show_lbl);
        footer.append(&display_dropdown);
        footer.append(&footer_spacer);
        footer.append(&ok_wrap);
        sheet.append(&footer);

        // Superficie modal squircle Cairo sincronizada con `DisplaysConfig::current_window_corner_radius()`.
        // Sin márgenes exteriores para que la geometría del `xdg_popup` coincida 1:1 con la tarjeta
        // visible y el compositor alinee sombra, blur y recorte squircle al píxel exacto.
        let card_overlay = Overlay::builder()
            .halign(Align::Fill)
            .valign(Align::Fill)
            .hexpand(false)
            .vexpand(false)
            .css_classes(["branches-alert-card-wrap", "branches-toolbar-sheet-card"])
            .build();

        // Aceptar también sueltas MOVE sobre la propia hoja flotante (que vive en un `xdg_popup`
        // separado del `backdrop`) para eliminar elementos arrastrados desde la barra.
        let sheet_remove_drop = DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        sheet_remove_drop.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let bd = backdrop.clone();
            let card = card_overlay.clone();
            sheet_remove_drop.connect_enter(move |target, _, _| {
                let is_move = target
                    .current_drop()
                    .is_some_and(|d| d.actions().contains(gdk::DragAction::MOVE));
                if is_move {
                    bd.add_css_class("drop-remove-active");
                    card.add_css_class("drop-remove-active");
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::empty()
                }
            });
            let bd_m = backdrop.clone();
            let card_m = card_overlay.clone();
            sheet_remove_drop.connect_motion(move |target, _, _| {
                let is_move = target
                    .current_drop()
                    .is_some_and(|d| d.actions().contains(gdk::DragAction::MOVE));
                if is_move {
                    bd_m.add_css_class("drop-remove-active");
                    card_m.add_css_class("drop-remove-active");
                    gdk::DragAction::MOVE
                } else {
                    gdk::DragAction::empty()
                }
            });
            let bd_leave = backdrop.clone();
            let card_leave = card_overlay.clone();
            sheet_remove_drop.connect_leave(move |_| {
                bd_leave.remove_css_class("drop-remove-active");
                card_leave.remove_css_class("drop-remove-active");
            });
            let on_rm = on_remove_toolbar_index.clone();
            let bd_drop = backdrop.clone();
            let card_drop = card_overlay.clone();
            sheet_remove_drop.connect_drop(move |_, value, _, _| {
                bd_drop.remove_css_class("drop-remove-active");
                card_drop.remove_css_class("drop-remove-active");
                if let Ok(raw) = value.get::<String>() {
                    if let Some(ToolbarDragPayload::Move(idx)) = ToolbarDragPayload::parse(&raw) {
                        let on_rm_c = on_rm.clone();
                        glib::idle_add_local_once(move || {
                            on_rm_c(idx);
                        });
                        return true;
                    }
                }
                false
            });
        }
        card_overlay.add_controller(sheet_remove_drop);

        let surface = DrawingArea::new();
        surface.add_css_class("branches-alert-surface");
        surface.set_hexpand(true);
        surface.set_vexpand(true);
        surface.set_draw_func(draw_toolbar_sheet_surface);
        card_overlay.set_child(Some(&surface));
        card_overlay.add_overlay(&sheet);
        card_overlay.set_measure_overlay(&sheet, true);

        // Barra ancla invisible de 1 px a todo lo ancho de Branches (justo bajo la barra de
        // herramientas): sirve como padre del `Popover` flotante y re-centra la hoja al instante
        // cada vez que el usuario cambia el tamaño de la ventana.
        let anchor_bar = DrawingArea::builder()
            .content_height(1)
            .halign(Align::Fill)
            .valign(Align::Start)
            .hexpand(true)
            .vexpand(false)
            .build();
        backdrop.append(&anchor_bar);

        let sheet_popover = Popover::builder()
            .has_arrow(false)
            .autohide(false)
            .cascade_popdown(false)
            .position(PositionType::Bottom)
            .css_classes(["branches-toolbar-sheet-popover"])
            .build();
        sheet_popover.set_offset(0, 14);
        sheet_popover.set_child(Some(&card_overlay));
        sheet_popover.set_parent(&anchor_bar);

        let is_open = Rc::new(Cell::new(false));
        // Respaldo defensivo: el modal únicamente debe cerrarse al pulsar el botón «OK».
        // Si el servidor gráfico llegara a descartar el popup mientras `is_open` sigue activo,
        // se vuelve a abrir automáticamente para que nunca quede huérfana la capa oscura.
        {
            let pop_w = sheet_popover.downgrade();
            let surf_w = surface.downgrade();
            let open_flag = is_open.clone();
            sheet_popover.connect_closed(move |_| {
                if !open_flag.get() {
                    return;
                }
                let pop_w2 = pop_w.clone();
                let surf_w2 = surf_w.clone();
                let open_flag2 = open_flag.clone();
                glib::idle_add_local_once(move || {
                    if !open_flag2.get() {
                        return;
                    }
                    if let Some(pop) = pop_w2.upgrade() {
                        if pop.parent().is_some() && !pop.is_visible() {
                            if let Some(surf) = surf_w2.upgrade() {
                                surf.queue_draw();
                            }
                            pop.popup();
                        }
                    }
                });
            });
        }
        {
            let pop_w = sheet_popover.downgrade();
            let open_flag = is_open.clone();
            anchor_bar.connect_resize(move |_, w, _| {
                if open_flag.get() && w > 0 {
                    if let Some(pop) = pop_w.upgrade() {
                        if pop.is_visible() {
                            pop.present();
                        }
                    }
                }
            });
        }
        {
            let pop_cleanup = sheet_popover.downgrade();
            anchor_bar.connect_destroy(move |_| {
                if let Some(pop) = pop_cleanup.upgrade() {
                    if pop.is_visible() {
                        pop.popdown();
                    }
                    if pop.parent().is_some() {
                        pop.unparent();
                    }
                }
            });
        }

        Rc::new(Self {
            top_scrim,
            backdrop,
            sheet_popover,
            surface,
            palette_tiles,
            default_title_label,
            display_dropdown,
            syncing_dropdown,
            is_open,
        })
    }

    pub fn top_scrim_widget(&self) -> &GtkBox {
        &self.top_scrim
    }

    pub fn widget(&self) -> &GtkBox {
        &self.backdrop
    }

    pub fn is_open(&self) -> bool {
        self.is_open.get()
    }

    pub fn set_toolbar_height(&self, toolbar_height: i32) {
        let h = toolbar_height.max(52);
        self.top_scrim.set_height_request(h);
        self.backdrop.set_margin_top(h);
    }

    pub fn open(
        &self,
        toolbar_height: i32,
        current_items: &[String],
        display_mode: ToolbarDisplayMode,
        folder_title: &str,
    ) {
        self.is_open.set(true);
        self.set_toolbar_height(toolbar_height);
        self.refresh(current_items, display_mode, folder_title);
        self.surface.queue_draw();
        self.top_scrim.set_visible(true);
        self.backdrop.set_visible(true);
        // Mostrar el popover en el siguiente ciclo idle para que `anchor_bar` ya tenga el ancho
        // completo de la ventana padre asignado y el `xdg_popup` aparezca centrado al instante.
        let pop = self.sheet_popover.clone();
        let surf = self.surface.clone();
        let is_open = self.is_open.clone();
        glib::idle_add_local_once(move || {
            if is_open.get() {
                surf.queue_draw();
                if pop.is_visible() {
                    pop.present();
                } else {
                    pop.popup();
                }
            }
        });
    }

    pub fn close(&self) {
        if !self.is_open.get() {
            return;
        }
        self.is_open.set(false);
        if self.sheet_popover.is_visible() {
            self.sheet_popover.popdown();
        }
        self.top_scrim.set_visible(false);
        self.backdrop.set_visible(false);
    }

    pub fn refresh(
        &self,
        current_items: &[String],
        display_mode: ToolbarDisplayMode,
        folder_title: &str,
    ) {
        self.default_title_label.set_label(folder_title);
        for (kind, tile) in &self.palette_tiles {
            if is_item_used(current_items, kind.as_id()) {
                tile.add_css_class("in-toolbar");
            } else {
                tile.remove_css_class("in-toolbar");
            }
        }
        self.syncing_dropdown.set(true);
        self.display_dropdown
            .set_selected(display_mode.dropdown_index());
        self.syncing_dropdown.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_payload_round_trip() {
        assert_eq!(
            ToolbarDragPayload::parse(&ToolbarDragPayload::Add("eject".to_string()).encode()),
            Some(ToolbarDragPayload::Add("eject".to_string()))
        );
        assert_eq!(
            ToolbarDragPayload::parse(&ToolbarDragPayload::Move(4).encode()),
            Some(ToolbarDragPayload::Move(4))
        );
        assert_eq!(
            ToolbarDragPayload::parse(&ToolbarDragPayload::DefaultSet.encode()),
            Some(ToolbarDragPayload::DefaultSet)
        );
        assert_eq!(ToolbarDragPayload::parse("branches-tb:add:nonexistent"), None);
        assert_eq!(ToolbarDragPayload::parse("random-text"), None);
    }

    #[test]
    fn insert_move_and_remove_preserve_invariants() {
        let mut items = vec![
            "back_forward".to_string(),
            "title".to_string(),
            "flexible_space".to_string(),
            "view".to_string(),
            "search".to_string(),
        ];

        // Añadir nuevo elemento en índice 3
        assert!(insert_or_move_item(&mut items, "eject", 3));
        assert_eq!(
            items,
            vec!["back_forward", "title", "flexible_space", "eject", "view", "search"]
        );

        // Añadir elemento repetible (space) dos veces
        assert!(insert_or_move_item(&mut items, "space", 4));
        assert!(insert_or_move_item(&mut items, "space", 5));
        assert_eq!(items.iter().filter(|i| i.as_str() == "space").count(), 2);

        // Reinsertar un elemento no repetible lo mueve en lugar de duplicarlo
        assert!(insert_or_move_item(&mut items, "eject", 7));
        assert_eq!(items.iter().filter(|i| i.as_str() == "eject").count(), 1);

        // No se puede eliminar "title"
        let title_idx = items.iter().position(|i| i == "title").unwrap();
        assert!(!remove_item_at(&mut items, title_idx));
        assert!(items.iter().any(|i| i == "title"));

        // Sí se puede eliminar "eject"
        let eject_idx = items.iter().position(|i| i == "eject").unwrap();
        assert!(remove_item_at(&mut items, eject_idx));
        assert!(!is_item_used(&items, "eject"));
        assert!(!is_item_used(&items, "space"));
        assert!(is_item_used(&items, "view"));
    }

    #[test]
    fn compute_drop_index_selects_expected_slot() {
        let centers = [40.0, 120.0, 260.0, 380.0];
        assert_eq!(compute_drop_index(10.0, &centers), 0);
        assert_eq!(compute_drop_index(75.0, &centers), 1);
        assert_eq!(compute_drop_index(200.0, &centers), 2);
        assert_eq!(compute_drop_index(310.0, &centers), 3);
        assert_eq!(compute_drop_index(450.0, &centers), 4);
    }

    #[test]
    fn display_mode_conversions_round_trip() {
        for mode in [
            ToolbarDisplayMode::IconAndText,
            ToolbarDisplayMode::IconOnly,
            ToolbarDisplayMode::TextOnly,
        ] {
            assert_eq!(
                ToolbarDisplayMode::from_config_str(mode.as_config_str()),
                mode
            );
            assert_eq!(
                ToolbarDisplayMode::from_dropdown_index(mode.dropdown_index()),
                mode
            );
        }
    }
}

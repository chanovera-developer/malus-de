use crate::folder_pane::{FolderPane, PaneId};
use crate::fs_backend::get_free_space;
use crate::job_ui::JobUiController;
use crate::jobs::{ArchiveFormat, JobRequest, UndoEntry};
use crate::path_bar::PathBar;
use crate::quick_look::QuickLook;
use crate::sidebar::Sidebar;
use crate::status_bar::StatusBar;
use crate::toolbar_layout::Role;
use crate::toolbar_customizer::{
    build_drag_icon_widget, build_item_preview, compute_drop_index, create_flexible_space_graphic,
    insert_or_move_item, move_item_index, remove_item_at, ToolbarCustomizerSheet,
    ToolbarDisplayMode, ToolbarDragPayload, ToolbarItemKind,
};
use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, ApplicationWindow, Box as GtkBox, Button, DragIcon, DragSource,
    DrawingArea, DropTarget, EventControllerKey, GestureClick, Image, Label,
    MenuButton, Orientation, Overlay, PackType, Paned, Popover, SearchEntry, Separator, Stack,
    StackTransitionType, ToggleButton, WindowControls, WindowHandle,
};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

const BRANCHES_SIDEBAR_WIDTH: i32 = malus_de_common::config::GLASS_SIDEBAR_WIDTH;
/// Tamaño de los iconos de la barra de herramientas. Los simbólicos de Adwaita dejan margen en su
/// caja: a 18 px el trazo visible mide ~16 px, como los iconos de Finder (15–18 pt).
const TOOLBAR_ICON_PX: i32 = 18;
/// Cápsula de Finder: 37 pt de alto (botón de 29 + 4 de margen interior por lado).
/// Lo que tarda la lupa en convertirse en campo de búsqueda y en volver, medido en Finder.
const BRANCHES_SEARCH_OPEN_MS: f64 = 220.0;
const BRANCHES_SEARCH_CLOSE_MS: f64 = 160.0;
const SEARCH_SQUIRCLE_EXPONENT: f64 = 4.2;
const SEARCH_SQUIRCLE_SEGMENTS: usize = 20;

pub(crate) fn squircle_path(context: &gtk4::cairo::Context, width: f64, height: f64, radius: f64) {
    squircle_path_corners(context, 0.0, 0.0, width, height, radius, true, true);
}

/// Traza un rectángulo con esquinas squircle continuas (`n = 4.2`) permitiendo activar
/// selectivamente el redondeo en las esquinas superiores (`round_top`) e inferiores (`round_bottom`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn squircle_path_corners(
    context: &gtk4::cairo::Context,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
    round_top: bool,
    round_bottom: bool,
) {
    let max_r = (width / 2.0).min(height / 2.0).max(0.0);
    let r_top = if round_top && radius > 0.5 {
        radius.min(max_r)
    } else {
        0.0
    };
    let r_bot = if round_bottom && radius > 0.5 {
        radius.min(max_r)
    } else {
        0.0
    };
    let power = 2.0 / SEARCH_SQUIRCLE_EXPONENT;
    let quarter_turn = std::f64::consts::FRAC_PI_2;

    context.move_to(x + r_top, y);
    context.line_to(x + width - r_top, y);

    if r_top > 0.0 {
        for step in 1..=SEARCH_SQUIRCLE_SEGMENTS {
            let angle = quarter_turn * step as f64 / SEARCH_SQUIRCLE_SEGMENTS as f64;
            context.line_to(
                x + width - r_top + r_top * angle.sin().powf(power),
                y + r_top - r_top * angle.cos().powf(power),
            );
        }
    }
    context.line_to(x + width, y + height - r_bot);

    if r_bot > 0.0 {
        for step in 1..=SEARCH_SQUIRCLE_SEGMENTS {
            let angle = quarter_turn * step as f64 / SEARCH_SQUIRCLE_SEGMENTS as f64;
            context.line_to(
                x + width - r_bot + r_bot * angle.cos().powf(power),
                y + height - r_bot + r_bot * angle.sin().powf(power),
            );
        }
    }
    context.line_to(x + r_bot, y + height);

    if r_bot > 0.0 {
        for step in 1..=SEARCH_SQUIRCLE_SEGMENTS {
            let angle = quarter_turn * step as f64 / SEARCH_SQUIRCLE_SEGMENTS as f64;
            context.line_to(
                x + r_bot - r_bot * angle.sin().powf(power),
                y + height - r_bot + r_bot * angle.cos().powf(power),
            );
        }
    }
    context.line_to(x, y + r_top);

    if r_top > 0.0 {
        for step in 1..=SEARCH_SQUIRCLE_SEGMENTS {
            let angle = quarter_turn * step as f64 / SEARCH_SQUIRCLE_SEGMENTS as f64;
            context.line_to(
                x + r_top - r_top * angle.cos().powf(power),
                y + r_top - r_top * angle.sin().powf(power),
            );
        }
    }
    context.close_path();
}

#[allow(deprecated)]
fn draw_alert_modal_surface(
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
    squircle_path(cr, w - 1.0, h - 1.0, radius);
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

/// Muestra un modal de alerta estilo Tahoe igual al de Ajustes (squircle 32 px y botón compacto centrado).
pub(crate) fn show_branches_alert_modal(
    parent: Option<&gtk4::Window>,
    title: &str,
    detail: &str,
    is_permission: bool,
) {
    let card_overlay = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .css_classes(["branches-alert-card-wrap"])
        .build();

    let surface = DrawingArea::new();
    surface.add_css_class("branches-alert-surface");
    surface.set_hexpand(true);
    surface.set_vexpand(true);
    surface.set_draw_func(draw_alert_modal_surface);
    card_overlay.set_child(Some(&surface));

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .width_request(296)
        .margin_top(22)
        .margin_bottom(20)
        .margin_start(24)
        .margin_end(24)
        .css_classes(["branches-alert-content"])
        .build();

    let icon_wrap = GtkBox::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .width_request(44)
        .height_request(44)
        .css_classes(if is_permission {
            vec!["branches-alert-icon-wrap", "branches-error-icon-locked"]
        } else {
            vec!["branches-alert-icon-wrap", "branches-alert-icon-warn"]
        })
        .build();
    let icon = gtk4::Image::from_icon_name(if is_permission {
        "system-lock-screen-symbolic"
    } else {
        "dialog-warning-symbolic"
    });
    icon.set_pixel_size(22);
    icon.set_halign(Align::Center);
    icon.set_valign(Align::Center);
    icon.set_hexpand(true);
    icon.set_vexpand(true);
    icon.add_css_class("branches-error-icon");
    icon_wrap.append(&icon);
    content.append(&icon_wrap);

    let title_lbl = Label::builder()
        .label(title)
        .halign(Align::Center)
        .justify(gtk4::Justification::Center)
        .wrap(true)
        .max_width_chars(32)
        .css_classes(["branches-alert-title"])
        .build();
    content.append(&title_lbl);

    if !detail.trim().is_empty() {
        let detail_lbl = Label::builder()
            .label(detail)
            .halign(Align::Center)
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .max_width_chars(36)
            .css_classes(["branches-alert-desc"])
            .build();
        content.append(&detail_lbl);
    }

    let (ok_wrap, ok_btn) =
        malus_de_ui::button::pill(malus_de_common::i18n::t("common.ok"), malus_de_ui::surface::Pill::Accent);
    ok_btn.add_css_class("branches-modal-btn");
    ok_wrap.set_margin_top(6);
    content.append(&ok_wrap);

    card_overlay.add_overlay(&content);
    card_overlay.set_measure_overlay(&content, true);

    if let Some(root_overlay) = parent
        .and_then(|w| w.child())
        .and_then(|c| c.downcast::<Overlay>().ok())
    {
        let backdrop = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Fill)
            .valign(Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .can_focus(true)
            .css_classes(["branches-alert-backdrop"])
            .build();

        // Absorber clics sobre el fondo atenuado sin interceptar el botón Aceptar
        let absorb_click = GestureClick::new();
        absorb_click.set_button(0);
        let backdrop_pick = backdrop.clone();
        let ok_pick = ok_btn.clone();
        absorb_click.connect_pressed(move |g, _, x, y| {
            if let Some(picked) = backdrop_pick.pick(x, y, gtk4::PickFlags::DEFAULT) {
                let ok_widget: &gtk4::Widget = ok_pick.upcast_ref();
                if picked == *ok_widget || picked.is_ancestor(ok_widget) {
                    return;
                }
            }
            g.set_state(gtk4::EventSequenceState::Claimed);
        });
        backdrop.add_controller(absorb_click);

        backdrop.append(&card_overlay);
        card_overlay.set_vexpand(true);
        root_overlay.add_overlay(&backdrop);

        let dismiss: Rc<dyn Fn()> = {
            let ov_c = root_overlay.clone();
            let bd_c = backdrop.clone();
            Rc::new(move || {
                if bd_c.parent().is_some() {
                    ov_c.remove_overlay(&bd_c);
                }
            })
        };

        {
            let dismiss_btn = dismiss.clone();
            ok_btn.connect_clicked(move |_| dismiss_btn());
        }

        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let dismiss_key = dismiss.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if matches!(
                key,
                gdk::Key::Escape | gdk::Key::Return | gdk::Key::KP_Enter
            ) {
                dismiss_key();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        backdrop.add_controller(key_ctrl);

        let ok_focus = ok_btn.clone();
        glib::idle_add_local_once(move || {
            ok_focus.grab_focus();
        });
        return;
    }

    // Respaldo si no hay ventana padre con Overlay
    let mut builder = gtk4::Window::builder()
        .modal(true)
        .decorated(false)
        .resizable(false)
        .css_classes(["branches-alert-fallback-window"]);
    if let Some(p) = parent {
        builder = builder.transient_for(p).destroy_with_parent(true);
    }
    let fallback_win = builder.build();
    fallback_win.set_child(Some(&card_overlay));
    {
        let win_c = fallback_win.clone();
        ok_btn.connect_clicked(move |_| win_c.close());
    }
    let key_ctrl = EventControllerKey::new();
    let win_k = fallback_win.clone();
    key_ctrl.connect_key_pressed(move |_, key, _, _| {
        if matches!(
            key,
            gdk::Key::Escape | gdk::Key::Return | gdk::Key::KP_Enter
        ) {
            win_k.close();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    fallback_win.add_controller(key_ctrl);
    fallback_win.present();
    ok_btn.grab_focus();
}

/// Vistas de una carpeta, en el orden del selector: identificador, icono, texto del menú, atajo y nombre
/// corto en español y en inglés.
const VIEW_MODES: [(&str, &str, &str, &str, &str, &str); 4] = [
    ("icons", "view-grid-symbolic", "branches_menu.view_as_icons", "Ctrl+1", "Iconos", "Icons"),
    ("list", "view-list-symbolic", "branches_menu.view_as_list", "Ctrl+2", "Lista", "List"),
    ("columns", "view-column-symbolic", "branches_menu.view_as_columns", "Ctrl+3", "Columnas", "Columns"),
    ("gallery", "view-gallery-symbolic", "branches_menu.view_as_gallery", "Ctrl+4", "Galería", "Gallery"),
];

/// Primer `MenuButton` de un elemento de la barra.
fn find_menu_button(widget: &gtk4::Widget) -> Option<MenuButton> {
    if let Some(button) = widget.downcast_ref::<MenuButton>() {
        return Some(button.clone());
    }
    std::iter::successors(widget.first_child(), |c| c.next_sibling()).find_map(|c| find_menu_button(&c))
}

/// Primer `Button` de un elemento de la barra.
fn find_plain_button(widget: &gtk4::Widget) -> Option<Button> {
    if let Some(button) = widget.downcast_ref::<Button>() {
        return Some(button.clone());
    }
    std::iter::successors(widget.first_child(), |c| c.next_sibling()).find_map(|c| find_plain_button(&c))
}

/// Abre el menú de un botón de la barra que está recogido en `»`: se lo presta a `anchor` y se lo
/// devuelve al cerrarse.
fn open_borrowed_popover(button: &MenuButton, anchor: &gtk4::Widget) {
    let Some(popover) = button.popover() else { return };
    button.set_popover(None::<&Popover>);
    popover.set_parent(anchor);
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::new(RefCell::new(None));
    let (button, handler_c) = (button.clone(), handler.clone());
    let id = popover.connect_closed(move |popover| {
        if let Some(id) = handler_c.borrow_mut().take() {
            popover.disconnect(id);
        }
        let (popover, button) = (popover.clone(), button.clone());
        glib::idle_add_local_once(move || {
            popover.unparent();
            button.set_popover(Some(&popover));
        });
    });
    handler.replace(Some(id));
    popover.popup();
}

struct BranchesTab {
    id: u64,
    primary_pane: Rc<FolderPane>,
    secondary_pane: Rc<FolderPane>,
    split_paned: Paned,
    active_pane_id: Rc<RefCell<PaneId>>,
    split_view_active: Rc<RefCell<bool>>,
    tab_widget: GtkBox,
    tab_title_label: Label,
}

thread_local! {
    static OPEN_BRANCHES_WINDOWS: RefCell<Vec<Weak<BranchesWindow>>> =
        const { RefCell::new(Vec::new()) };
    static LAST_BRANCHES_MENU_STATE_JSON: RefCell<Option<String>> =
        const { RefCell::new(None) };
    static LAST_BRANCHES_GRAFT_KEY: RefCell<Option<String>> =
        const { RefCell::new(None) };
}

fn clear_branches_graft_activity() {
    if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let _ = conn.call_sync(
            Some("org.malus_de.Link"),
            "/org/malus_de/Link",
            "org.malus_de.Link",
            "ClearGraftActivity",
            Some(&("dev.malus.Branches",).to_variant()),
            Some(glib::VariantTy::new("(b)").unwrap()),
            gio::DBusCallFlags::NO_AUTO_START,
            1500,
            gio::Cancellable::NONE,
        );
    }
}

pub fn active_open_window() -> Option<Rc<BranchesWindow>> {
    OPEN_BRANCHES_WINDOWS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        // Una ventana cerrada puede seguir en memoria (con una copia en marcha), pero ya no es de la app.
        let upgraded: Vec<Rc<BranchesWindow>> =
            list.iter().filter_map(Weak::upgrade).filter(|w| w.window.application().is_some()).collect();
        upgraded
            .iter()
            .find(|w| w.window.is_active())
            .cloned()
            .or_else(|| upgraded.last().cloned())
    })
}

pub fn reload_all_open_windows() {
    let active: Vec<Rc<BranchesWindow>> = OPEN_BRANCHES_WINDOWS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        list.iter().filter_map(Weak::upgrade).collect()
    });
    for w in active {
        w.reload_all_panes();
    }
}

pub fn redraw_all_open_windows() {
    let active: Vec<Rc<BranchesWindow>> = OPEN_BRANCHES_WINDOWS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        list.iter().filter_map(Weak::upgrade).collect()
    });
    for w in active {
        w.redraw_all_panes();
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BackgroundMenuState {
    pub view_mode: &'static str,
    pub sort_by: crate::state::SortBy,
    pub group_by: crate::state::GroupBy,
    pub use_groups: bool,
    pub search_criteria_visible: bool,
    /// El panel Abrir/Guardar no tiene barra de criterios de búsqueda.
    pub has_search_criteria: bool,
    pub view_options_open: bool,
}

type BackgroundMenuStateProvider = Rc<dyn Fn(&gtk4::Widget) -> Option<BackgroundMenuState>>;

thread_local! {
    /// Estado del menú del fondo para ventanas que no son `BranchesWindow` (panel Abrir/Guardar).
    static EXTRA_BACKGROUND_MENU_STATE: RefCell<Option<BackgroundMenuStateProvider>> =
        const { RefCell::new(None) };
}

/// Registra el estado del menú del fondo de una ventana propia (recibe la raíz del widget).
pub fn set_background_menu_state_provider(provider: Option<BackgroundMenuStateProvider>) {
    EXTRA_BACKGROUND_MENU_STATE.with(|cell| *cell.borrow_mut() = provider);
}

pub fn background_menu_state_for_widget(
    widget: &impl gtk4::prelude::IsA<gtk4::Widget>,
) -> Option<BackgroundMenuState> {
    let root_widget = widget.root()?.upcast::<gtk4::Widget>();
    let bw = OPEN_BRANCHES_WINDOWS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        list.iter()
            .filter_map(Weak::upgrade)
            .find(|w| w.window.upcast_ref::<gtk4::Widget>() == &root_widget)
    });
    let Some(bw) = bw else {
        let provider = EXTRA_BACKGROUND_MENU_STATE.with(|cell| cell.borrow().clone())?;
        return provider(&root_widget);
    };
    let pane = bw.active_pane();
    let view_mode = match pane.view_mode().as_str() {
        "list" => "list",
        "columns" => "columns",
        "gallery" => "gallery",
        _ => "icons",
    };
    let (sort_by, _) = pane.sort_settings();
    let group_by = pane.group_by();
    Some(BackgroundMenuState {
        view_mode,
        sort_by,
        group_by,
        use_groups: group_by.is_active(),
        search_criteria_visible: bw.search_criteria_bar.is_visible(),
        has_search_criteria: true,
        view_options_open: bw.is_view_options_open(),
    })
}

pub fn selected_items_count_for_widget(
    widget: &impl gtk4::prelude::IsA<gtk4::Widget>,
) -> usize {
    let Some(root_widget) = widget.root().map(|r| r.upcast::<gtk4::Widget>()) else {
        return 0;
    };
    let bw = OPEN_BRANCHES_WINDOWS.with(|cell| {
        let mut list = cell.borrow_mut();
        list.retain(|w| w.strong_count() > 0);
        list.iter()
            .filter_map(Weak::upgrade)
            .find(|w| w.window.upcast_ref::<gtk4::Widget>() == &root_widget)
    });
    bw.map(|w| w.active_pane().get_selected_items().len())
        .unwrap_or(0)
}

/// Contenedor persistente de los widgets reales de cada herramienta personalizable,
/// manteniendo intactas sus señales y estado al reordenar o cambiar el modo visual de la barra.
struct ToolbarWidgetPool {
    nav_box: GtkBox,
    title_box: GtkBox,
    path_pill_box: GtkBox,
    view_box: crate::toolbar_layout::ViewSwitcher,
    sort_pill_box: GtkBox,
    split_pill_box: GtkBox,
    share_menu_btn: MenuButton,
    info_btn: Button,
    action_menu_btn: MenuButton,
    eject_btn: Button,
    new_folder_btn: Button,
    delete_btn: Button,
    connect_btn: Button,
    quick_look_btn: Button,
    tags_menu_btn: MenuButton,
    malus_link_btn: Button,
    terminal_btn: Button,
    hidden_files_btn: Button,
    toolbar_new_tab_btn: Button,
    search_container: GtkBox,
    /// Pares `(icono, etiqueta_inline)` para alternar entre IconOnly/IconAndText y TextOnly.
    mode_switchers: Vec<(gtk4::Widget, gtk4::Widget)>,
}

impl ToolbarWidgetPool {
    fn widget_for(&self, kind: ToolbarItemKind) -> Option<&gtk4::Widget> {
        let w: &gtk4::Widget = match kind {
            ToolbarItemKind::BackForward => self.nav_box.upcast_ref(),
            ToolbarItemKind::Title => self.title_box.upcast_ref(),
            ToolbarItemKind::Path => self.path_pill_box.upcast_ref(),
            ToolbarItemKind::View => self.view_box.upcast_ref(),
            ToolbarItemKind::Group => self.sort_pill_box.upcast_ref(),
            ToolbarItemKind::Split => self.split_pill_box.upcast_ref(),
            ToolbarItemKind::Share => self.share_menu_btn.upcast_ref(),
            ToolbarItemKind::GetInfo => self.info_btn.upcast_ref(),
            ToolbarItemKind::Action => self.action_menu_btn.upcast_ref(),
            ToolbarItemKind::Eject => self.eject_btn.upcast_ref(),
            ToolbarItemKind::NewFolder => self.new_folder_btn.upcast_ref(),
            ToolbarItemKind::Delete => self.delete_btn.upcast_ref(),
            ToolbarItemKind::Connect => self.connect_btn.upcast_ref(),
            ToolbarItemKind::QuickLook => self.quick_look_btn.upcast_ref(),
            ToolbarItemKind::Tags => self.tags_menu_btn.upcast_ref(),
            ToolbarItemKind::MalusLink => self.malus_link_btn.upcast_ref(),
            ToolbarItemKind::Terminal => self.terminal_btn.upcast_ref(),
            ToolbarItemKind::HiddenFiles => self.hidden_files_btn.upcast_ref(),
            ToolbarItemKind::NewTab => self.toolbar_new_tab_btn.upcast_ref(),
            ToolbarItemKind::Search => self.search_container.upcast_ref(),
            ToolbarItemKind::Space | ToolbarItemKind::FlexibleSpace => return None,
        };
        Some(w)
    }

    fn detach_all(&self) {
        let all: [&gtk4::Widget; 20] = [
            self.nav_box.upcast_ref(),
            self.title_box.upcast_ref(),
            self.path_pill_box.upcast_ref(),
            self.view_box.upcast_ref(),
            self.sort_pill_box.upcast_ref(),
            self.split_pill_box.upcast_ref(),
            self.share_menu_btn.upcast_ref(),
            self.info_btn.upcast_ref(),
            self.action_menu_btn.upcast_ref(),
            self.eject_btn.upcast_ref(),
            self.new_folder_btn.upcast_ref(),
            self.delete_btn.upcast_ref(),
            self.connect_btn.upcast_ref(),
            self.quick_look_btn.upcast_ref(),
            self.tags_menu_btn.upcast_ref(),
            self.malus_link_btn.upcast_ref(),
            self.terminal_btn.upcast_ref(),
            self.hidden_files_btn.upcast_ref(),
            self.toolbar_new_tab_btn.upcast_ref(),
            self.search_container.upcast_ref(),
        ];
        for w in all {
            if let Some(parent) = w.parent() {
                if let Ok(bx) = parent.downcast::<GtkBox>() {
                    bx.remove(w);
                }
            }
        }
    }

    fn apply_display_mode(&self, mode: ToolbarDisplayMode) {
        let show_icon = mode != ToolbarDisplayMode::TextOnly;
        let show_inline_text = mode == ToolbarDisplayMode::TextOnly;
        for (icon_w, text_w) in &self.mode_switchers {
            icon_w.set_visible(show_icon);
            text_w.set_visible(show_inline_text);
        }
    }
}

pub(crate) mod frosted_sidebar {
    use gtk4::glib;
    use gtk4::prelude::*;
    use gtk4::subclass::prelude::*;
    use std::cell::RefCell;

    mod imp {
        use super::*;

        #[derive(Default)]
        pub struct BranchesSplitBox {
            pub content: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
            pub sidebar: RefCell<Option<glib::WeakRef<gtk4::Widget>>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for BranchesSplitBox {
            const NAME: &'static str = "MalusBranchesSplitBox";
            type Type = super::BranchesSplitBox;
            type ParentType = gtk4::Widget;

            fn class_init(klass: &mut Self::Class) {
                klass.set_layout_manager_type::<gtk4::BinLayout>();
            }
        }

        impl ObjectImpl for BranchesSplitBox {
            fn dispose(&self) {
                while let Some(child) = self.obj().first_child() {
                    child.unparent();
                }
            }
        }

        impl WidgetImpl for BranchesSplitBox {
            fn snapshot(&self, snapshot: &gtk4::Snapshot) {
                let obj = self.obj();
                let w = obj.width() as f32;
                let h = obj.height() as f32;
                if w <= 1.0 || h <= 1.0 {
                    return;
                }

                let content_w = self.content.borrow().as_ref().and_then(|r| r.upgrade());
                let sidebar_w = self.sidebar.borrow().as_ref().and_then(|r| r.upgrade());
                let sw = sidebar_w
                    .as_ref()
                    .map(|s| (s.width() as f32).clamp(0.0, w))
                    .unwrap_or(0.0);

                if let Some(ref content) = content_w {
                    let content_snap = gtk4::Snapshot::new();
                    obj.snapshot_child(content, &content_snap);
                    if let Some(content_node) = content_snap.to_node() {
                        // 1. Mitad derecha [sw..w]: contenido nítido tal cual
                        if w > sw {
                            snapshot.push_clip(&gtk4::graphene::Rect::new(sw, 0.0, w - sw, h));
                            snapshot.append_node(&content_node);
                            snapshot.pop();
                        }

                        // 2. Mitad izquierda [0..sw]: los archivos que se desplazan detrás de
                        //    la barra lateral se desenfocan suavemente (nunca se ven nítidos),
                        //    mientras el fondo vacío transparente deja pasar el blur del wallpaper.
                        let reduce = crate::BRANCHES_REDUCE_TRANSPARENCY
                            .load(std::sync::atomic::Ordering::Relaxed);
                        if !reduce && sw > 0.0 {
                            let left_rect = gtk4::graphene::Rect::new(0.0, 0.0, sw, h);
                            snapshot.push_clip(&left_rect);
                            snapshot.push_blur(32.0);
                            snapshot.push_clip(&left_rect);
                            snapshot.append_node(&content_node);
                            snapshot.pop();
                            snapshot.pop();
                            snapshot.pop();
                        }
                    }
                }

                if let Some(ref sidebar) = sidebar_w {
                    obj.snapshot_child(sidebar, snapshot);
                }
            }
        }
    }

    glib::wrapper! {
        pub struct BranchesSplitBox(ObjectSubclass<imp::BranchesSplitBox>)
            @extends gtk4::Widget;
    }

    impl BranchesSplitBox {
        pub fn new(
            content_area: &impl IsA<gtk4::Widget>,
            sidebar: &impl IsA<gtk4::Widget>,
        ) -> Self {
            let obj: Self = glib::Object::new();
            obj.set_hexpand(true);
            obj.set_vexpand(true);
            content_area.set_parent(&obj);
            sidebar.set_parent(&obj);
            *obj.imp().content.borrow_mut() = Some(content_area.as_ref().downgrade());
            *obj.imp().sidebar.borrow_mut() = Some(sidebar.as_ref().downgrade());
            obj
        }
    }
}

pub struct BranchesWindow {
    window: ApplicationWindow,
    root_overlay: Overlay,
    right_pane: GtkBox,
    sidebar_revealer: gtk4::Revealer,
    toolbar_traffic_revealer: gtk4::Revealer,
    header_slot: GtkBox,
    header_toolbar: GtkBox,
    header_handle: WindowHandle,
    toolbar_items_box: crate::toolbar_layout::ToolbarRow,
    toolbar_drop_indicator: GtkBox,
    toolbar_slot_widgets: Rc<RefCell<Vec<Overlay>>>,
    toolbar_pool: Rc<ToolbarWidgetPool>,
    toolbar_items: Rc<RefCell<Vec<String>>>,
    toolbar_display_mode: Rc<Cell<ToolbarDisplayMode>>,
    toolbar_customizer: Rc<ToolbarCustomizerSheet>,
    sidebar: Rc<Sidebar>,
    path_bar: Rc<PathBar>,
    status_bar: Rc<StatusBar>,
    terminal_drawer: Rc<crate::terminal_drawer::TerminalDrawer>,
    show_sidebar: Rc<Cell<bool>>,
    force_show_tab_bar: Rc<Cell<bool>>,
    show_path_bar: Rc<Cell<bool>>,
    show_status_bar: Rc<Cell<bool>>,
    current_top_inset: Rc<Cell<i32>>,
    current_bottom_inset: Rc<Cell<i32>>,
    tabs: Rc<RefCell<Vec<BranchesTab>>>,
    active_tab_id: Rc<RefCell<u64>>,
    next_tab_id: Rc<Cell<u64>>,
    win_weak_holder: Rc<RefCell<Weak<BranchesWindow>>>,
    tab_bar_box: GtkBox,
    tabs_strip: GtkBox,
    trash_banner_box: GtkBox,
    search_criteria_bar: GtkBox,
    criteria_kind_btns: Rc<Vec<(String, ToggleButton)>>,
    criteria_computer_btn: ToggleButton,
    criteria_recursive_btn: ToggleButton,
    last_sync_desktop_docs: Rc<Cell<bool>>,
    last_remove_trash_30_days: Rc<Cell<bool>>,
    last_search_scope: Rc<RefCell<String>>,
    view_options_window: Rc<RefCell<Option<Rc<crate::view_options::ViewOptionsWindow>>>>,
    tab_stack: Stack,
    split_btn: Button,
    back_btn: Button,
    forward_btn: Button,
    title_label: Label,
    view_mode_icon: Image,
    view_mode_inline_label: Label,
    view_mode_segments: Rc<Vec<(&'static str, Button)>>,
    quick_look: Rc<QuickLook>,
    job_ui: Rc<JobUiController>,
    group_by_action: gio::SimpleAction,
    sort_by_action: gio::SimpleAction,
    sort_order_action: gio::SimpleAction,
    search_recursive_action: gio::SimpleAction,
    search_field: crate::toolbar_layout::SearchField,
    search_entry: SearchEntry,
    search_toggle_btn: Button,
    search_expanded: Rc<Cell<bool>>,
    search_anim_progress: Rc<Cell<f64>>,
    search_anim_gen: Rc<Cell<u64>>,
    syncing_ui: Rc<Cell<bool>>,
    _config_monitor: Option<gio::FileMonitor>,
}

impl BranchesWindow {
    /// Abre una ventana en el sitio que se eligió para las nuevas en los ajustes de Branches.
    pub fn open_default(app: &Application, home: &Path) {
        let cfg = malus_de_common::config::BranchesConfig::load();
        let target = crate::settings_window::resolve_new_window_startup_path(&cfg.new_window_target, home);
        let recents = target.is_none();
        let window = Self::new(app, target.unwrap_or_else(|| home.to_path_buf()));
        if recents {
            window.show_recents();
        }
        window.present();
    }

    /// Sincroniza el margen inferior del contenido con la altura del pie translúcido. En vista
    /// dividida el margen va en el `Paned` (como el superior); si no, dentro de cada panel.
    fn apply_bottom_inset_to_tab(&self, tab: &BranchesTab) {
        let inset = self.current_bottom_inset.get();
        if *tab.split_view_active.borrow() {
            tab.split_paned.set_margin_bottom(inset);
            tab.primary_pane.set_bottom_inset(0);
            tab.secondary_pane.set_bottom_inset(0);
        } else {
            tab.split_paned.set_margin_bottom(0);
            tab.primary_pane.set_bottom_inset(inset);
            tab.secondary_pane.set_bottom_inset(inset);
        }
    }

    pub fn new(app: &Application, initial_path: PathBuf) -> Rc<Self> {
        let window = ApplicationWindow::builder()
            .application(app)
            .title("Branches")
            .default_width(1080)
            .default_height(680)
            .decorated(true)
            .css_classes(["branches-window"])
            .build();

        // Ocultar barra CSD tradicional para usar el layout auténtico de macOS Finder
        let dummy_titlebar = GtkBox::builder().visible(false).build();
        window.set_titlebar(Some(&dummy_titlebar));

        let win_weak_holder: Rc<RefCell<Weak<BranchesWindow>>> = Rc::new(RefCell::new(Weak::new()));
        let job_ui = JobUiController::new(
            {
                let w_ref = win_weak_holder.clone();
                Rc::new(move |select_name, clear_cut| {
                    // Aunque la ventana que lo pidió ya esté cerrada.
                    if clear_cut {
                        crate::operations::clear_clipboard();
                    }
                    if let Some(w) = w_ref.borrow().upgrade() {
                        if let Some(name) = select_name {
                            w.active_pane().queue_select_name_active(&name);
                        }
                        w.reload_all_panes();
                        w.refresh_all_cut_states();
                    }
                })
            },
            {
                let w_for_err = window.clone();
                Rc::new(move |err| {
                    tracing::error!("Operación de archivo fallida: {}", err);
                    let is_perm = crate::fs_backend::is_permission_error_message(&err);
                    let title = if is_perm {
                        malus_de_common::i18n::t("branches.errors.operation_permission_title")
                    } else {
                        malus_de_common::i18n::t("branches.errors.operation_failed_title")
                    };
                    // Si se cerró, en otra de Branches; y si no queda ninguna, con un aviso.
                    let open = Some(w_for_err.clone())
                        .filter(|w| w.is_visible())
                        .or_else(|| active_open_window().map(|w| w.window.clone()));
                    match open {
                        Some(w) => show_branches_alert_modal(Some(w.upcast_ref()), title, &err, is_perm),
                        None => crate::job_ui::notify(title, &err),
                    }
                })
            },
        );

        let es_ui = malus_de_common::is_spanish_locale();
        let mut mode_switchers: Vec<(gtk4::Widget, gtk4::Widget)> = Vec::new();
        let mut make_dual_content = |icon_name: &str, text: &str, show_chevron: bool| -> GtkBox {
            let content = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(2)
                .halign(Align::Center)
                .valign(Align::Center)
                .build();
            let icon_wrap = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(1)
                .halign(Align::Center)
                .valign(Align::Center)
                .build();
            let img = Image::from_icon_name(icon_name);
            img.set_pixel_size(TOOLBAR_ICON_PX);
            icon_wrap.append(&img);
            if show_chevron {
                let chev = Image::from_icon_name("pan-down-symbolic");
                chev.set_pixel_size(10);
                icon_wrap.append(&chev);
            }
            let lbl = Label::builder()
                .label(text)
                .visible(false)
                .valign(Align::Center)
                .css_classes(["branches-tool-inline-label"])
                .build();
            content.append(&icon_wrap);
            content.append(&lbl);
            mode_switchers.push((icon_wrap.upcast(), lbl.upcast()));
            content
        };

        // 1. Botones de navegación [ < | > ] agrupados en cápsula estilo Finder
        let nav_box = crate::glass_pill::GlassPill::new_box();
        nav_box.add_css_class("linked");
        nav_box.add_css_class("branches-nav-group");

        let back_btn = Button::builder()
            .child(&make_dual_content(
                "go-previous-symbolic",
                if es_ui { "Atrás" } else { "Back" },
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.back_tooltip"))
            .css_classes(["branches-nav-btn"])
            .sensitive(false)
            .build();

        let forward_btn = Button::builder()
            .child(&make_dual_content(
                "go-next-symbolic",
                if es_ui { "Adelante" } else { "Forward" },
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.forward_tooltip"))
            .css_classes(["branches-nav-btn"])
            .sensitive(false)
            .build();

        let nav_divider = GtkBox::new(Orientation::Vertical, 0);
        nav_divider.add_css_class("branches-pill-divider");
        nav_divider.set_valign(Align::Center);

        nav_box.append(&back_btn);
        nav_box.append(&nav_divider);
        nav_box.append(&forward_btn);

        // 2. Título de directorio con icono proxy arrastrable en hover y menú de jerarquía (Super+clic / clic derecho)
        let title_box = GtkBox::new(Orientation::Horizontal, 5);
        title_box.set_valign(Align::Center);
        title_box.add_css_class("branches-header-title-box");

        let title_proxy_icon = Image::builder()
            .icon_name("folder-symbolic")
            .pixel_size(15)
            .valign(Align::Center)
            .css_classes(["branches-title-proxy-icon"])
            .build();
        {
            let drag = DragSource::new();
            drag.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
            let bw_proxy = win_weak_holder.clone();
            drag.connect_prepare(move |_, _, _| {
                let bw = bw_proxy.borrow().upgrade()?;
                let pane = bw.active_pane();
                if pane.is_recents()
                    || pane.is_applications()
                    || pane.is_all_tags()
                    || pane.is_malus_link()
                {
                    return None;
                }
                let p = pane.current_path();
                let list = gdk::FileList::from_array(&[gio::File::for_path(&p)]);
                Some(gdk::ContentProvider::for_value(&list.to_value()))
            });
            title_proxy_icon.add_controller(drag);
        }
        {
            let motion = gtk4::EventControllerMotion::new();
            let tb_e = title_box.downgrade();
            motion.connect_enter(move |_, _, _| {
                if let Some(tb) = tb_e.upgrade() {
                    tb.add_css_class("hovered");
                }
            });
            let tb_l = title_box.downgrade();
            motion.connect_leave(move |_| {
                if let Some(tb) = tb_l.upgrade() {
                    tb.remove_css_class("hovered");
                }
            });
            title_box.add_controller(motion);
        }
        {
            let click = GestureClick::new();
            click.set_button(0);
            let bw_hier = win_weak_holder.clone();
            let tb_hier = title_box.downgrade();
            click.connect_pressed(move |g, _n, _x, _y| {
                let btn = g.current_button();
                let mods = g.current_event_state();
                let is_hierarchy_trigger = btn == gdk::BUTTON_SECONDARY
                    || (btn == gdk::BUTTON_PRIMARY
                        && mods.intersects(
                            gdk::ModifierType::SUPER_MASK
                                | gdk::ModifierType::META_MASK
                                | gdk::ModifierType::CONTROL_MASK,
                        ));
                if !is_hierarchy_trigger {
                    return;
                }
                let Some(bw) = bw_hier.borrow().upgrade() else {
                    return;
                };
                let Some(anchor) = tb_hier.upgrade() else {
                    return;
                };
                g.set_state(gtk4::EventSequenceState::Claimed);
                bw.show_title_hierarchy_popover(&anchor);
            });
            title_box.add_controller(click);
        }
        title_box.append(&title_proxy_icon);

        let title_label = Label::builder()
            .label("Branches")
            .css_classes(["branches-header-title"])
            .valign(Align::Center)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(26)
            .build();
        title_box.append(&title_label);

        // 3. Selector de vistas: una cápsula con un botón por vista o, si no cabe, un solo botón con el
        // icono de la elegida, cuyo menú se abre encima de él.
        let view_segments_pill = crate::glass_pill::GlassPill::new_box();
        view_segments_pill.add_css_class("linked");
        view_segments_pill.add_css_class("branches-view-segments");
        let mut view_mode_segments: Vec<(&'static str, Button)> = Vec::new();
        for (idx, (mode_id, icon_name, label_key, shortcut, es_name, en_name)) in VIEW_MODES.into_iter().enumerate() {
            if idx > 0 {
                let divider = GtkBox::new(Orientation::Vertical, 0);
                divider.add_css_class("branches-pill-divider");
                divider.set_valign(Align::Center);
                view_segments_pill.append(&divider);
            }
            let btn = Button::builder()
                .child(&make_dual_content(icon_name, if es_ui { es_name } else { en_name }, false))
                .tooltip_text(format!("{} ({shortcut})", malus_de_common::i18n::t(label_key)))
                .valign(Align::Center)
                .css_classes(["branches-tool-btn"])
                .build();
            let bw_vm = win_weak_holder.clone();
            btn.connect_clicked(move |_| {
                if let Some(bw) = bw_vm.borrow().upgrade() {
                    bw.set_active_view_mode(mode_id);
                }
            });
            view_segments_pill.append(&btn);
            view_mode_segments.push((mode_id, btn));
        }
        let view_mode_segments = Rc::new(view_mode_segments);

        let view_icon_wrap = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        let view_mode_icon = Image::from_icon_name("view-grid-symbolic");
        view_mode_icon.set_pixel_size(TOOLBAR_ICON_PX);
        view_icon_wrap.append(&view_mode_icon);
        view_icon_wrap.append(&malus_de_ui::select::up_down());
        let view_mode_inline_label = Label::builder()
            .label(if es_ui { "Iconos" } else { "Icons" })
            .visible(false)
            .valign(Align::Center)
            .css_classes(["branches-tool-inline-label"])
            .build();
        let view_btn_content = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(2)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();
        view_btn_content.append(&view_icon_wrap);
        view_btn_content.append(&view_mode_inline_label);
        let view_mode_switcher_pair: (gtk4::Widget, gtk4::Widget) = (
            view_icon_wrap.upcast(),
            view_mode_inline_label.clone().upcast(),
        );
        let view_compact_btn = Button::builder()
            .child(&view_btn_content)
            .tooltip_text(ToolbarItemKind::View.label())
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();
        {
            let bw_vm = win_weak_holder.clone();
            let icon = view_mode_icon.clone();
            view_compact_btn.connect_clicked(move |btn| {
                if let Some(bw) = bw_vm.borrow().upgrade() {
                    bw.open_view_mode_menu(btn, &icon);
                }
            });
        }
        let view_compact_pill = crate::glass_pill::GlassPill::new_box();
        view_compact_pill.add_css_class("branches-toolbar-solo-pill");
        view_compact_pill.append(&view_compact_btn);
        let view_box = crate::toolbar_layout::ViewSwitcher::new(&view_segments_pill, &view_compact_pill);

        // 3b. Cápsula de agrupación (menú «Grupo» estilo Finder: Ninguno / separador / criterios)
        let sort_pill_box = crate::glass_pill::GlassPill::new_box();
        sort_pill_box.add_css_class("branches-toolbar-solo-pill");

        let group_popover = Popover::builder()
            .css_classes(["malus-popover-menu"])
            .build();
        let group_pop_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(4)
            .margin_end(4)
            .build();
        let mut group_checks_vec: Vec<(crate::state::GroupBy, Image)> = Vec::new();
        let group_items: [(crate::state::GroupBy, &'static str); 10] = [
            (crate::state::GroupBy::None, "branches.menu.group_none"),
            (crate::state::GroupBy::Name, "branches.menu.sort_name"),
            (crate::state::GroupBy::Kind, "branches.menu.sort_kind"),
            (
                crate::state::GroupBy::Application,
                "branches.menu.sort_application",
            ),
            (
                crate::state::GroupBy::DateLastOpened,
                "branches.menu.sort_date_last_opened",
            ),
            (
                crate::state::GroupBy::DateAdded,
                "branches.menu.sort_date_added",
            ),
            (
                crate::state::GroupBy::DateModified,
                "branches.menu.sort_date_modified",
            ),
            (
                crate::state::GroupBy::DateCreated,
                "branches.menu.sort_date_created",
            ),
            (crate::state::GroupBy::Size, "branches.menu.sort_size"),
            (crate::state::GroupBy::Tags, "branches.menu.sort_tags"),
        ];
        for (idx, (group_variant, label_key)) in group_items.into_iter().enumerate() {
            if idx == 1 {
                let sep = gtk4::Separator::new(Orientation::Horizontal);
                sep.add_css_class("menu-separator");
                group_pop_box.append(&sep);
            }
            let row = GtkBox::new(Orientation::Horizontal, 8);
            let check = Image::builder()
                .icon_name("object-select-symbolic")
                .pixel_size(12)
                .width_request(14)
                .valign(Align::Center)
                .opacity(if group_variant == crate::state::GroupBy::None {
                    1.0
                } else {
                    0.0
                })
                .build();
            let lbl = Label::builder()
                .label(malus_de_common::i18n::t(label_key))
                .xalign(0.0)
                .hexpand(true)
                .build();
            row.append(&check);
            row.append(&lbl);
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            let bw_grp = win_weak_holder.clone();
            let pop_c = group_popover.clone();
            let target_id = group_variant.as_str();
            btn.connect_clicked(move |_| {
                pop_c.popdown();
                if let Some(bw) = bw_grp.borrow().upgrade() {
                    bw.group_by_action.activate(Some(&target_id.to_variant()));
                }
            });
            group_pop_box.append(&btn);
            group_checks_vec.push((group_variant, check));
        }
        malus_de_ui::popover::set_content(&group_popover, &group_pop_box);
        {
            let bw_grp_show = win_weak_holder.clone();
            let checks = Rc::new(group_checks_vec);
            group_popover.connect_show(move |_| {
                let active_group = bw_grp_show
                    .borrow()
                    .upgrade()
                    .map(|bw| bw.active_pane().group_by())
                    .unwrap_or(crate::state::GroupBy::None);
                for (variant, check) in checks.iter() {
                    check.set_opacity(if *variant == active_group { 1.0 } else { 0.0 });
                }
            });
        }

        let sort_menu_btn = MenuButton::builder()
            .child(&make_dual_content(
                "view-sort-ascending-symbolic",
                ToolbarItemKind::Group.label(),
                true,
            ))
            .tooltip_text(if es_ui {
                "Agrupar elementos"
            } else {
                "Group items"
            })
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .popover(&group_popover)
            .build();
        sort_pill_box.append(&sort_menu_btn);

        // 4. Botón de división de pantalla (Split View Dual Pane) en su propia cápsula
        let split_pill_box = crate::glass_pill::GlassPill::new_box();
        split_pill_box.add_css_class("branches-toolbar-solo-pill");

        let split_btn = Button::builder()
            .child(&make_dual_content(
                "sidebar-show-right-symbolic",
                ToolbarItemKind::Split.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.split_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn", "branches-split-btn"])
            .build();
        split_pill_box.append(&split_btn);

        // 5. Botón de Compartir (Share) — deshabilitado sin selección, agrupado con Etiquetas y Acción
        let share_menu_btn = MenuButton::builder()
            .child(&make_dual_content(
                "document-send-symbolic",
                ToolbarItemKind::Share.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.share_tooltip"))
            .sensitive(false)
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Popover con flecha estilo Finder (240 pt de ancho, como en macOS)
        let crate::finder_popover::FinderPopover {
            popover: share_popover,
            body: share_box,
        } = crate::finder_popover::new("branches-share-popover", 240);
        {
            let bw_share = win_weak_holder.clone();
            let sb = share_box.clone();
            let sp = share_popover.clone();
            share_popover.connect_show(move |_| {
                if let Some(bw) = bw_share.borrow().upgrade() {
                    bw.populate_share_popover(&sb, &sp);
                }
            });
        }
        share_menu_btn.set_popover(Some(&share_popover));

        // 6. Botón de Información (Inspector "Obtener información")
        let info_btn = Button::builder()
            .child(&make_dual_content(
                "dialog-information-symbolic",
                ToolbarItemKind::GetInfo.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.get_info_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // 7. Menú de Acciones y Opciones (...) — dinámico contextual estilo Finder
        let action_menu_btn = MenuButton::builder()
            .child(&make_dual_content(
                "view-more-symbolic",
                ToolbarItemKind::Action.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.actions_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        let action_popover = gtk4::Popover::builder()
            .css_classes(["malus-popover-menu", "branches-action-popover"])
            .build();
        let action_box = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(1)
            .width_request(256)
            .build();
        malus_de_ui::popover::set_content(&action_popover, &action_box);
        let action_submenus: Rc<RefCell<Vec<Popover>>> = Rc::new(RefCell::new(Vec::new()));
        {
            let subs_close = action_submenus.clone();
            action_popover.connect_closed(move |_| {
                for sp in subs_close.borrow_mut().drain(..) {
                    if sp.is_visible() {
                        sp.popdown();
                    }
                    if sp.parent().is_some() {
                        sp.unparent();
                    }
                }
            });
        }
        {
            let bw_act = win_weak_holder.clone();
            let ab = action_box.clone();
            let ap = action_popover.clone();
            let subs_show = action_submenus.clone();
            action_popover.connect_show(move |_| {
                if let Some(bw) = bw_act.borrow().upgrade() {
                    bw.populate_action_popover(&ab, &ap, &subs_show);
                }
            });
        }
        action_menu_btn.set_popover(Some(&action_popover));

        // 8. Botón de búsqueda con crecimiento suave a campo squircle y repliegue al hacer clic fuera
        let search_container = GtkBox::new(Orientation::Horizontal, 0);
        search_container.set_valign(Align::Center);
        search_container.set_halign(Align::End);
        search_container.add_css_class("branches-search-container");

        let search_entry = SearchEntry::builder()
            .placeholder_text(if es_ui { "Buscar" } else { "Search" })
            .width_chars(1)
            .hexpand(true)
            .halign(Align::Fill)
            .vexpand(false)
            .css_classes(["branches-search-entry", "mui-glass-input"])
            .build();

        let search_toggle_btn = Button::builder()
            .child(&make_dual_content(
                "system-search-symbolic",
                ToolbarItemKind::Search.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.search_tooltip"))
            .valign(Align::Center)
            .halign(Align::End)
            .css_classes(["branches-tool-btn", "branches-search-btn"])
            .build();

        // El botón y el campo comparten cápsula: al desplegarse es la misma, que se ensancha.
        let search_field = crate::toolbar_layout::SearchField::new(&search_toggle_btn, &search_entry);
        let search_pill = crate::glass_pill::GlassPill::new_box();
        search_pill.add_css_class("branches-toolbar-solo-pill");
        search_pill.append(&search_field);
        search_container.append(&search_pill);

        // 8b. Herramientas personalizables adicionales (paleta «Personalizar barra de herramientas…»)
        let make_solo_pill = || {
            let b = crate::glass_pill::GlassPill::new_box();
            b.add_css_class("branches-toolbar-solo-pill");
            b
        };

        // Ruta (desplegable jerárquico de carpetas contenedoras estilo Finder)
        let path_pill_box = make_solo_pill();
        let path_popover = Popover::builder()
            .css_classes(["malus-popover-menu"])
            .build();
        let path_pop_box = GtkBox::new(Orientation::Vertical, 1);
        malus_de_ui::popover::set_content(&path_popover, &path_pop_box);
        let path_menu_btn = MenuButton::builder()
            .child(&make_dual_content(
                "folder-symbolic",
                ToolbarItemKind::Path.label(),
                true,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.path_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .popover(&path_popover)
            .build();
        {
            let bw_path_pop = win_weak_holder.clone();
            let pop_box = path_pop_box.clone();
            let pop_ref = path_popover.clone();
            path_popover.connect_show(move |_| {
                while let Some(child) = pop_box.first_child() {
                    pop_box.remove(&child);
                }
                let Some(bw) = bw_path_pop.borrow().upgrade() else {
                    return;
                };
                let current = bw.active_pane().current_path();
                let mut chain: Vec<PathBuf> = Vec::new();
                let mut cursor = Some(current.as_path());
                while let Some(p) = cursor {
                    chain.push(p.to_path_buf());
                    cursor = p.parent();
                }
                for (depth, ancestor) in chain.into_iter().enumerate() {
                    let display = if ancestor == std::path::Path::new("/") {
                        malus_de_common::i18n::t("branches.app.root_disk_name").to_string()
                    } else {
                        ancestor
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("/")
                            .to_string()
                    };
                    let row = GtkBox::new(Orientation::Horizontal, 6);
                    let ic = Image::from_icon_name(if depth == 0 {
                        "folder-open-symbolic"
                    } else if ancestor == std::path::Path::new("/") {
                        "drive-harddisk-symbolic"
                    } else {
                        "folder-symbolic"
                    });
                    ic.set_pixel_size(14);
                    let lbl = Label::builder()
                        .label(&display)
                        .xalign(0.0)
                        .hexpand(true)
                        .build();
                    row.append(&ic);
                    row.append(&lbl);
                    let btn = Button::builder()
                        .child(&row)
                        .has_frame(false)
                        .css_classes(["popover-menu-item"])
                        .build();
                    malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
                    let bw_nav = bw_path_pop.clone();
                    let pop_close = pop_ref.clone();
                    let target = ancestor.clone();
                    btn.connect_clicked(move |_| {
                        pop_close.popdown();
                        if let Some(bw) = bw_nav.borrow().upgrade() {
                            bw.active_pane().navigate_to(target.clone());
                        }
                    });
                    pop_box.append(&btn);
                }
            });
        }
        path_pill_box.append(&path_menu_btn);

        // Expulsar
        let eject_btn = Button::builder()
            .child(&make_dual_content(
                "media-eject-symbolic",
                ToolbarItemKind::Eject.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.eject_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();
        {
            let bw_eject = win_weak_holder.clone();
            eject_btn.connect_clicked(move |_| {
                if let Some(bw) = bw_eject.borrow().upgrade() {
                    bw.eject_active_or_selected_mount();
                }
            });
        }

        // Nueva carpeta
        let new_folder_btn = Button::builder()
            .child(&make_dual_content(
                "folder-new-symbolic",
                ToolbarItemKind::NewFolder.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.new_folder_tooltip"))
            .action_name("win.new_folder")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Eliminar (Mover a la Papelera)
        let delete_btn = Button::builder()
            .child(&make_dual_content(
                "user-trash-symbolic",
                ToolbarItemKind::Delete.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.delete_tooltip"))
            .action_name("win.trash")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Conectar al servidor
        let connect_btn = Button::builder()
            .child(&make_dual_content(
                "network-server-symbolic",
                ToolbarItemKind::Connect.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.connect_tooltip"))
            .action_name("win.connect_server")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Vista rápida (Quick Look)
        let quick_look_btn = Button::builder()
            .child(&make_dual_content(
                "view-reveal-symbolic",
                ToolbarItemKind::QuickLook.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.quick_look_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();
        {
            let bw_ql = win_weak_holder.clone();
            quick_look_btn.connect_clicked(move |_| {
                if let Some(bw) = bw_ql.borrow().upgrade() {
                    bw.toggle_quick_look();
                }
            });
        }

        // Editar etiquetas — deshabilitado sin selección, popover estilo Finder con buscador y lista de colores
        let crate::finder_popover::FinderPopover {
            popover: tags_direct_popover,
            body: tags_direct_box,
        } = crate::finder_popover::new("branches-tags-popover", 226);
        {
            let bw_tags = win_weak_holder.clone();
            let tb = tags_direct_box.clone();
            let tp = tags_direct_popover.clone();
            tags_direct_popover.connect_show(move |_| {
                if let Some(bw) = bw_tags.borrow().upgrade() {
                    bw.populate_tags_popover(&tb, &tp);
                }
            });
        }
        let tags_menu_btn = MenuButton::builder()
            .child(&make_dual_content(
                "tag-symbolic",
                ToolbarItemKind::Tags.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.tags_tooltip"))
            .sensitive(false)
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .popover(&tags_direct_popover)
            .build();

        // PollenDrop (AirDrop equivalente en Malus DE)
        let malus_link_btn = Button::builder()
            .child(&make_dual_content(
                "network-wireless-symbolic",
                ToolbarItemKind::MalusLink.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.malus_link_tooltip"))
            .action_name("win.share_malus_link")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Abrir en Terminal
        let terminal_btn = Button::builder()
            .child(&make_dual_content(
                "utilities-terminal-symbolic",
                ToolbarItemKind::Terminal.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.terminal_tooltip"))
            .action_name("win.open_terminal")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Mostrar archivos ocultos
        let hidden_files_btn = Button::builder()
            .child(&make_dual_content(
                "view-conceal-symbolic",
                ToolbarItemKind::HiddenFiles.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar_customizer.hidden_files_tooltip"))
            .action_name("win.toggle_hidden")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        // Nueva pestaña
        let toolbar_new_tab_btn = Button::builder()
            .child(&make_dual_content(
                "tab-new-symbolic",
                ToolbarItemKind::NewTab.label(),
                false,
            ))
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.new_tab_tooltip"))
            .action_name("win.new_tab")
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .build();

        drop(make_dual_content);
        mode_switchers.push(view_mode_switcher_pair);

        let toolbar_pool = Rc::new(ToolbarWidgetPool {
            nav_box,
            title_box,
            path_pill_box,
            view_box,
            sort_pill_box,
            split_pill_box,
            share_menu_btn,
            info_btn: info_btn.clone(),
            action_menu_btn,
            eject_btn,
            new_folder_btn,
            delete_btn,
            connect_btn,
            quick_look_btn,
            tags_menu_btn,
            malus_link_btn,
            terminal_btn,
            hidden_files_btn,
            toolbar_new_tab_btn,
            search_container,
            mode_switchers,
        });

        // 9. Contenedor principal con sidebar translúcida flotante sobre el contenido
        // (los archivos desplazados a la izquierda pasan detrás y se desenfocan suavemente).
        // Barras inferiores
        let initial_icon_size = malus_de_common::config::BranchesConfig::load().icon_size;
        let status_bar = Rc::new(StatusBar::new(initial_icon_size));
        let quick_look = QuickLook::new();

        let win_weak_for_nav = win_weak_holder.clone();

        let sidebar = Rc::new(Sidebar::new(
            {
                let w_clone = win_weak_for_nav.clone();
                move |p| {
                    if let Some(w) = w_clone.borrow().upgrade() {
                        w.active_pane().navigate_to(p);
                    }
                }
            },
            {
                let w_clone = win_weak_for_nav.clone();
                move || {
                    if let Some(w) = w_clone.borrow().upgrade() {
                        w.show_recents();
                    }
                }
            },
            {
                let w_clone = win_weak_for_nav.clone();
                move || {
                    if let Some(w) = w_clone.borrow().upgrade() {
                        w.show_applications();
                    }
                }
            },
            {
                let w_clone = win_weak_for_nav.clone();
                move |tag_name| {
                    if let Some(w) = w_clone.borrow().upgrade() {
                        w.show_tag(&tag_name);
                    }
                }
            },
            {
                let w_clone = win_weak_for_nav.clone();
                move || {
                    if let Some(w) = w_clone.borrow().upgrade() {
                        w.reload_all_panes();
                    }
                }
            },
            {
                let w_clone = win_weak_for_nav.clone();
                move || {
                    w_clone
                        .borrow()
                        .upgrade()
                        .map(|w| w.active_pane().current_path())
                        .unwrap_or_else(|| PathBuf::from("/"))
                }
            },
        ));

        let path_bar = Rc::new(PathBar::new({
            let w_clone = win_weak_for_nav.clone();
            move |p| {
                if let Some(w) = w_clone.borrow().upgrade() {
                    w.active_pane().navigate_to(p);
                }
            }
        }));

        let es = malus_de_common::is_spanish_locale();

        // Barra de pestañas estilo macOS Finder (se muestra automáticamente al abrir 2+ pestañas)
        let tab_bar_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .css_classes(["branches-tab-bar"])
            .hexpand(true)
            .visible(false)
            .build();

        let tabs_strip = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .homogeneous(true)
            .hexpand(true)
            .valign(Align::Center)
            .css_classes(["branches-tabs-strip"])
            .build();

        let new_tab_btn = Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(if es {
                "Nueva pestaña (Ctrl+T)"
            } else {
                "New Tab (Ctrl+T)"
            })
            .valign(Align::Center)
            .has_frame(false)
            .css_classes(["branches-tab-add-btn"])
            .build();
        tab_bar_box.append(&tabs_strip);
        tab_bar_box.append(&new_tab_btn);

        // Barra del basurero, como la del Finder: el título a la izquierda y «Vaciar» a la
        // derecha (se muestra cuando la ruta activa es Trash/files; restaurar está en el menú
        // contextual de cada elemento).
        let trash_banner_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .css_classes(["branches-trash-banner"])
            .hexpand(true)
            .visible(false)
            .build();
        let trash_banner_lbl = Label::builder()
            .label(malus_de_common::i18n::t("branches.sidebar.trash"))
            .halign(Align::Start)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["branches-trash-banner-label"])
            .build();
        let empty_banner_btn = Button::builder()
            .label(malus_de_common::i18n::t("branches.app.trash_empty_btn"))
            .action_name("win.empty_trash")
            .valign(Align::Center)
            .css_classes(["branches-trash-empty-btn"])
            .build();
        trash_banner_box.append(&trash_banner_lbl);
        trash_banner_box.append(&empty_banner_btn);

        let tab_stack = Stack::builder()
            .transition_type(StackTransitionType::None)
            .hexpand(true)
            .vexpand(true)
            .build();

        let initial_cfg = malus_de_common::config::BranchesConfig::load();

        // ==========================================
        // ENSAMBLAJE DEL PANEL IZQUIERDO (SIDEBAR ACRÍLICA ANIMADA)
        // ==========================================
        let left_pane = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .width_request(BRANCHES_SIDEBAR_WIDTH)
            .css_classes(["branches-sidebar-pane"])
            .hexpand(false)
            .vexpand(true)
            .build();

        // El semáforo flotante queda anclado arriba a la izquierda en `root_overlay` para
        // mantenerse quieto y visible antes de las flechas `< >` al ocultar la barra lateral.
        let window_controls_start = WindowControls::builder()
            .side(PackType::Start)
            .valign(Align::Center)
            .build();

        let controls_box = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["branches-sidebar-windowcontrols"])
            .valign(Align::Center)
            .build();
        controls_box.append(&window_controls_start);

        let traffic_handle = WindowHandle::builder()
            .halign(Align::Start)
            .valign(Align::Start)
            .child(&controls_box)
            .build();

        // Espaciador superior de la barra lateral para arrastrar ventana bajo el semáforo
        let sidebar_top_spacer = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["branches-sidebar-windowcontrols"])
            .build();
        let sidebar_top_handle = WindowHandle::builder()
            .child(&sidebar_top_spacer)
            .build();

        sidebar.widget().set_vexpand(true);
        sidebar.widget().set_hexpand(true);
        let sidebar_frosted = malus_de_ui::frosted_header::FrostedHeaderOverlay::new(
            sidebar.widget(),
            &sidebar_top_handle,
            24.0,
            4.0,
            malus_de_ui::frosted_header::FrostedHeaderKind::GlassSidebar,
        );
        left_pane.append(&sidebar_frosted);

        let sidebar_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideRight)
            .transition_duration(240)
            .reveal_child(initial_cfg.show_sidebar)
            .halign(Align::Start)
            .valign(Align::Fill)
            .hexpand(false)
            .vexpand(true)
            .child(&left_pane)
            .build();

        // ==========================================
        // ENSAMBLAJE DEL PANEL DERECHO (CONTENIDO OPACO)
        // ==========================================
        let right_pane = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["branches-content-pane"])
            .hexpand(true)
            .vexpand(true)
            .build();

        let header_toolbar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(7)
            .css_classes(["branches-header-toolbar"])
            .valign(Align::Center)
            .build();

        // Espaciador animado antes de las flechas `< >` para acomodar el semáforo cuando
        // se oculta la barra lateral (solo cuando los botones de ventana están a la izquierda).
        let toolbar_traffic_spacer = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .width_request(69)
            .margin_end(10)
            .build();
        let toolbar_traffic_revealer = gtk4::Revealer::builder()
            .transition_type(gtk4::RevealerTransitionType::SlideRight)
            .transition_duration(240)
            .reveal_child(!initial_cfg.show_sidebar)
            .valign(Align::Center)
            .child(&toolbar_traffic_spacer)
            .build();

        let has_start_controls = !window_controls_start.is_empty();
        traffic_handle.set_visible(has_start_controls);
        toolbar_traffic_revealer.set_visible(has_start_controls);
        {
            let traffic_h = traffic_handle.clone();
            let toolbar_rev = toolbar_traffic_revealer.clone();
            window_controls_start.connect_empty_notify(move |wc| {
                let visible = !wc.is_empty();
                traffic_h.set_visible(visible);
                toolbar_rev.set_visible(visible);
            });
        }

        // Menú `»` con los botones que no caben.
        let overflow_popover = Popover::builder().css_classes(["malus-popover-menu"]).build();
        let overflow_btn = MenuButton::builder()
            .child(&crate::toolbar_layout::overflow_glyph())
            .tooltip_text(malus_de_common::i18n::t("branches.toolbar.more_tooltip"))
            .valign(Align::Center)
            .css_classes(["branches-tool-btn"])
            .popover(&overflow_popover)
            .build();
        {
            let bw_more = win_weak_holder.clone();
            overflow_popover.connect_show(move |pop| {
                if let Some(bw) = bw_more.borrow().upgrade() {
                    bw.populate_toolbar_overflow(pop);
                }
            });
        }
        let overflow_pill = crate::glass_pill::GlassPill::new_box();
        overflow_pill.add_css_class("branches-toolbar-solo-pill");
        overflow_pill.add_css_class("branches-toolbar-overflow-pill");
        overflow_pill.append(&overflow_btn);

        let toolbar_items_box = crate::toolbar_layout::ToolbarRow::new(&overflow_pill);
        toolbar_items_box.set_valign(Align::Center);
        toolbar_items_box.set_hexpand(true);
        toolbar_items_box.add_css_class("branches-toolbar-items-box");

        let toolbar_drop_indicator = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .width_request(3)
            .height_request(28)
            .halign(Align::Start)
            .valign(Align::Center)
            .visible(false)
            .can_target(false)
            .css_classes(["branches-toolbar-drop-indicator"])
            .build();

        let toolbar_items_overlay = Overlay::new();
        toolbar_items_overlay.set_hexpand(true);
        toolbar_items_overlay.set_valign(Align::Center);
        toolbar_items_overlay.set_child(Some(&toolbar_items_box));
        toolbar_items_overlay.add_overlay(&toolbar_drop_indicator);

        let window_controls_end = WindowControls::builder()
            .side(PackType::End)
            .valign(Align::Center)
            .build();
        window_controls_end.set_visible(!window_controls_end.is_empty());
        window_controls_end.connect_empty_notify(|wc| {
            wc.set_visible(!wc.is_empty());
        });

        header_toolbar.append(&toolbar_traffic_revealer);
        header_toolbar.append(&toolbar_items_overlay);
        header_toolbar.append(&window_controls_end);

        let header_handle = WindowHandle::builder()
            .child(&header_toolbar)
            .hexpand(true)
            .build();
        let header_slot = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .hexpand(true)
            .build();
        header_slot.append(&header_handle);
        let search_criteria_bar = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .css_classes(["branches-search-criteria-bar"])
            .build();
        let criteria_lbl = Label::builder()
            .label(if es_ui { "Criterios:" } else { "Criteria:" })
            .css_classes(["branches-criteria-label"])
            .build();
        search_criteria_bar.append(&criteria_lbl);

        let mut criteria_kind_btns: Vec<(String, ToggleButton)> = Vec::new();
        for (id, lbl_es, lbl_en) in [
            ("all", "Todo", "All"),
            ("folders", "Carpetas", "Folders"),
            ("images", "Imágenes", "Images"),
            ("documents", "Documentos", "Documents"),
            ("videos", "Vídeos", "Videos"),
            ("audio", "Audio", "Audio"),
            ("archives", "Archivos", "Archives"),
        ] {
            let chip = ToggleButton::builder()
                .label(if es_ui { lbl_es } else { lbl_en })
                .active(id == "all")
                .css_classes(["branches-criteria-chip"])
                .build();
            search_criteria_bar.append(&chip);
            criteria_kind_btns.push((id.to_string(), chip));
        }
        let criteria_kind_btns = Rc::new(criteria_kind_btns);
        for (id, chip) in criteria_kind_btns.iter() {
            let bw_chip = win_weak_holder.clone();
            let chips_ref = criteria_kind_btns.clone();
            let filter_id = id.clone();
            chip.connect_toggled(move |btn| {
                if !btn.is_active() {
                    if !chips_ref.iter().any(|(_, b)| b.is_active()) {
                        btn.set_active(true);
                    }
                    return;
                }
                for (other_id, other_btn) in chips_ref.iter() {
                    if *other_id != filter_id && other_btn.is_active() {
                        other_btn.set_active(false);
                    }
                }
                if let Some(bw) = bw_chip.borrow().upgrade() {
                    if !bw.syncing_ui.get() {
                        let filter = if filter_id == "all" {
                            None
                        } else {
                            Some(filter_id.clone())
                        };
                        bw.active_pane().set_kind_filter(filter);
                        bw.sync_active_tab_ui();
                    }
                }
            });
        }

        let criteria_spacer = GtkBox::new(Orientation::Horizontal, 0);
        criteria_spacer.set_hexpand(true);
        search_criteria_bar.append(&criteria_spacer);

        let criteria_computer_btn = ToggleButton::builder()
            .label(if es_ui { "Este equipo" } else { "This Computer" })
            .css_classes(["branches-criteria-chip"])
            .build();
        let criteria_recursive_btn = ToggleButton::builder()
            .label(if es_ui { "Subcarpetas" } else { "Subfolders" })
            .css_classes(["branches-criteria-chip"])
            .build();
        {
            let bw_comp = win_weak_holder.clone();
            let rec_btn_c = criteria_recursive_btn.clone();
            criteria_computer_btn.connect_toggled(move |btn| {
                if let Some(bw) = bw_comp.borrow().upgrade() {
                    if !bw.syncing_ui.get() {
                        let on = btn.is_active();
                        bw.active_pane().set_search_computer_scope(on);
                        if on && !rec_btn_c.is_active() {
                            bw.syncing_ui.set(true);
                            rec_btn_c.set_active(true);
                            bw.syncing_ui.set(false);
                        }
                    }
                }
            });
        }
        {
            let bw_rec = win_weak_holder.clone();
            let comp_btn_c = criteria_computer_btn.clone();
            criteria_recursive_btn.connect_toggled(move |btn| {
                if let Some(bw) = bw_rec.borrow().upgrade() {
                    if !bw.syncing_ui.get() {
                        let on = btn.is_active();
                        if !on && comp_btn_c.is_active() {
                            bw.syncing_ui.set(true);
                            comp_btn_c.set_active(false);
                            bw.syncing_ui.set(false);
                            bw.active_pane().set_search_computer_scope(false);
                        }
                        bw.active_pane().set_search_recursive(on);
                    }
                }
            });
        }
        search_criteria_bar.append(&criteria_computer_btn);
        search_criteria_bar.append(&criteria_recursive_btn);

        let criteria_save_btn = Button::builder()
            .label(malus_de_common::i18n::t("branches.finder_extra.smart_folder_save_btn"))
            .css_classes(["branches-criteria-save-btn"])
            .build();
        {
            let bw_save = win_weak_holder.clone();
            criteria_save_btn.connect_clicked(move |_| {
                if let Some(bw) = bw_save.borrow().upgrade() {
                    bw.open_save_smart_folder_dialog();
                }
            });
        }
        search_criteria_bar.append(&criteria_save_btn);

        let criteria_close_btn = Button::builder()
            .icon_name("window-close-symbolic")
            .has_frame(false)
            .tooltip_text(if es_ui {
                "Ocultar criterios de búsqueda"
            } else {
                "Hide Search Criteria"
            })
            .build();
        {
            let bar_ref = search_criteria_bar.clone();
            let bw_close = win_weak_holder.clone();
            criteria_close_btn.connect_clicked(move |_| {
                bar_ref.set_visible(false);
                if let Some(bw) = bw_close.borrow().upgrade() {
                    bw.active_pane().set_kind_filter(None);
                    bw.sync_active_tab_ui();
                }
            });
        }
        search_criteria_bar.append(&criteria_close_btn);

        let terminal_drawer = crate::terminal_drawer::TerminalDrawer::new(
            initial_path.clone(),
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move |open| {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        if open {
                            bw.toolbar_pool.terminal_btn.add_css_class("active");
                        } else {
                            bw.toolbar_pool.terminal_btn.remove_css_class("active");
                        }
                    }
                })
            },
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move |path| {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.active_pane().navigate_to(path);
                    }
                })
            },
        );

        let right_top_chrome = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(false)
            .build();
        right_top_chrome.append(&header_slot);
        right_top_chrome.append(&tab_bar_box);
        right_top_chrome.append(&trash_banner_box);
        right_top_chrome.append(&search_criteria_bar);

        let current_top_inset = Rc::new(Cell::new(52i32));
        let right_frosted = malus_de_ui::frosted_header::FrostedHeaderOverlay::new(
            &tab_stack,
            &right_top_chrome,
            24.0,
            6.0,
            malus_de_ui::frosted_header::FrostedHeaderKind::Content,
        );
        {
            let bw_inset = win_weak_holder.clone();
            let top_inset_cell = current_top_inset.clone();
            right_frosted.connect_header_height_changed(move |hh| {
                let next = hh.max(0);
                if top_inset_cell.replace(next) != next {
                    if let Some(bw) = bw_inset.borrow().upgrade() {
                        for tab in bw.tabs.borrow().iter() {
                            if *tab.split_view_active.borrow() {
                                tab.split_paned.set_margin_top(next);
                                tab.primary_pane.set_top_inset(0);
                                tab.secondary_pane.set_top_inset(0);
                            } else {
                                tab.split_paned.set_margin_top(0);
                                tab.primary_pane.set_top_inset(next);
                                tab.secondary_pane.set_top_inset(next);
                            }
                        }
                    }
                }
            });
        }

        // Pie flotante estilo Finder (Tahoe): terminal, ruta y barra de estado quedan sobre el
        // contenido, que se desplaza por debajo con desenfoque progresivo y velo translúcido.
        let bottom_chrome = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .hexpand(true)
            .vexpand(false)
            .build();
        bottom_chrome.append(terminal_drawer.widget());
        bottom_chrome.append(path_bar.widget());
        bottom_chrome.append(status_bar.widget());
        right_frosted.set_footer(&bottom_chrome);
        right_frosted.set_uniform(true);
        right_frosted.set_hairlines(true);

        let current_bottom_inset = Rc::new(Cell::new(0i32));
        {
            let bw_inset = win_weak_holder.clone();
            let bottom_inset_cell = current_bottom_inset.clone();
            right_frosted.connect_footer_height_changed(move |fh| {
                let next = fh.max(0);
                if bottom_inset_cell.replace(next) != next {
                    if let Some(bw) = bw_inset.borrow().upgrade() {
                        for tab in bw.tabs.borrow().iter() {
                            bw.apply_bottom_inset_to_tab(tab);
                        }
                    }
                }
            });
        }

        right_pane.append(&right_frosted);

        let split_host = frosted_sidebar::BranchesSplitBox::new(&right_pane, &sidebar_revealer);

        let toolbar_customizer = ToolbarCustomizerSheet::new(
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move |item_id| {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.quick_add_toolbar_item(&item_id);
                    }
                })
            },
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move || {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.restore_default_toolbar();
                    }
                })
            },
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move |idx| {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.remove_toolbar_item_at(idx);
                    }
                })
            },
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move |mode| {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.set_toolbar_display_mode(mode, true);
                    }
                })
            },
            {
                let bw_w = win_weak_holder.clone();
                Rc::new(move || {
                    if let Some(bw) = bw_w.borrow().upgrade() {
                        bw.close_customize_toolbar();
                    }
                })
            },
        );

        let root_overlay = Overlay::new();
        root_overlay.set_child(Some(&split_host));
        root_overlay.add_overlay(&traffic_handle);
        root_overlay.add_overlay(toolbar_customizer.top_scrim_widget());
        root_overlay.add_overlay(toolbar_customizer.widget());
        window.set_child(Some(&root_overlay));

        let config_file =
            gio::File::for_path(malus_de_common::config::BranchesConfig::config_path());
        let config_monitor = config_file
            .monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)
            .ok();

        let group_by_action = gio::SimpleAction::new_stateful(
            "group_by",
            Some(glib::VariantTy::STRING),
            &"none".to_variant(),
        );
        let sort_by_action = gio::SimpleAction::new_stateful(
            "sort_by",
            Some(glib::VariantTy::STRING),
            &"name".to_variant(),
        );
        let sort_order_action = gio::SimpleAction::new_stateful(
            "sort_order",
            Some(glib::VariantTy::STRING),
            &"asc".to_variant(),
        );
        let search_recursive_action =
            gio::SimpleAction::new_stateful("search_recursive", None, &false.to_variant());

        header_slot.set_visible(initial_cfg.show_toolbar);
        path_bar.widget().set_visible(initial_cfg.show_path_bar);
        status_bar.widget().set_visible(initial_cfg.show_status_bar);

        crate::views::set_show_all_filename_extensions(initial_cfg.show_all_filename_extensions);
        crate::operations::sync_desktop_and_documents_links(initial_cfg.sync_desktop_and_documents);
        if initial_cfg.remove_trash_after_30_days {
            std::thread::spawn(|| {
                let _ = crate::operations::purge_expired_trash_items(30);
            });
        }

        let initial_toolbar_items = initial_cfg.normalized_toolbar_items();
        let initial_toolbar_display_mode =
            ToolbarDisplayMode::from_config_str(initial_cfg.normalized_toolbar_display_mode());

        let branches_window = Rc::new(Self {
            window,
            root_overlay,
            right_pane,
            sidebar_revealer,
            toolbar_traffic_revealer,
            header_slot,
            header_toolbar,
            header_handle,
            toolbar_items_box,
            toolbar_drop_indicator,
            toolbar_slot_widgets: Rc::new(RefCell::new(Vec::new())),
            toolbar_pool,
            toolbar_items: Rc::new(RefCell::new(initial_toolbar_items)),
            toolbar_display_mode: Rc::new(Cell::new(initial_toolbar_display_mode)),
            toolbar_customizer,
            sidebar,
            path_bar,
            status_bar,
            terminal_drawer,
            show_sidebar: Rc::new(Cell::new(initial_cfg.show_sidebar)),
            force_show_tab_bar: Rc::new(Cell::new(initial_cfg.show_tab_bar)),
            show_path_bar: Rc::new(Cell::new(initial_cfg.show_path_bar)),
            show_status_bar: Rc::new(Cell::new(initial_cfg.show_status_bar)),
            current_top_inset,
            current_bottom_inset,
            tabs: Rc::new(RefCell::new(Vec::new())),
            active_tab_id: Rc::new(RefCell::new(0)),
            next_tab_id: Rc::new(Cell::new(1)),
            win_weak_holder: win_weak_holder.clone(),
            tab_bar_box,
            tabs_strip,
            trash_banner_box,
            search_criteria_bar,
            criteria_kind_btns,
            criteria_computer_btn,
            criteria_recursive_btn,
            last_sync_desktop_docs: Rc::new(Cell::new(initial_cfg.sync_desktop_and_documents)),
            last_remove_trash_30_days: Rc::new(Cell::new(initial_cfg.remove_trash_after_30_days)),
            last_search_scope: Rc::new(RefCell::new(initial_cfg.search_scope.clone())),
            view_options_window: Rc::new(RefCell::new(None)),
            tab_stack,
            split_btn,
            back_btn,
            forward_btn,
            title_label,
            view_mode_icon,
            view_mode_inline_label,
            view_mode_segments,
            quick_look,
            job_ui,
            group_by_action,
            sort_by_action,
            sort_order_action,
            search_recursive_action,
            search_field: search_field.clone(),
            search_entry: search_entry.clone(),
            search_toggle_btn: search_toggle_btn.clone(),
            search_expanded: Rc::new(Cell::new(false)),
            search_anim_progress: Rc::new(Cell::new(0.0)),
            search_anim_gen: Rc::new(Cell::new(0)),
            syncing_ui: Rc::new(Cell::new(false)),
            _config_monitor: config_monitor.clone(),
        });

        *win_weak_holder.borrow_mut() = Rc::downgrade(&branches_window);

        if let Some(ref monitor) = config_monitor {
            let bw_cfg = Rc::downgrade(&branches_window);
            monitor.connect_changed(move |_, _, _, _| {
                if let Some(bw) = bw_cfg.upgrade() {
                    let cfg = malus_de_common::config::BranchesConfig::load();
                    bw.apply_branches_config(&cfg);
                }
            });
        }

        // Conectar botón "+" de la barra de pestañas
        let bw_new_tab = branches_window.clone();
        new_tab_btn.connect_clicked(move |_| {
            bw_new_tab.open_new_tab_matching_active();
        });

        // Conectar botones de navegación (clic + historial con pulsación larga o clic derecho)
        let bw_back = branches_window.clone();
        branches_window.back_btn.connect_clicked(move |_| {
            bw_back.active_pane().go_back();
        });
        Self::attach_history_menu(&branches_window, &branches_window.back_btn, true);

        let bw_fwd = branches_window.clone();
        branches_window.forward_btn.connect_clicked(move |_| {
            bw_fwd.active_pane().go_forward();
        });
        Self::attach_history_menu(&branches_window, &branches_window.forward_btn, false);

        let bw_swipe = Rc::downgrade(&branches_window);
        crate::page_swipe::attach(&branches_window.window, move |back| {
            if let Some(bw) = bw_swipe.upgrade() {
                let pane = bw.pane_under_pointer();
                if back { pane.go_back() } else { pane.go_forward() };
            }
        });

        // Conectar deslizador de zoom de iconos de la barra de estado (estilo macOS Tahoe)
        {
            let bw_zoom = Rc::downgrade(&branches_window);
            let pending_save: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));
            branches_window
                .status_bar
                .connect_icon_size_changed(move |new_size| {
                    let mut cfg = malus_de_common::config::BranchesConfig::load();
                    cfg.icon_size = new_size;
                    if let Some(bw) = bw_zoom.upgrade() {
                        bw.apply_branches_config(&cfg);
                    }
                    if let Some(prev) = pending_save.take() {
                        prev.remove();
                    }
                    let slot = pending_save.clone();
                    let id = glib::timeout_add_local_once(
                        std::time::Duration::from_millis(160),
                        move || {
                            slot.set(None);
                            let mut c = malus_de_common::config::BranchesConfig::load();
                            c.icon_size = new_size;
                            let _ = c.save();
                        },
                    );
                    pending_save.set(Some(id));
                });
        }

        // Conectar Split View toggle
        let bw_split = branches_window.clone();
        branches_window.split_btn.connect_clicked(move |_| {
            bw_split.toggle_split_view();
        });

        // Conectar botón de Información (Obtener Información / Get Info)
        let bw_info = branches_window.clone();
        info_btn.connect_clicked(move |_| {
            bw_info.open_get_info(None);
        });

        // Conectar botón de búsqueda <-> input squircle y repliegue al hacer clic fuera
        let bw_search_open = branches_window.clone();
        branches_window.search_toggle_btn.connect_clicked(move |_| {
            bw_search_open.expand_search();
        });

        let bw_stop = branches_window.clone();
        search_entry.connect_stop_search(move |_| {
            bw_stop.collapse_search(true);
        });

        let bw_search = branches_window.clone();
        search_entry.connect_search_changed(move |entry| {
            let query = entry.text().to_string();
            if query.is_empty() {
                bw_search.search_toggle_btn.remove_css_class("has-query");
            } else {
                bw_search.search_toggle_btn.add_css_class("has-query");
            }
            if !bw_search.syncing_ui.get() {
                bw_search.active_pane().set_search_query(query);
            }
        });

        let outside_click = GestureClick::new();
        outside_click.set_button(0);
        outside_click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let bw_outside = branches_window.clone();
        outside_click.connect_pressed(move |g, _n, x, y| {
            if !bw_outside.is_search_expanded() {
                return;
            }
            if let Some(win_w) = g.widget() {
                if let Some(picked) = win_w.pick(x, y, gtk4::PickFlags::DEFAULT) {
                    let search_w: &gtk4::Widget = bw_outside.toolbar_pool.search_container.upcast_ref();
                    if picked == *search_w || picked.is_ancestor(search_w) {
                        return;
                    }
                }
            }
            bw_outside.collapse_search(false);
        });
        branches_window.window.add_controller(outside_click);

        // Conectar acciones del menú
        branches_window.setup_actions();

        // Conectar atajos de teclado
        branches_window.setup_keybindings();

        // Ensamblar barra de herramientas personalizable + Drag & Drop + menú contextual
        branches_window.rebuild_toolbar();
        branches_window.attach_toolbar_dnd();
        branches_window.attach_toolbar_context_menu();

        // Aplicar margen de barra lateral antes de crear la primera pestaña
        branches_window.apply_sidebar_inset(initial_cfg.show_sidebar);

        {
            let td_close = branches_window.terminal_drawer.clone();
            let ql_close = branches_window.quick_look.clone();
            branches_window.window.connect_close_request(move |_| {
                td_close.shutdown();
                // El Quick Look es una ventana aparte: cerrarlo junto con su ventana de Branches.
                ql_close.close();
                let remaining = OPEN_BRANCHES_WINDOWS.with(|cell| {
                    cell.borrow().iter().filter(|w| w.upgrade().is_some()).count()
                });
                if remaining <= 1 {
                    LAST_BRANCHES_GRAFT_KEY.with(|c| *c.borrow_mut() = None);
                    std::thread::spawn(|| {
                        clear_branches_graft_activity();
                    });
                }
                glib::Propagation::Proceed
            });
        }

        // Crear la primera pestaña con la ruta inicial
        branches_window.open_new_tab(Some(initial_path));

        {
            let bw_active = Rc::downgrade(&branches_window);
            branches_window
                .window
                .connect_is_active_notify(move |win| {
                    if win.is_active() {
                        if let Some(bw) = bw_active.upgrade() {
                            bw.publish_menu_state(true);
                        }
                    }
                });
        }

        OPEN_BRANCHES_WINDOWS.with(|cell| {
            cell.borrow_mut().push(Rc::downgrade(&branches_window));
        });

        branches_window.publish_menu_state(true);
        branches_window
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn apply_graft_view_mode(&self, mode: &str) {
        if matches!(mode, "icon" | "list" | "column" | "gallery") {
            self.active_pane().set_view_mode(mode);
        }
    }

    fn apply_sidebar_inset(&self, visible: bool) {
        let inset = if visible { BRANCHES_SIDEBAR_WIDTH } else { 0 };
        if visible {
            self.right_pane.add_css_class("sidebar-visible");
        } else {
            self.right_pane.remove_css_class("sidebar-visible");
        }
        self.header_slot.set_margin_start(inset);
        self.tab_bar_box.set_margin_start(inset);
        self.trash_banner_box.set_margin_start(inset);
        self.search_criteria_bar.set_margin_start(inset);
        self.terminal_drawer.set_sidebar_inset(inset);
        self.path_bar.widget().set_margin_start(inset);
        self.status_bar.widget().set_margin_start(inset);

        for tab in self.tabs.borrow().iter() {
            let split_active = *tab.split_view_active.borrow();
            if split_active {
                tab.split_paned.set_margin_start(inset);
                tab.primary_pane.set_sidebar_inset(0);
            } else {
                tab.split_paned.set_margin_start(0);
                tab.primary_pane.set_sidebar_inset(inset);
            }
            tab.secondary_pane.set_sidebar_inset(0);
        }
    }

    fn set_sidebar_visible(&self, visible: bool) {
        self.show_sidebar.set(visible);
        self.sidebar_revealer.set_reveal_child(visible);
        self.toolbar_traffic_revealer.set_reveal_child(!visible);
        self.apply_sidebar_inset(visible);
    }

    pub fn apply_branches_config(&self, cfg: &malus_de_common::config::BranchesConfig) {
        if self.force_show_tab_bar.get() != cfg.show_tab_bar {
            self.force_show_tab_bar.set(cfg.show_tab_bar);
            self.refresh_tab_bar_visibility();
        }
        if self.show_sidebar.get() != cfg.show_sidebar {
            self.set_sidebar_visible(cfg.show_sidebar);
        }
        if self.header_slot.is_visible() != cfg.show_toolbar {
            self.header_slot.set_visible(cfg.show_toolbar);
        }
        let next_items = cfg.normalized_toolbar_items();
        let next_mode = ToolbarDisplayMode::from_config_str(cfg.normalized_toolbar_display_mode());
        let toolbar_changed =
            *self.toolbar_items.borrow() != next_items || self.toolbar_display_mode.get() != next_mode;
        if toolbar_changed {
            *self.toolbar_items.borrow_mut() = next_items;
            self.toolbar_display_mode.set(next_mode);
            self.rebuild_toolbar();
            if self.toolbar_customizer.is_open() {
                let title = self.title_label.label().to_string();
                self.toolbar_customizer.refresh(
                    &self.toolbar_items.borrow(),
                    self.toolbar_display_mode.get(),
                    &title,
                );
            }
        }
        if self.show_path_bar.get() != cfg.show_path_bar {
            self.show_path_bar.set(cfg.show_path_bar);
            self.sync_path_bar_for_active_pane();
        }
        if self.show_status_bar.get() != cfg.show_status_bar {
            self.show_status_bar.set(cfg.show_status_bar);
            self.status_bar.widget().set_visible(cfg.show_status_bar);
            self.status_bar.widget().queue_resize();
        }
        self.status_bar.set_icon_size_value(cfg.icon_size);

        let ext_changed =
            crate::views::set_show_all_filename_extensions(cfg.show_all_filename_extensions);
        if self.last_sync_desktop_docs.replace(cfg.sync_desktop_and_documents)
            != cfg.sync_desktop_and_documents
        {
            crate::operations::sync_desktop_and_documents_links(cfg.sync_desktop_and_documents);
        }
        if !self
            .last_remove_trash_30_days
            .replace(cfg.remove_trash_after_30_days)
            && cfg.remove_trash_after_30_days
        {
            std::thread::spawn(|| {
                let _ = crate::operations::purge_expired_trash_items(30);
            });
        }
        let scope_changed = {
            let mut prev = self.last_search_scope.borrow_mut();
            if *prev != cfg.search_scope {
                *prev = cfg.search_scope.clone();
                true
            } else {
                false
            }
        };

        let panes: Vec<Rc<FolderPane>> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| [t.primary_pane.clone(), t.secondary_pane.clone()])
            .collect();
        for pane in panes {
            pane.apply_branches_config(cfg);
            if scope_changed {
                match cfg.search_scope.trim() {
                    malus_de_common::config::BranchesConfig::SEARCH_SCOPE_COMPUTER => {
                        pane.set_search_computer_scope(true);
                    }
                    malus_de_common::config::BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER => {
                        pane.set_search_computer_scope(false);
                        pane.set_search_recursive(false);
                    }
                    _ => {}
                }
            }
        }
        if ext_changed {
            self.reload_all_panes();
        }
        if scope_changed {
            self.sync_active_tab_ui();
        }
        self.publish_menu_state(false);
    }

    fn persist_toolbar_config(&self) {
        let mut cfg = malus_de_common::config::BranchesConfig::load();
        cfg.toolbar_items = self.toolbar_items.borrow().clone();
        cfg.toolbar_display_mode = self.toolbar_display_mode.get().as_config_str().to_string();
        let _ = cfg.save();
    }

    fn rebuild_toolbar(&self) {
        self.toolbar_pool.detach_all();
        self.toolbar_items_box.clear();
        self.toolbar_slot_widgets.borrow_mut().clear();

        let mode = self.toolbar_display_mode.get();
        let customizing = self.toolbar_customizer.is_open();
        self.toolbar_items_box.set_locked(customizing);
        self.toolbar_pool.apply_display_mode(mode);

        if mode == ToolbarDisplayMode::IconAndText {
            self.header_toolbar
                .add_css_class("toolbar-mode-icon-and-text");
        } else {
            self.header_toolbar
                .remove_css_class("toolbar-mode-icon-and-text");
        }
        if mode == ToolbarDisplayMode::TextOnly {
            self.header_toolbar.add_css_class("toolbar-mode-text-only");
        } else {
            self.header_toolbar
                .remove_css_class("toolbar-mode-text-only");
        }
        if customizing {
            self.header_toolbar
                .add_css_class("branches-toolbar-customizing");
        } else {
            self.header_toolbar
                .remove_css_class("branches-toolbar-customizing");
        }

        let build_slot = |idx: usize, kind: ToolbarItemKind, control: gtk4::Widget, include_caption: bool| -> Overlay {
            let slot_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .valign(Align::Center)
                .halign(if kind == ToolbarItemKind::FlexibleSpace {
                    Align::Fill
                } else {
                    Align::Center
                })
                .hexpand(kind == ToolbarItemKind::FlexibleSpace)
                .css_classes(["branches-toolbar-slot"])
                .build();
            slot_box.append(&control);

            if include_caption {
                let caption = Label::builder()
                    .label(kind.label())
                    .halign(Align::Center)
                    .css_classes(["branches-toolbar-slot-caption"])
                    .build();
                slot_box.append(&caption);
            }

            let slot_overlay = Overlay::new();
            slot_overlay.set_valign(Align::Center);
            slot_overlay.set_hexpand(kind == ToolbarItemKind::FlexibleSpace);
            slot_overlay.set_child(Some(&slot_box));

            if customizing {
                let drag_shield = GtkBox::builder()
                    .halign(Align::Fill)
                    .valign(Align::Fill)
                    .hexpand(true)
                    .vexpand(true)
                    .css_classes(if kind.is_removable() {
                        &["branches-toolbar-drag-shield"][..]
                    } else {
                        &["branches-toolbar-drag-shield", "anchored"][..]
                    })
                    .build();
                if kind.is_removable() {
                    drag_shield.set_cursor_from_name(Some("grab"));
                    let drag_source = DragSource::builder()
                        .actions(gdk::DragAction::MOVE)
                        .build();
                    drag_source.set_propagation_phase(gtk4::PropagationPhase::Capture);
                    drag_source.connect_prepare(move |_, _, _| {
                        let payload = ToolbarDragPayload::Move(idx).encode();
                        Some(gdk::ContentProvider::for_value(&payload.to_value()))
                    });
                    {
                        let slot_b = slot_box.clone();
                        drag_source.connect_drag_begin(move |_, drag| {
                            slot_b.add_css_class("dragging-origin");
                            let icon = DragIcon::for_drag(drag);
                            let ghost =
                                build_drag_icon_widget(build_item_preview(kind, false), false);
                            icon.set_child(Some(&ghost));
                        });
                    }
                    {
                        let slot_b = slot_box.clone();
                        drag_source.connect_drag_end(move |_, _, _| {
                            slot_b.remove_css_class("dragging-origin");
                        });
                    }
                    {
                        let bw_cancel = self.win_weak_holder.clone();
                        drag_source.connect_drag_cancel(move |_, _, reason| {
                            if reason == gdk::DragCancelReason::NoTarget {
                                let bw_c = bw_cancel.clone();
                                glib::idle_add_local_once(move || {
                                    if let Some(bw) = bw_c.borrow().upgrade() {
                                        if bw.toolbar_customizer.is_open() {
                                            bw.remove_toolbar_item_at(idx);
                                        }
                                    }
                                });
                                return true;
                            }
                            false
                        });
                    }
                    drag_shield.add_controller(drag_source);
                }
                slot_overlay.add_overlay(&drag_shield);
            }
            slot_overlay
        };

        let items = self.toolbar_items.borrow().clone();
        let mut idx = 0usize;
        while idx < items.len() {
            let Some(kind) = ToolbarItemKind::from_id(&items[idx]) else {
                idx += 1;
                continue;
            };

            // Agrupar botones de acción adyacentes en una sola cápsula compartida estilo Finder
            // (ej. Compartir | Editar etiquetas | Acción) manteniendo cada botón arrastrable por separado.
            if kind.is_pill_groupable() && mode != ToolbarDisplayMode::IconAndText {
                let start = idx;
                while idx < items.len()
                    && ToolbarItemKind::from_id(&items[idx])
                        .is_some_and(ToolbarItemKind::is_pill_groupable)
                {
                    idx += 1;
                }
                let run_len = idx - start;
                let pill_box = crate::glass_pill::GlassPill::new_box();
                if run_len > 1 {
                    pill_box.add_css_class("linked");
                    pill_box.add_css_class("branches-action-pill");
                } else {
                    pill_box.add_css_class("branches-toolbar-solo-pill");
                }
                let mut kinds = Vec::new();
                for item_idx in start..idx {
                    let Some(rk) = ToolbarItemKind::from_id(&items[item_idx]) else {
                        continue;
                    };
                    let Some(w) = self.toolbar_pool.widget_for(rk) else {
                        continue;
                    };
                    let slot_overlay = build_slot(item_idx, rk, w.clone(), false);
                    self.toolbar_slot_widgets
                        .borrow_mut()
                        .push(slot_overlay.clone());
                    pill_box.append(&slot_overlay);
                    kinds.push(rk);
                }
                self.toolbar_items_box.append(&pill_box, Role::Collapsible, kinds);
                continue;
            }

            let control: gtk4::Widget = match kind {
                ToolbarItemKind::Space => {
                    let sp = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .width_request(28)
                        .height_request(28)
                        .valign(Align::Center)
                        .halign(Align::Center)
                        .css_classes(if customizing {
                            &["branches-toolbar-space", "customizing"][..]
                        } else {
                            &["branches-toolbar-space"][..]
                        })
                        .build();
                    sp.upcast()
                }
                ToolbarItemKind::FlexibleSpace => {
                    let fsp = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .hexpand(true)
                        .halign(Align::Fill)
                        .valign(Align::Center)
                        .height_request(28)
                        .css_classes(if customizing {
                            &["branches-toolbar-flex-space", "customizing"][..]
                        } else {
                            &["branches-toolbar-flex-space"][..]
                        })
                        .build();
                    if customizing {
                        let glyph = create_flexible_space_graphic(44, 24);
                        glyph.set_hexpand(true);
                        fsp.append(&glyph);
                    }
                    fsp.upcast()
                }
                _ => match self.toolbar_pool.widget_for(kind) {
                    Some(w) if kind.is_pill_groupable() => {
                        let solo = crate::glass_pill::GlassPill::new_box();
                        solo.add_css_class("branches-toolbar-solo-pill");
                        solo.append(w);
                        solo.upcast()
                    }
                    Some(w) => w.clone(),
                    None => {
                        idx += 1;
                        continue;
                    }
                },
            };

            let show_caption = (mode == ToolbarDisplayMode::IconAndText
                && kind.shows_caption_in_toolbar())
                || (customizing
                    && matches!(
                        kind,
                        ToolbarItemKind::Space | ToolbarItemKind::FlexibleSpace
                    ));
            let slot_overlay = build_slot(idx, kind, control, show_caption);
            self.toolbar_slot_widgets
                .borrow_mut()
                .push(slot_overlay.clone());
            let role = match kind {
                ToolbarItemKind::BackForward | ToolbarItemKind::Search => Role::Fixed,
                ToolbarItemKind::Title => Role::Title,
                ToolbarItemKind::FlexibleSpace => Role::Flexible,
                ToolbarItemKind::Space => Role::Space,
                ToolbarItemKind::View => Role::Compactable,
                _ => Role::Collapsible,
            };
            self.toolbar_items_box.append(&slot_overlay, role, vec![kind]);
            idx += 1;
        }
    }

    /// Llena el menú `»` con los botones que ahora no caben en la barra.
    fn populate_toolbar_overflow(self: &Rc<Self>, popover: &Popover) {
        // El botón de dentro del `MenuButton`: colgado de este, el menú prestado se cerraría al abrirse.
        let Some(anchor) = popover.parent().and_then(|p| find_plain_button(&p)) else { return };
        let list = GtkBox::new(Orientation::Vertical, 1);
        for kind in self.toolbar_items_box.hidden_kinds() {
            let Some(widget) = self.toolbar_pool.widget_for(kind).cloned() else { continue };
            let menu = find_menu_button(&widget);
            let opens_menu = menu.is_some() || kind == ToolbarItemKind::View;
            let row = GtkBox::new(Orientation::Horizontal, 8);
            let icon = if kind == ToolbarItemKind::View {
                self.view_mode_icon.icon_name().map(|n| n.to_string())
            } else {
                Some(kind.icon_name().to_string())
            };
            let image = Image::builder().pixel_size(14).valign(Align::Center).build();
            image.set_icon_name(icon.as_deref());
            row.append(&image);
            row.append(&Label::builder().label(kind.label()).xalign(0.0).hexpand(true).build());
            if opens_menu {
                row.append(&Image::builder().icon_name("pan-end-symbolic").pixel_size(10).build());
            }
            let sensitive = menu.as_ref().map_or_else(|| widget.is_sensitive(), |m| m.is_sensitive());
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .sensitive(sensitive)
                .css_classes(["popover-menu-item"])
                .build();
            malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            let (bw, pop, anchor) = (Rc::downgrade(self), popover.clone(), anchor.clone());
            btn.connect_clicked(move |_| {
                pop.popdown();
                let (bw, widget, menu, anchor) = (bw.clone(), widget.clone(), menu.clone(), anchor.clone());
                // Ya cerrado este menú: el botón puede abrir otro.
                glib::idle_add_local_once(move || {
                    let Some(bw) = bw.upgrade() else { return };
                    if kind == ToolbarItemKind::View {
                        bw.open_view_mode_menu(&anchor, &anchor);
                    } else if let Some(menu) = menu {
                        open_borrowed_popover(&menu, anchor.upcast_ref());
                    } else if let Some(button) = find_plain_button(&widget) {
                        button.emit_clicked();
                    }
                });
            });
            list.append(&btn);
        }
        malus_de_ui::popover::set_content(popover, &list);
    }

    /// Menú del selector de vistas, encima de `anchor` y con la fila elegida sobre `icon`.
    fn open_view_mode_menu(self: &Rc<Self>, anchor: &Button, icon: &impl IsA<gtk4::Widget>) {
        let current = self.active_pane().view_mode();
        let current = VIEW_MODES.iter().position(|m| m.0 == current).unwrap_or(0);
        let menu = malus_de_ui::select::Menu::new(true);
        for (idx, (mode_id, icon_name, label_key, ..)) in VIEW_MODES.into_iter().enumerate() {
            let bw = Rc::downgrade(self);
            menu.append_option(malus_de_common::i18n::t(label_key), Some(icon_name), idx == current, move || {
                if let Some(bw) = bw.upgrade() {
                    bw.set_active_view_mode(mode_id);
                }
            });
        }
        // La cápsula se ve elegida mientras el menú está abierto.
        anchor.add_css_class("active");
        anchor.queue_draw();
        let button = anchor.downgrade();
        menu.connect_closed(move || {
            if let Some(button) = button.upgrade() {
                button.remove_css_class("active");
                button.queue_draw();
            }
        });
        menu.popup_on_icon(anchor, icon);
    }

    /// Alterna el contenedor de la barra superior entre `WindowHandle` (modo normal, permite
    /// mover la ventana) y `header_slot` directo (modo personalización, evita que `WindowHandle`
    /// secuestre los gestos de arrastre de elementos de la barra).
    fn set_toolbar_window_drag_enabled(&self, enabled: bool) {
        if enabled {
            if self.header_handle.child().is_none() {
                if self.header_toolbar.parent().is_some() {
                    self.header_slot.remove(&self.header_toolbar);
                }
                self.header_handle.set_child(Some(&self.header_toolbar));
                if self.header_handle.parent().is_none() {
                    self.header_slot.append(&self.header_handle);
                }
            }
        } else if self.header_handle.child().is_some() {
            self.header_handle.set_child(gtk4::Widget::NONE);
            if self.header_handle.parent().is_some() {
                self.header_slot.remove(&self.header_handle);
            }
            if self.header_toolbar.parent().is_none() {
                self.header_slot.append(&self.header_toolbar);
            }
        }
    }

    pub fn open_customize_toolbar(&self) {
        if !self.header_slot.is_visible() {
            self.header_slot.set_visible(true);
            let mut cfg = malus_de_common::config::BranchesConfig::load();
            cfg.show_toolbar = true;
            let _ = cfg.save();
        }
        if self.is_search_expanded() {
            self.collapse_search(false);
        }
        self.set_toolbar_window_drag_enabled(false);
        let tb_height = self.header_toolbar.height().max(52);
        let title = self.title_label.label().to_string();
        self.toolbar_customizer.open(
            tb_height,
            &self.toolbar_items.borrow(),
            self.toolbar_display_mode.get(),
            &title,
        );
        self.rebuild_toolbar();
        let ht = self.header_toolbar.clone();
        let cust = self.toolbar_customizer.clone();
        glib::idle_add_local_once(move || {
            if cust.is_open() {
                let h = ht.height();
                if h > 0 {
                    cust.set_toolbar_height(h);
                }
            }
        });
    }

    pub fn close_customize_toolbar(&self) {
        if !self.toolbar_customizer.is_open() {
            return;
        }
        self.toolbar_drop_indicator.set_visible(false);
        self.toolbar_items_box
            .remove_css_class("drop-default-highlight");
        self.toolbar_customizer.close();
        self.set_toolbar_window_drag_enabled(true);
        self.rebuild_toolbar();
    }

    fn set_toolbar_display_mode(&self, mode: ToolbarDisplayMode, persist: bool) {
        if self.toolbar_display_mode.get() == mode {
            return;
        }
        self.toolbar_display_mode.set(mode);
        self.rebuild_toolbar();
        if self.toolbar_customizer.is_open() {
            let title = self.title_label.label().to_string();
            let tb_height = self.header_toolbar.height().max(52);
            self.toolbar_customizer.set_toolbar_height(tb_height);
            self.toolbar_customizer.refresh(
                &self.toolbar_items.borrow(),
                mode,
                &title,
            );
            let ht = self.header_toolbar.clone();
            let cust = self.toolbar_customizer.clone();
            glib::idle_add_local_once(move || {
                if cust.is_open() {
                    let h = ht.height();
                    if h > 0 {
                        cust.set_toolbar_height(h);
                    }
                }
            });
        }
        if persist {
            self.persist_toolbar_config();
        }
    }

    fn quick_add_toolbar_item(&self, item_id: &str) {
        let mut items = self.toolbar_items.borrow_mut();
        let insert_at = items
            .iter()
            .position(|id| id == "search")
            .unwrap_or(items.len());
        let changed = insert_or_move_item(&mut items, item_id, insert_at);
        drop(items);
        if changed {
            self.persist_toolbar_config();
            self.rebuild_toolbar();
            let title = self.title_label.label().to_string();
            self.toolbar_customizer.refresh(
                &self.toolbar_items.borrow(),
                self.toolbar_display_mode.get(),
                &title,
            );
        }
    }

    fn restore_default_toolbar(&self) {
        *self.toolbar_items.borrow_mut() =
            malus_de_common::config::BranchesConfig::default_toolbar_items();
        self.persist_toolbar_config();
        self.rebuild_toolbar();
        let title = self.title_label.label().to_string();
        self.toolbar_customizer.refresh(
            &self.toolbar_items.borrow(),
            self.toolbar_display_mode.get(),
            &title,
        );
    }

    fn remove_toolbar_item_at(&self, index: usize) {
        let removed = {
            let mut items = self.toolbar_items.borrow_mut();
            remove_item_at(&mut items, index)
        };
        if removed {
            self.persist_toolbar_config();
            self.rebuild_toolbar();
            let title = self.title_label.label().to_string();
            self.toolbar_customizer.refresh(
                &self.toolbar_items.borrow(),
                self.toolbar_display_mode.get(),
                &title,
            );
        }
    }

    fn compute_toolbar_drop_slot(&self, cursor_x: f64) -> (usize, f64) {
        let slots = self.toolbar_slot_widgets.borrow();
        let mut bounds_list: Vec<(f64, f64)> = Vec::with_capacity(slots.len());
        let mut centers: Vec<f64> = Vec::with_capacity(slots.len());
        for slot in slots.iter() {
            if let Some(b) = slot.compute_bounds(&self.toolbar_items_box) {
                let x = b.x() as f64;
                let w = b.width() as f64;
                bounds_list.push((x, w));
                centers.push(x + w * 0.5);
            } else {
                bounds_list.push((0.0, 0.0));
                centers.push(0.0);
            }
        }
        let drop_idx = compute_drop_index(cursor_x, &centers);
        let indicator_x = if bounds_list.is_empty() {
            0.0
        } else if drop_idx == 0 {
            (bounds_list[0].0 - 4.0).max(0.0)
        } else if drop_idx >= bounds_list.len() {
            let (lx, lw) = bounds_list[bounds_list.len() - 1];
            lx + lw + 2.0
        } else {
            let (px, pw) = bounds_list[drop_idx - 1];
            let (nx, _) = bounds_list[drop_idx];
            ((px + pw + nx) * 0.5 - 1.5).max(0.0)
        };
        (drop_idx, indicator_x)
    }

    fn attach_toolbar_dnd(self: &Rc<Self>) {
        let drop_target = DropTarget::new(
            String::static_type(),
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        drop_target.set_propagation_phase(gtk4::PropagationPhase::Capture);

        let update_hover = |bw: &BranchesWindow, target: &DropTarget, x: f64, y: f64| -> gdk::DragAction {
            if !bw.toolbar_customizer.is_open() {
                return gdk::DragAction::empty();
            }
            let local_x = bw
                .header_toolbar
                .compute_point(
                    &bw.toolbar_items_box,
                    &gtk4::graphene::Point::new(x as f32, y as f32),
                )
                .map(|p| p.x() as f64)
                .unwrap_or(x);
            let is_move = target.current_drop().is_some_and(|d| {
                d.actions().contains(gdk::DragAction::MOVE)
                    && !d.actions().contains(gdk::DragAction::COPY)
            });
            let (_idx, indicator_x) = bw.compute_toolbar_drop_slot(local_x);
            bw.toolbar_drop_indicator
                .set_margin_start(indicator_x.round() as i32);
            bw.toolbar_drop_indicator.set_visible(true);
            if is_move {
                gdk::DragAction::MOVE
            } else {
                gdk::DragAction::COPY
            }
        };

        {
            let bw = Rc::downgrade(self);
            drop_target.connect_enter(move |target, x, y| {
                let Some(bw) = bw.upgrade() else {
                    return gdk::DragAction::empty();
                };
                update_hover(&bw, target, x, y)
            });
        }
        {
            let bw = Rc::downgrade(self);
            drop_target.connect_motion(move |target, x, y| {
                let Some(bw) = bw.upgrade() else {
                    return gdk::DragAction::empty();
                };
                update_hover(&bw, target, x, y)
            });
        }
        {
            let bw = Rc::downgrade(self);
            drop_target.connect_leave(move |_| {
                if let Some(bw) = bw.upgrade() {
                    bw.toolbar_drop_indicator.set_visible(false);
                    bw.toolbar_items_box
                        .remove_css_class("drop-default-highlight");
                }
            });
        }
        {
            let bw = Rc::downgrade(self);
            drop_target.connect_drop(move |_, value, x, y| {
                let Some(bw) = bw.upgrade() else {
                    return false;
                };
                bw.toolbar_drop_indicator.set_visible(false);
                bw.toolbar_items_box
                    .remove_css_class("drop-default-highlight");
                if !bw.toolbar_customizer.is_open() {
                    return false;
                }
                let Ok(raw) = value.get::<String>() else {
                    return false;
                };
                let Some(payload) = ToolbarDragPayload::parse(&raw) else {
                    return false;
                };
                let local_x = bw
                    .header_toolbar
                    .compute_point(
                        &bw.toolbar_items_box,
                        &gtk4::graphene::Point::new(x as f32, y as f32),
                    )
                    .map(|p| p.x() as f64)
                    .unwrap_or(x);
                let (drop_idx, _) = bw.compute_toolbar_drop_slot(local_x);
                let bw_apply = bw.clone();
                glib::idle_add_local_once(move || {
                    let changed = match payload {
                        ToolbarDragPayload::Add(item_id) => {
                            let mut items = bw_apply.toolbar_items.borrow_mut();
                            insert_or_move_item(&mut items, &item_id, drop_idx)
                        }
                        ToolbarDragPayload::Move(from_idx) => {
                            let mut items = bw_apply.toolbar_items.borrow_mut();
                            move_item_index(&mut items, from_idx, drop_idx)
                        }
                        ToolbarDragPayload::DefaultSet => {
                            *bw_apply.toolbar_items.borrow_mut() =
                                malus_de_common::config::BranchesConfig::default_toolbar_items();
                            true
                        }
                    };
                    if changed {
                        bw_apply.persist_toolbar_config();
                        bw_apply.rebuild_toolbar();
                        let title = bw_apply.title_label.label().to_string();
                        bw_apply.toolbar_customizer.refresh(
                            &bw_apply.toolbar_items.borrow(),
                            bw_apply.toolbar_display_mode.get(),
                            &title,
                        );
                    }
                });
                true
            });
        }
        self.header_toolbar.add_controller(drop_target);
    }

    fn attach_toolbar_context_menu(self: &Rc<Self>) {
        let right_click = GestureClick::new();
        right_click.set_button(3);
        let bw = Rc::downgrade(self);
        right_click.connect_pressed(move |_, _, x, y| {
            let Some(bw) = bw.upgrade() else {
                return;
            };
            if bw.toolbar_customizer.is_open() {
                return;
            }
            let pop = Popover::builder()
                .css_classes(["malus-popover-menu"])
                .build();
            pop.set_parent(&bw.header_toolbar);
            let rect = gdk::Rectangle::new(x.round() as i32, y.round() as i32, 1, 1);
            pop.set_pointing_to(Some(&rect));

            let vbox = GtkBox::new(Orientation::Vertical, 1);
            let current_mode = bw.toolbar_display_mode.get();
            for (mode, label_key) in [
                (
                    ToolbarDisplayMode::IconAndText,
                    "branches.toolbar_customizer.mode_icon_and_text",
                ),
                (
                    ToolbarDisplayMode::IconOnly,
                    "branches.toolbar_customizer.mode_icon_only",
                ),
                (
                    ToolbarDisplayMode::TextOnly,
                    "branches.toolbar_customizer.mode_text_only",
                ),
            ] {
                let row = GtkBox::new(Orientation::Horizontal, 8);
                let check = Image::builder()
                    .icon_name("object-select-symbolic")
                    .pixel_size(12)
                    .width_request(14)
                    .opacity(if current_mode == mode { 1.0 } else { 0.0 })
                    .build();
                let lbl = Label::builder()
                    .label(malus_de_common::i18n::t(label_key))
                    .xalign(0.0)
                    .hexpand(true)
                    .build();
                row.append(&check);
                row.append(&lbl);
                let btn = Button::builder()
                    .child(&row)
                    .has_frame(false)
                    .css_classes(["popover-menu-item"])
                    .build();
                malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
                let pop_c = pop.clone();
                let bw_m = Rc::downgrade(&bw);
                btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(w) = bw_m.upgrade() {
                        w.set_toolbar_display_mode(mode, true);
                    }
                });
                vbox.append(&btn);
            }

            let sep = Separator::new(Orientation::Horizontal);
            sep.add_css_class("menu-separator");
            vbox.append(&sep);

            let cust_row = GtkBox::new(Orientation::Horizontal, 8);
            let spacer = GtkBox::builder().width_request(14).build();
            let cust_lbl = Label::builder()
                .label(malus_de_common::i18n::t(
                    "branches.toolbar_customizer.customize_menu_item",
                ))
                .xalign(0.0)
                .hexpand(true)
                .build();
            cust_row.append(&spacer);
            cust_row.append(&cust_lbl);
            let cust_btn = Button::builder()
                .child(&cust_row)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            malus_de_ui::button::style(&cust_btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            {
                let pop_c = pop.clone();
                let bw_c = Rc::downgrade(&bw);
                cust_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(w) = bw_c.upgrade() {
                        w.open_customize_toolbar();
                    }
                });
            }
            vbox.append(&cust_btn);

            malus_de_ui::popover::set_content(&pop, &vbox);
            pop.connect_closed(|p| {
                p.unparent();
            });
            pop.popup();
        });
        self.header_toolbar.add_controller(right_click);
    }

    fn eject_active_or_selected_mount(&self) {
        let pane = self.active_pane();
        let parent = Some(self.window.clone().upcast::<gtk4::Window>());
        for item in pane.get_selected_items() {
            if crate::sidebar::eject_mount_for_path(&item.path, parent.clone()) {
                return;
            }
        }
        let curr = pane.current_path();
        if crate::sidebar::eject_mount_for_path(&curr, parent) {
            if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
                pane.navigate_to(home);
            }
        }
    }

    fn sync_toolbar_contextual_sensitivity(&self) {
        if self.tabs.borrow().is_empty() {
            return;
        }
        let pane = self.active_pane();
        let in_malus_link = pane.is_malus_link();
        let selected = pane.get_selected_items();
        let has_sel = !in_malus_link && !selected.is_empty();
        self.toolbar_pool.view_box.set_sensitive(!in_malus_link);
        self.toolbar_pool.sort_pill_box.set_sensitive(!in_malus_link);
        self.toolbar_pool.action_menu_btn.set_sensitive(!in_malus_link);
        self.toolbar_pool.new_folder_btn.set_sensitive(!in_malus_link);
        self.toolbar_pool.info_btn.set_sensitive(!in_malus_link);
        self.toolbar_pool.share_menu_btn.set_sensitive(has_sel);
        self.toolbar_pool.tags_menu_btn.set_sensitive(has_sel);
        self.toolbar_pool.delete_btn.set_sensitive(has_sel);
        self.toolbar_pool.quick_look_btn.set_sensitive(has_sel);

        let curr = pane.current_path();
        let has_ejectable = !in_malus_link
            && (selected
                .iter()
                .any(|item| crate::sidebar::find_ejectable_mount_for_path(&item.path).is_some())
                || crate::sidebar::find_ejectable_mount_for_path(&curr).is_some());
        self.toolbar_pool.eject_btn.set_sensitive(has_ejectable);

        if self.toolbar_customizer.is_open() {
            let title = self.title_label.label().to_string();
            self.toolbar_customizer.refresh(
                &self.toolbar_items.borrow(),
                self.toolbar_display_mode.get(),
                &title,
            );
        }
    }

    /// Filas de la lista de etiquetas con el paso de Finder (19 pt) y el punto a 19 pt del borde.
    fn compact_tag_row(row: &GtkBox) {
        row.set_margin_top(1);
        row.set_margin_bottom(1);
        row.set_margin_start(14);
    }

    /// Icono de «Mostrar todo…» de Finder: dos círculos superpuestos en contorno.
    fn make_show_all_tags_icon() -> DrawingArea {
        let icon = DrawingArea::builder()
            .content_width(13)
            .content_height(11)
            .valign(Align::Center)
            .build();
        icon.set_draw_func(|area, cr, w, h| {
            let fg = area.color();
            cr.set_source_rgba(
                fg.red() as f64,
                fg.green() as f64,
                fg.blue() as f64,
                fg.alpha() as f64 * 0.85,
            );
            cr.set_line_width(1.1);
            let r = (h as f64) * 0.36;
            let cy = h as f64 / 2.0;
            for cx in [r + 0.7, w as f64 - r - 0.7] {
                cr.new_sub_path();
                cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
            }
            let _ = cr.stroke();
        });
        icon
    }

    fn make_tag_dot_area(color_hex: &str, size: i32, active: bool) -> DrawingArea {
        let dot = DrawingArea::builder()
            .content_width(size)
            .content_height(size)
            .valign(Align::Center)
            .halign(Align::Center)
            .build();
        let hex = color_hex.to_string();
        dot.set_draw_func(move |_, cr, w, h| {
            let cx = w as f64 * 0.5;
            let cy = h as f64 * 0.5;
            let base_r = (w.min(h) as f64) * 0.46;
            if hex == "transparent" {
                cr.set_source_rgba(0.56, 0.56, 0.58, 0.65);
                cr.set_line_width(1.25);
                cr.arc(cx, cy, base_r - 1.0, 0.0, std::f64::consts::TAU);
                let _ = cr.stroke();
                return;
            }
            let rgba = gdk::RGBA::parse(&hex)
                .unwrap_or_else(|_| gdk::RGBA::new(0.56, 0.56, 0.58, 1.0));
            if active {
                cr.set_source_rgba(
                    rgba.red() as f64,
                    rgba.green() as f64,
                    rgba.blue() as f64,
                    0.35,
                );
                cr.arc(cx, cy, base_r, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
            let inner_r = if active { base_r * 0.72 } else { base_r * 0.88 };
            cr.set_source_rgba(
                rgba.red() as f64,
                rgba.green() as f64,
                rgba.blue() as f64,
                rgba.alpha() as f64,
            );
            cr.arc(cx, cy, inner_r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        });
        dot
    }

    /// Popover «Compartir» estilo macOS Finder: miniatura + nombre + tipo/tamaño, destinos y Copiar.
    fn populate_share_popover(&self, container: &GtkBox, popover: &Popover) {
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }
        let selected = self.active_pane().get_selected_items();
        if selected.is_empty() {
            popover.popdown();
            return;
        }

        // Encabezado con miniatura, nombre y metadatos ("Imagen PNG · 1.7 MB")
        // Medidas de Finder (pt): miniatura de 40 a 12.5 del borde, título a 62.5, separador a 64.5.
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(10)
            .margin_top(8)
            .margin_bottom(7)
            .margin_start(8)
            .margin_end(8)
            .css_classes(["branches-share-header"])
            .build();

        let thumb_wrap = GtkBox::builder()
            .width_request(40)
            .height_request(38)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["branches-share-thumb"])
            .build();
        thumb_wrap.set_overflow(gtk4::Overflow::Hidden);

        let first = &selected[0];
        let mut added_thumb = false;
        if selected.len() == 1
            && !first.is_dir
            && crate::views::is_desktop_picture_candidate(&first.path)
        {
            if let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(&first.path, 80, 80, true) {
                let tex = gdk::Texture::for_pixbuf(&pixbuf);
                let pic = gtk4::Picture::for_paintable(&tex);
                pic.set_content_fit(gtk4::ContentFit::Contain);
                pic.set_size_request(40, 38);
                thumb_wrap.append(&pic);
                added_thumb = true;
            }
        }
        if !added_thumb {
            let img = Image::from_gicon(&first.gicon);
            img.set_pixel_size(34);
            img.set_halign(Align::Center);
            img.set_valign(Align::Center);
            thumb_wrap.append(&img);
        }
        header.append(&thumb_wrap);

        let meta_col = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(2)
            .valign(Align::Center)
            .hexpand(true)
            .build();

        let (title_text, subtitle_text) = if selected.len() == 1 {
            let sub = if first.is_dir {
                malus_de_common::i18n::t("branches.toolbar_customizer.share_folder_kind")
                    .to_string()
            } else if !first.kind_str.is_empty() && !first.size_str.is_empty() {
                format!("{} · {}", first.kind_str, first.size_str)
            } else if !first.size_str.is_empty() {
                first.size_str.clone()
            } else {
                first.kind_str.clone()
            };
            (first.name.clone(), sub)
        } else {
            let count_str = selected.len().to_string();
            let title = malus_de_common::i18n::tf(
                "branches.toolbar_customizer.share_items_count",
                &[("count", &count_str)],
            );
            let total_bytes: u64 = selected.iter().map(|i| i.size).sum();
            let sub = crate::fs_backend::format_size(total_bytes);
            (title, sub)
        };

        let title_lbl = Label::builder()
            .label(&title_text)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(24)
            .css_classes(["branches-share-title"])
            .build();
        let sub_lbl = Label::builder()
            .label(&subtitle_text)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(26)
            .css_classes(["branches-share-subtitle"])
            .build();
        meta_col.append(&title_lbl);
        meta_col.append(&sub_lbl);
        header.append(&meta_col);
        container.append(&header);

        let sep1 = Separator::new(Orientation::Horizontal);
        sep1.add_css_class("menu-separator");
        sep1.add_css_class("branches-finder-popover-separator");
        sep1.set_margin_top(6);
        sep1.set_margin_bottom(6);
        container.append(&sep1);

        // Destinos de compartir con insignias de color estilo macOS
        let make_share_row = |icon_name: &str, badge_class: Option<&str>, label: &str, action: &str| {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.set_valign(Align::Center);
            if let Some(cls) = badge_class {
                let badge = GtkBox::builder()
                    .width_request(16)
                    .height_request(16)
                    .halign(Align::Center)
                    .valign(Align::Center)
                    .css_classes(["branches-share-app-badge", cls])
                    .build();
                // Sin esto, el `hexpand` del icono se propaga a la insignia y la fila se centra.
                badge.set_hexpand(false);
                let ic = Image::from_icon_name(icon_name);
                ic.set_pixel_size(10);
                ic.set_halign(Align::Center);
                ic.set_valign(Align::Center);
                ic.set_hexpand(true);
                ic.set_vexpand(true);
                badge.append(&ic);
                row.append(&badge);
            } else {
                let ic = Image::from_icon_name(icon_name);
                ic.set_pixel_size(15);
                ic.set_width_request(16);
                ic.set_valign(Align::Center);
                row.append(&ic);
            }
            let lbl = Label::builder()
                .label(label)
                .xalign(0.0)
                .hexpand(true)
                .build();
            row.append(&lbl);
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            btn.set_action_name(Some(action));
            malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            let pop_c = popover.clone();
            btn.connect_clicked(move |_| pop_c.popdown());
            btn
        };

        container.append(&make_share_row(
            "network-wireless-symbolic",
            Some("badge-blue"),
            "PollenDrop",
            "win.share_malus_link",
        ));
        container.append(&make_share_row(
            "mail-unread-symbolic",
            Some("badge-sky"),
            malus_de_common::i18n::t("branches.toolbar_customizer.share_mail"),
            "win.share_email",
        ));
        container.append(&make_share_row(
            "phone-symbolic",
            Some("badge-green"),
            "KDE Connect",
            "win.share_kdeconnect",
        ));

        let sep2 = Separator::new(Orientation::Horizontal);
        sep2.add_css_class("menu-separator");
        sep2.add_css_class("branches-finder-popover-separator");
        sep2.set_margin_top(5);
        sep2.set_margin_bottom(6);
        container.append(&sep2);

        container.append(&make_share_row(
            "edit-copy-symbolic",
            None,
            malus_de_common::i18n::t("branches.toolbar_customizer.share_copy"),
            "win.copy",
        ));
        container.append(&make_share_row(
            "insert-link-symbolic",
            None,
            malus_de_common::i18n::t("branches.toolbar_customizer.share_copy_path"),
            "win.copy_path",
        ));
    }

    /// Popover «Editar etiquetas» estilo macOS Finder: cabecera, buscador/creador y lista con puntos de color.
    fn populate_tags_popover(&self, container: &GtkBox, popover: &Popover) {
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }
        let selected = self.active_pane().get_selected_items();
        if selected.is_empty() {
            popover.popdown();
            return;
        }
        let es = malus_de_common::is_spanish_locale();
        let selected_paths: Vec<PathBuf> = selected.iter().map(|i| i.path.clone()).collect();

        let header_text = if selected.len() == 1 {
            malus_de_common::i18n::tf(
                "branches.toolbar_customizer.tags_assign_single",
                &[("name", &selected[0].name)],
            )
        } else {
            let count_str = selected.len().to_string();
            malus_de_common::i18n::tf(
                "branches.toolbar_customizer.tags_assign_multi",
                &[("count", &count_str)],
            )
        };

        let header_lbl = Label::builder()
            .label(&header_text)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .max_width_chars(30)
            .margin_top(3)
            .margin_start(9)
            .margin_end(9)
            .css_classes(["branches-tags-popover-title"])
            .build();
        container.append(&header_lbl);

        // Campo sin texto de ayuda, como en Finder: escribir filtra la lista o crea una etiqueta.
        let entry = gtk4::Entry::builder()
            .margin_top(5)
            .css_classes(["branches-tags-popover-entry"])
            .build();
        container.append(&entry);

        let list_box = GtkBox::new(Orientation::Vertical, 1);
        list_box.set_margin_top(16);
        list_box.set_margin_bottom(2);
        container.append(&list_box);

        let show_all_flag = Rc::new(Cell::new(false));
        let rebuild_slot: Rc<RefCell<Option<Rc<dyn Fn(&str)>>>> = Rc::new(RefCell::new(None));
        let rebuild_list: Rc<dyn Fn(&str)> = {
            let list_b = list_box.clone();
            let bw_w = self.win_weak_holder.clone();
            let paths = selected_paths.clone();
            let show_all_c = show_all_flag.clone();
            let pop_c = popover.clone();
            let rb_slot = rebuild_slot.clone();
            Rc::new(move |filter_raw: &str| {
                while let Some(c) = list_b.first_child() {
                    list_b.remove(&c);
                }
                let filter = filter_raw.trim().to_lowercase();
                let mut applied_ids: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                let mut all_tags: Vec<crate::db::TagMetadata> = Vec::new();
                if let Ok(conn) = crate::db::open_db() {
                    all_tags = crate::db::get_all_configured_tags(&conn, es);
                    for p in &paths {
                        for (tid, _) in crate::db::get_file_tags(&conn, p) {
                            applied_ids.insert(crate::db::canonical_tag_id(&tid));
                        }
                    }
                } else {
                    for def in crate::db::TAG_CATALOG.iter() {
                        all_tags.push(crate::db::TagMetadata {
                            tag_id: def.id.to_string(),
                            label: def.label().to_string(),
                            color_id: def.id.to_string(),
                            hidden_in_sidebar: false,
                        });
                    }
                }

                let visible_tags: Vec<crate::db::TagMetadata> = all_tags
                    .iter()
                    .filter(|meta| {
                        if !filter.is_empty() {
                            meta.label.to_lowercase().contains(&filter)
                                || meta.tag_id.to_lowercase().contains(&filter)
                        } else if show_all_c.get() {
                            true
                        } else {
                            crate::db::is_builtin_tag_id(&meta.tag_id)
                                || applied_ids.contains(&meta.tag_id)
                        }
                    })
                    .cloned()
                    .collect();

                for meta in &visible_tags {
                    let is_applied = applied_ids.contains(&meta.tag_id);
                    let row = GtkBox::new(Orientation::Horizontal, 5);
                    row.set_valign(Align::Center);
                    let hex = crate::db::tag_color_hex(&meta.color_id);
                    let dot = Self::make_tag_dot_area(hex, 11, false);
                    let lbl = Label::builder()
                        .label(&meta.label)
                        .xalign(0.0)
                        .hexpand(true)
                        .build();
                    let check = Image::builder()
                        .icon_name("object-select-symbolic")
                        .pixel_size(12)
                        .opacity(if is_applied { 1.0 } else { 0.0 })
                        .build();
                    row.append(&dot);
                    row.append(&lbl);
                    row.append(&check);

                    let btn = Button::builder()
                        .child(&row)
                        .has_frame(false)
                        .css_classes(["popover-menu-item"])
                        .build();
                    malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
                    Self::compact_tag_row(&row);
                    let bw_t = bw_w.clone();
                    let tid = meta.tag_id.clone();
                    let p_vec = paths.clone();
                    let check_c = check.clone();
                    btn.connect_clicked(move |_| {
                        if let Some(bw) = bw_t.borrow().upgrade() {
                            bw.active_pane().toggle_tag_on_paths(&tid, &p_vec);
                            let next_op = if check_c.opacity() > 0.5 { 0.0 } else { 1.0 };
                            check_c.set_opacity(next_op);
                        }
                    });
                    list_b.append(&btn);
                }

                // Fila «Mostrar todo…» si hay etiquetas extra o «Quitar etiquetas» si hay aplicadas
                if filter.is_empty() && !show_all_c.get() && visible_tags.len() < all_tags.len() {
                    let more_row = GtkBox::new(Orientation::Horizontal, 3);
                    let more_ic = Self::make_show_all_tags_icon();
                    let more_lbl = Label::builder()
                        .label(malus_de_common::i18n::t(
                            "branches.toolbar_customizer.tags_show_all",
                        ))
                        .xalign(0.0)
                        .hexpand(true)
                        .build();
                    more_row.append(&more_ic);
                    more_row.append(&more_lbl);
                    let more_btn = Button::builder()
                        .child(&more_row)
                        .has_frame(false)
                        .css_classes(["popover-menu-item"])
                        .build();
                    malus_de_ui::button::style(&more_btn, malus_de_ui::button::Look::MenuRow, 8, 3);
                    Self::compact_tag_row(&more_row);
                    let flag_c = show_all_c.clone();
                    let rb_s = rb_slot.clone();
                    more_btn.connect_clicked(move |_| {
                        flag_c.set(true);
                        if let Some(cb) = rb_s.borrow().as_ref().cloned() {
                            cb("");
                        }
                    });
                    list_b.append(&more_btn);
                }

                if !applied_ids.is_empty() && filter.is_empty() {
                    let sep = Separator::new(Orientation::Horizontal);
                    sep.add_css_class("menu-separator");
                    list_b.append(&sep);
                    let clear_btn = Button::builder()
                        .label(malus_de_common::i18n::t(
                            "branches.toolbar_customizer.tags_clear",
                        ))
                        .has_frame(false)
                        .css_classes(["popover-menu-item"])
                        .build();
                    if let Some(l) = clear_btn.child().and_then(|c| c.downcast::<Label>().ok()) {
                        l.set_xalign(0.0);
                    }
                    malus_de_ui::button::style(&clear_btn, malus_de_ui::button::Look::MenuRow, 8, 3);
                    let bw_cl = bw_w.clone();
                    let p_vec = paths.clone();
                    let pop_cl = pop_c.clone();
                    clear_btn.connect_clicked(move |_| {
                        pop_cl.popdown();
                        if let Some(bw) = bw_cl.borrow().upgrade() {
                            bw.active_pane().clear_tags_on_paths(&p_vec);
                        }
                    });
                    list_b.append(&clear_btn);
                }
            })
        };

        *rebuild_slot.borrow_mut() = Some(rebuild_list.clone());
        rebuild_list("");

        // Al escribir en el campo de entrada se filtra la lista; Enter alterna o crea la etiqueta
        {
            let rb = rebuild_list.clone();
            entry.connect_changed(move |e| {
                rb(e.text().as_str());
            });
        }
        {
            let bw_enter = self.win_weak_holder.clone();
            let paths = selected_paths.clone();
            let rb = rebuild_list.clone();
            entry.connect_activate(move |e| {
                let text = e.text().trim().to_string();
                if text.is_empty() {
                    return;
                }
                if let Ok(conn) = crate::db::open_db() {
                    let all = crate::db::get_all_configured_tags(&conn, es);
                    let lower = text.to_lowercase();
                    let target_id = all
                        .iter()
                        .find(|m| m.label.to_lowercase() == lower || m.tag_id == lower)
                        .map(|m| m.tag_id.clone())
                        .or_else(|| crate::db::create_custom_tag(&conn, &text, "gray").ok());
                    if let Some(tid) = target_id {
                        if let Some(bw) = bw_enter.borrow().upgrade() {
                            bw.active_pane().toggle_tag_on_paths(&tid, &paths);
                            crate::sidebar::refresh_all_sidebars();
                        }
                    }
                }
                e.set_text("");
                rb("");
            });
        }

        let entry_focus = entry.clone();
        glib::idle_add_local_once(move || {
            entry_focus.grab_focus();
        });
    }

    /// Popover «Acción (…)» contextual estilo macOS Finder: acciones de archivo, fila de 7 puntos de etiqueta,
    /// opciones de vista/ordenación y «Establecer como imagen del escritorio» para imágenes.
    fn populate_action_popover(
        &self,
        container: &GtkBox,
        popover: &Popover,
        submenus: &Rc<RefCell<Vec<Popover>>>,
    ) {
        for sp in submenus.borrow_mut().drain(..) {
            if sp.is_visible() {
                sp.popdown();
            }
            if sp.parent().is_some() {
                sp.unparent();
            }
        }
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }
        let pane = self.active_pane();
        let selected = pane.get_selected_items();
        let selected_paths: Vec<PathBuf> = selected.iter().map(|i| i.path.clone()).collect();
        let has_sel = !selected.is_empty();
        let submenus = submenus.clone();

        let make_sep = || {
            let s = Separator::new(Orientation::Horizontal);
            s.add_css_class("menu-separator");
            s
        };

        let close_subs_on_hover = |btn: &Button, subs: &Rc<RefCell<Vec<Popover>>>| {
            let s = subs.clone();
            let motion = gtk4::EventControllerMotion::new();
            motion.connect_enter(move |_, _, _| {
                for p in s.borrow().iter() {
                    if p.is_visible() {
                        p.popdown();
                    }
                }
            });
            btn.add_controller(motion);
        };

        let make_row_btn = |label: &str,
                            icon_name: Option<&str>,
                            checked: Option<bool>,
                            has_submenu: bool|
         -> Button {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.set_valign(Align::Center);
            if let Some(is_checked) = checked {
                let ck = Image::builder()
                    .icon_name("object-select-symbolic")
                    .pixel_size(12)
                    .width_request(14)
                    .opacity(if is_checked { 1.0 } else { 0.0 })
                    .build();
                row.append(&ck);
            }
            if let Some(ic_name) = icon_name {
                let ic = Image::from_icon_name(ic_name);
                ic.set_pixel_size(14);
                ic.set_valign(Align::Center);
                row.append(&ic);
            }
            let lbl = Label::builder()
                .label(label)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                .max_width_chars(30)
                .build();
            row.append(&lbl);
            if has_submenu {
                let chev = Label::builder().label("›").xalign(1.0).build();
                row.append(&chev);
            }
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            btn
        };

        let make_action_item =
            |label: &str, icon_name: Option<&str>, action: &str, target: Option<glib::Variant>| {
                let btn = make_row_btn(label, icon_name, None, false);
                btn.set_action_name(Some(action));
                if let Some(val) = target {
                    btn.set_action_target_value(Some(&val));
                }
                close_subs_on_hover(&btn, &submenus);
                let p = popover.clone();
                btn.connect_clicked(move |_| p.popdown());
                btn
            };

        let attach_sub = |trigger: &Button, sub_box: &GtkBox| {
            sub_box.set_vexpand(false);
            sub_box.set_valign(Align::Start);
            let sub = Popover::builder()
                .autohide(false)
                .position(gtk4::PositionType::Right)
                .css_classes(["malus-popover-menu"])
                .build();
            sub.set_vexpand(false);
            sub.set_valign(Align::Start);
            malus_de_ui::popover::set_content(&sub, sub_box);
            // Después del cristal, que fija su propio desplazamiento.
            sub.set_offset(-5, -6);
            sub.set_parent(trigger);
            submenus.borrow_mut().push(sub.clone());

            let open_sub: Rc<dyn Fn()> = {
                let sw = sub.downgrade();
                let bw = trigger.downgrade();
                let pw = popover.downgrade();
                let subs = submenus.clone();
                Rc::new(move || {
                    let (Some(sp), Some(b), Some(parent)) =
                        (sw.upgrade(), bw.upgrade(), pw.upgrade())
                    else {
                        return;
                    };
                    if !parent.is_visible() {
                        return;
                    }
                    for other in subs.borrow().iter() {
                        if *other != sp && other.is_visible() {
                            other.popdown();
                        }
                    }
                    sp.set_pointing_to(Some(&gdk::Rectangle::new(
                        0,
                        0,
                        b.width().max(1),
                        b.height().max(1),
                    )));
                    if !sp.is_visible() {
                        sp.popup();
                    }
                })
            };
            let open_c = open_sub.clone();
            trigger.connect_clicked(move |_| open_c());
            let motion = gtk4::EventControllerMotion::new();
            motion.connect_enter(move |_, _, _| open_sub());
            trigger.add_controller(motion);
            sub
        };

        // 1. Nueva carpeta / (Sin selección: Abrir en una pestaña nueva; Con selección: Abrir + Abrir con) / Pegar
        container.append(&make_action_item(
            malus_de_common::i18n::t("branches.menu.new_folder"),
            None,
            "win.new_folder",
            None,
        ));

        if !has_sel {
            let new_tab_folder_btn = make_row_btn(
                malus_de_common::i18n::t("branches.menu.open_in_new_tab"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&new_tab_folder_btn, &submenus);
            {
                let bw_nt = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                let curr_path = pane.current_path();
                new_tab_folder_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_nt.borrow().upgrade() {
                        bw.open_new_tab(Some(curr_path.clone()));
                    }
                });
            }
            container.append(&new_tab_folder_btn);
        } else {
            let open_btn = make_row_btn(
                malus_de_common::i18n::t("branches.menu.open"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&open_btn, &submenus);
            {
                let bw_open = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                open_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_open.borrow().upgrade() {
                        bw.active_pane().open_selected();
                    }
                });
            }
            container.append(&open_btn);

            if selected.len() == 1 && !selected[0].is_dir {
                let ow_btn = make_row_btn(
                    malus_de_common::i18n::t("branches.menu.open_with"),
                    None,
                    None,
                    true,
                );
                let ow_box = GtkBox::new(Orientation::Vertical, 1);
                let gfile = gio::File::for_path(&selected[0].path);
                let mime = gfile
                    .query_info(
                        "standard::content-type",
                        gio::FileQueryInfoFlags::NONE,
                        gio::Cancellable::NONE,
                    )
                    .ok()
                    .and_then(|i| i.content_type())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "application/octet-stream".to_string());
                let apps = gio::AppInfo::all_for_type(&mime);
                if apps.is_empty() {
                    let none_lbl = Label::builder()
                        .label(malus_de_common::i18n::t("branches.menu.no_compatible_apps"))
                        .margin_start(8)
                        .margin_end(8)
                        .margin_top(4)
                        .margin_bottom(4)
                        .build();
                    ow_box.append(&none_lbl);
                } else {
                    for app in apps.into_iter().take(12) {
                        let ab = make_row_btn(&app.display_name(), None, None, false);
                        let gf = gfile.clone();
                        let pop_c = popover.clone();
                        ab.connect_clicked(move |_| {
                            pop_c.popdown();
                            let _ = app.launch(&[gf.clone()], gio::AppLaunchContext::NONE);
                        });
                        ow_box.append(&ab);
                    }
                }
                container.append(&ow_btn);
                let _ = attach_sub(&ow_btn, &ow_box);
            }
        }

        if let Some(clip) = crate::operations::get_clipboard_payload() {
            if !clip.paths.is_empty() {
                let paste_lbl = if clip.paths.len() == 1 {
                    malus_de_common::i18n::t("branches.toolbar_customizer.action_paste_one")
                        .to_string()
                } else {
                    let n = clip.paths.len().to_string();
                    malus_de_common::i18n::tf(
                        "branches.toolbar_customizer.action_paste_many",
                        &[("count", &n)],
                    )
                };
                container.append(&make_action_item(&paste_lbl, None, "win.paste", None));
            }
        }

        // 2-4. Sin selección: Obtener información + Vista rápida de "Carpeta"
        //      Con selección: Mover a la Papelera + Obtener información, Renombrar, Comprimir, Duplicar,
        //                     Crear alias, Vista rápida, Copiar + 7 puntos de etiqueta + Etiquetas…
        if !has_sel {
            container.append(&make_sep());

            let info_item = make_row_btn(
                malus_de_common::i18n::t("branches.menu.get_info"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&info_item, &submenus);
            {
                let bw_i = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                info_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_i.borrow().upgrade() {
                        bw.open_get_info(None);
                    }
                });
            }
            container.append(&info_item);

            let folder_title = Self::pane_display_title(&pane);
            let ql_folder_lbl = malus_de_common::i18n::tf(
                "branches.toolbar_customizer.action_quick_look_folder",
                &[("name", &folder_title)],
            );
            let ql_folder_item = make_row_btn(&ql_folder_lbl, None, None, false);
            close_subs_on_hover(&ql_folder_item, &submenus);
            {
                let bw_q = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                let curr_path = pane.current_path();
                ql_folder_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_q.borrow().upgrade() {
                        bw.open_quick_look_for_path(&curr_path);
                    }
                });
            }
            container.append(&ql_folder_item);
        } else {
            container.append(&make_sep());
            container.append(&make_action_item(
                malus_de_common::i18n::t("branches.menu.move_to_trash"),
                Some("user-trash-symbolic"),
                "win.trash",
                None,
            ));

            container.append(&make_sep());

            let info_item = make_row_btn(
                malus_de_common::i18n::t("branches.menu.get_info"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&info_item, &submenus);
            {
                let bw_i = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                info_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_i.borrow().upgrade() {
                        bw.open_get_info(None);
                    }
                });
            }
            container.append(&info_item);

            let rename_lbl = if selected.len() >= 2 {
                let n = selected.len().to_string();
                malus_de_common::i18n::tf(
                    "branches.batch_rename.menu_rename_items",
                    &[("count", &n)],
                )
            } else {
                malus_de_common::i18n::t("branches.menu.rename").to_string()
            };
            let rename_item = make_row_btn(&rename_lbl, None, None, false);
            close_subs_on_hover(&rename_item, &submenus);
            {
                let bw_r = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                let multi = selected.len() >= 2;
                rename_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_r.borrow().upgrade() {
                        if multi {
                            bw.open_batch_rename_dialog();
                        } else {
                            bw.active_pane().rename_selected();
                        }
                    }
                });
            }
            container.append(&rename_item);

            let compress_lbl = if selected.len() == 1 {
                malus_de_common::i18n::tf(
                    "branches.menu.compress_quoted",
                    &[("name", &selected[0].name)],
                )
            } else {
                let n = selected.len().to_string();
                malus_de_common::i18n::tf(
                    "branches.toolbar_customizer.action_compress_many",
                    &[("count", &n)],
                )
            };
            container.append(&make_action_item(
                &compress_lbl,
                None,
                "win.compress_zip",
                None,
            ));

            container.append(&make_action_item(
                malus_de_common::i18n::t("branches.menu.duplicate"),
                None,
                "win.duplicate",
                None,
            ));

            let alias_item = make_row_btn(
                malus_de_common::i18n::t("branches.menu.make_alias"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&alias_item, &submenus);
            {
                let bw_a = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                let paths = selected_paths.clone();
                alias_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_a.borrow().upgrade() {
                        bw.make_alias_for_paths(paths.clone());
                    }
                });
            }
            container.append(&alias_item);

            let ql_item = make_row_btn(
                malus_de_common::i18n::t("branches.menu.quick_look"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&ql_item, &submenus);
            {
                let bw_q = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                ql_item.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_q.borrow().upgrade() {
                        bw.toggle_quick_look();
                    }
                });
            }
            container.append(&ql_item);

            container.append(&make_action_item(
                malus_de_common::i18n::t("branches.menu.copy"),
                None,
                "win.copy",
                None,
            ));

            // Fila de 7 puntos de color de etiquetas + «Etiquetas…»
            container.append(&make_sep());

            let mut applied_tags: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            if let Ok(conn) = crate::db::open_db() {
                for p in &selected_paths {
                    for (tid, _) in crate::db::get_file_tags(&conn, p) {
                        applied_tags.insert(crate::db::canonical_tag_id(&tid));
                    }
                }
            }

            let dots_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(6)
                .halign(Align::Start)
                .margin_top(4)
                .margin_bottom(2)
                .margin_start(8)
                .margin_end(8)
                .build();
            for def in crate::db::TAG_CATALOG.iter() {
                let is_active = applied_tags.contains(def.id);
                let dot = Self::make_tag_dot_area(def.color_hex, 15, is_active);
                let dot_btn = Button::builder()
                    .child(&dot)
                    .has_frame(false)
                    .tooltip_text(def.label())
                    .css_classes(["branches-action-tag-dot-btn"])
                    .build();
                let bw_td = self.win_weak_holder.clone();
                let tid = def.id.to_string();
                let paths = selected_paths.clone();
                let pop_c = popover.clone();
                dot_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    if let Some(bw) = bw_td.borrow().upgrade() {
                        bw.active_pane().toggle_tag_on_paths(&tid, &paths);
                    }
                });
                dots_row.append(&dot_btn);
            }
            container.append(&dots_row);

            let tags_ell_btn = make_row_btn(
                malus_de_common::i18n::t("branches.toolbar_customizer.action_tags_ellipsis"),
                Some("tag-symbolic"),
                None,
                false,
            );
            close_subs_on_hover(&tags_ell_btn, &submenus);
            {
                let bw_to = self.win_weak_holder.clone();
                let pop_c = popover.clone();
                tags_ell_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    let bw_idle = bw_to.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(bw) = bw_idle.borrow().upgrade() {
                            if bw.toolbar_pool.tags_menu_btn.is_sensitive()
                                && bw.toolbar_pool.tags_menu_btn.parent().is_some()
                            {
                                bw.toolbar_pool.tags_menu_btn.popup();
                            }
                        }
                    });
                });
            }
            container.append(&tags_ell_btn);
        }

        // 5. Opciones de vista y ordenación (siempre disponibles)
        container.append(&make_sep());

        let use_groups_btn = {
            let row = GtkBox::new(Orientation::Horizontal, 8);
            row.set_valign(Align::Center);
            let lbl = Label::builder()
                .label(malus_de_common::i18n::t(
                    "branches.toolbar_customizer.action_use_groups",
                ))
                .xalign(0.0)
                .hexpand(true)
                .build();
            row.append(&lbl);
            if pane.use_groups() {
                let ck = Image::builder()
                    .icon_name("object-select-symbolic")
                    .pixel_size(12)
                    .halign(Align::End)
                    .valign(Align::Center)
                    .build();
                row.append(&ck);
            }
            let btn = Button::builder()
                .child(&row)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            malus_de_ui::button::style(&btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            btn
        };
        use_groups_btn.set_action_name(Some("win.toggle_use_groups"));
        close_subs_on_hover(&use_groups_btn, &submenus);
        {
            let pop_c = popover.clone();
            use_groups_btn.connect_clicked(move |_| pop_c.popdown());
        }
        container.append(&use_groups_btn);

        let sort_by_btn = make_row_btn(
            malus_de_common::i18n::t("branches.menu.sort_by"),
            None,
            None,
            true,
        );
        let sort_box = GtkBox::new(Orientation::Vertical, 1);
        let (cur_sort, _) = pane.sort_settings();
        let cur_sort_str = cur_sort.as_str();
        for (id, key) in [
            ("name", "branches.menu.sort_name"),
            ("kind", "branches.menu.sort_kind"),
            ("date_last_opened", "branches.menu.sort_date_last_opened"),
            ("date_added", "branches.menu.sort_date_added"),
            ("date", "branches.menu.sort_date_modified"),
            ("date_created", "branches.menu.sort_date_created"),
            ("size", "branches.menu.sort_size"),
            ("tags", "branches.menu.sort_tags"),
        ] {
            let sb = make_row_btn(
                malus_de_common::i18n::t(key),
                None,
                Some(cur_sort_str == id),
                false,
            );
            sb.set_action_name(Some("win.sort_by"));
            sb.set_action_target_value(Some(&id.to_variant()));
            let pop_c = popover.clone();
            sb.connect_clicked(move |_| pop_c.popdown());
            sort_box.append(&sb);
        }
        container.append(&sort_by_btn);
        let _ = attach_sub(&sort_by_btn, &sort_box);

        container.append(&make_action_item(
            malus_de_common::i18n::t(if has_sel {
                "branches.toolbar_customizer.action_align_selection"
            } else {
                "branches.toolbar_customizer.action_align"
            }),
            None,
            "win.align_icons",
            None,
        ));

        let align_by_btn = make_row_btn(
            malus_de_common::i18n::t("branches.toolbar_customizer.action_align_by"),
            None,
            None,
            true,
        );
        let align_box = GtkBox::new(Orientation::Vertical, 1);
        for (id, key) in [
            ("name", "branches.menu.sort_name"),
            ("kind", "branches.menu.sort_kind"),
            ("date", "branches.menu.sort_date_modified"),
            ("date_created", "branches.menu.sort_date_created"),
            ("size", "branches.menu.sort_size"),
            ("tags", "branches.menu.sort_tags"),
        ] {
            let ab = make_row_btn(malus_de_common::i18n::t(key), None, None, false);
            let bw_ab = self.win_weak_holder.clone();
            let sort_id = id;
            let pop_c = popover.clone();
            ab.connect_clicked(move |_| {
                pop_c.popdown();
                if let Some(bw) = bw_ab.borrow().upgrade() {
                    bw.sort_by_action.activate(Some(&sort_id.to_variant()));
                    bw.active_pane().align_icon_grid();
                }
            });
            align_box.append(&ab);
        }
        container.append(&align_by_btn);
        let _ = attach_sub(&align_by_btn, &align_box);

        container.append(&make_action_item(
            malus_de_common::i18n::t(if self.is_view_options_open() {
                "branches.toolbar_customizer.action_hide_view_options"
            } else {
                "branches.toolbar_customizer.action_show_view_options"
            }),
            None,
            "win.show_view_options",
            None,
        ));

        // 6. Establecer como imagen del escritorio (cuando se selecciona una imagen)
        if selected.len() == 1
            && !selected[0].is_dir
            && crate::views::is_desktop_picture_candidate(&selected[0].path)
        {
            container.append(&make_sep());
            let wp_btn = make_row_btn(
                malus_de_common::i18n::t("branches.menu.set_desktop_picture"),
                None,
                None,
                false,
            );
            close_subs_on_hover(&wp_btn, &submenus);
            {
                let wp_path = selected[0].path.clone();
                let pop_c = popover.clone();
                wp_btn.connect_clicked(move |_| {
                    pop_c.popdown();
                    crate::views::set_desktop_picture(&wp_path);
                });
            }
            container.append(&wp_btn);
        }
    }

    fn sync_path_bar_for_active_pane(&self) {
        let show = self.show_path_bar.get();
        self.path_bar.widget().set_visible(show);
        if !show || self.tabs.borrow().is_empty() {
            return;
        }
        let pane = self.active_pane();
        if pane.is_recents() {
            if let Some(item) = pane.get_selected_item() {
                self.path_bar.update_path(&item.path);
            } else {
                let title = Self::pane_display_title(&pane);
                self.path_bar
                    .update_virtual(&title, "document-open-recent-symbolic");
            }
        } else if pane.is_applications() {
            if let Some(item) = pane.get_selected_item() {
                self.path_bar.update_path(&item.path);
            } else {
                let title = Self::pane_display_title(&pane);
                self.path_bar
                    .update_virtual(&title, "view-app-grid-symbolic");
            }
        } else if pane.is_all_tags() {
            let title = Self::pane_display_title(&pane);
            self.path_bar.update_virtual(&title, "tag-symbolic");
        } else if pane.is_malus_link() {
            let title = Self::pane_display_title(&pane);
            self.path_bar
                .update_virtual(&title, "network-wireless-symbolic");
        } else if pane.active_tag().is_some() {
            if let Some(item) = pane.get_selected_item() {
                self.path_bar.update_path(&item.path);
            } else {
                let title = Self::pane_display_title(&pane);
                self.path_bar.update_virtual(&title, "tag-symbolic");
            }
        } else {
            let curr = pane.current_path();
            self.path_bar.update_path(&curr);
        }
        self.path_bar.widget().queue_resize();
    }

    pub fn reload_all_panes(&self) {
        let panes: Vec<Rc<FolderPane>> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| {
                if *t.split_view_active.borrow() {
                    vec![t.primary_pane.clone(), t.secondary_pane.clone()]
                } else {
                    vec![t.primary_pane.clone()]
                }
            })
            .collect();
        for pane in panes {
            pane.reload();
        }
        self.redraw_all_panes();
    }

    pub fn redraw_all_panes(&self) {
        let panes: Vec<Rc<FolderPane>> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| [t.primary_pane.clone(), t.secondary_pane.clone()])
            .collect();
        for pane in panes {
            pane.queue_draw_frame();
        }
        self.window.queue_draw();
        // Las cápsulas de cristal dependen del radio de la ventana (radios concéntricos).
        crate::glass_pill::redraw_pills_in(self.window.upcast_ref());
    }

    fn folder_display_title(path: &PathBuf) -> String {
        if path == &PathBuf::from("/") {
            "Malus SSD".to_string()
        } else if path.ends_with("Trash/files") {
            malus_de_common::i18n::t("branches.sidebar.trash").to_string()
        } else {
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Branches".to_string())
        }
    }

    fn pane_display_title(pane: &FolderPane) -> String {
        let es = malus_de_common::is_spanish_locale();
        if pane.is_recents() {
            if es {
                "Recientes".to_string()
            } else {
                "Recents".to_string()
            }
        } else if pane.is_applications() {
            if es {
                "Aplicaciones".to_string()
            } else {
                "Applications".to_string()
            }
        } else if pane.is_all_tags() {
            malus_de_common::i18n::t("branches.finder_extra.all_tags_title").to_string()
        } else if pane.is_malus_link() {
            malus_de_common::i18n::t("branches.malus_link_view.title").to_string()
        } else if let Some(tag_id) = pane.active_tag() {
            crate::db::open_db()
                .map(|c| crate::db::tag_effective_label(&c, &tag_id, es))
                .unwrap_or_else(|_| crate::db::tag_display_label(&tag_id, es))
        } else {
            Self::folder_display_title(&pane.current_path())
        }
    }

    pub fn active_pane(&self) -> Rc<FolderPane> {
        let active_id = *self.active_tab_id.borrow();
        let tabs = self.tabs.borrow();
        let tab = tabs
            .iter()
            .find(|t| t.id == active_id)
            .or_else(|| tabs.first())
            .expect("Debe existir al menos una pestaña activa");
        if *tab.active_pane_id.borrow() == PaneId::Secondary {
            tab.secondary_pane.clone()
        } else {
            tab.primary_pane.clone()
        }
    }

    /// El panel sobre el que está el puntero, que pasa a ser el activo; si no está sobre ninguno, el activo.
    fn pane_under_pointer(&self) -> Rc<FolderPane> {
        let active = self.active_pane();
        let hovered = self.tabs.borrow().iter().find(|t| t.id == *self.active_tab_id.borrow()).and_then(|tab| {
            [&tab.primary_pane, &tab.secondary_pane]
                .into_iter()
                .find(|pane| pane.id != active.id && pane.has_pointer())
                .map(|pane| pane.id)
        });
        if let Some(id) = hovered {
            self.set_active_pane(id);
        }
        self.active_pane()
    }

    pub fn open_target_in_new_tab(&self, spec: &str) {
        if spec == "@recents" {
            self.open_new_tab(None);
            self.show_recents();
        } else if spec == "@applications" {
            self.open_new_tab(None);
            self.show_applications();
        } else if let Some(tag_id) = spec.strip_prefix("@tag:") {
            self.open_new_tab(None);
            self.show_tag(tag_id);
        } else {
            self.open_new_tab(Some(PathBuf::from(spec)));
        }
    }

    pub fn open_new_tab_matching_active(&self) {
        let has_tabs = !self.tabs.borrow().is_empty();
        if !has_tabs {
            let home = std::env::var("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/"));
            self.open_new_tab(Some(home));
            return;
        }
        let active = self.active_pane();
        if active.is_recents() {
            self.open_target_in_new_tab("@recents");
        } else if active.is_applications() {
            self.open_target_in_new_tab("@applications");
        } else if let Some(tag_id) = active.active_tag() {
            self.open_target_in_new_tab(&format!("@tag:{tag_id}"));
        } else {
            self.open_new_tab(Some(active.current_path()));
        }
    }

    pub fn open_new_tab(&self, target: Option<PathBuf>) {
        let inherited_view = {
            let tabs = self.tabs.borrow();
            let active_id = *self.active_tab_id.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .or_else(|| tabs.first())
                .map(|t| {
                    if *t.active_pane_id.borrow() == PaneId::Secondary {
                        t.secondary_pane.view_mode()
                    } else {
                        t.primary_pane.view_mode()
                    }
                })
        };

        let initial_path = target.unwrap_or_else(|| {
            if self.tabs.borrow().is_empty() {
                std::env::var("HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|_| PathBuf::from("/"))
            } else {
                self.active_pane().current_path()
            }
        });

        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        let active_pane_id = Rc::new(RefCell::new(PaneId::Primary));
        let split_view_active = Rc::new(RefCell::new(false));
        let win_weak = self.win_weak_holder.clone();
        let ql_for_sel = self.quick_look.clone();

        let on_activated = {
            let w_for_act = win_weak.clone();
            Rc::new(move |id: PaneId| {
                if let Some(w) = w_for_act.borrow().upgrade() {
                    if *w.active_tab_id.borrow() == tab_id {
                        w.set_active_pane(id);
                    }
                }
            })
        };

        let on_path_changed = {
            let w_for_path = win_weak.clone();
            let tab_pane_id = active_pane_id.clone();
            Rc::new(move |id: PaneId, path: PathBuf| {
                if let Some(w) = w_for_path.borrow().upgrade() {
                    if *tab_pane_id.borrow() == id {
                        w.update_tab_title(tab_id);
                        if *w.active_tab_id.borrow() == tab_id {
                            w.sync_active_ui(&path);
                        }
                    }
                }
            })
        };

        let on_selection_changed = {
            let w_for_sel = win_weak.clone();
            let tab_pane_id = active_pane_id.clone();
            Rc::new(
                move |id: PaneId, total_count: usize, selected_count: usize, path: PathBuf| {
                    if let Some(w) = w_for_sel.borrow().upgrade() {
                        if *w.active_tab_id.borrow() == tab_id && *tab_pane_id.borrow() == id {
                            let free = get_free_space(&path);
                            w.status_bar.update(total_count, selected_count, &free);
                            let pane = w.active_pane();
                            if pane.is_recents()
                                || pane.is_applications()
                                || pane.active_tag().is_some()
                            {
                                w.sync_path_bar_for_active_pane();
                            }
                            if pane.view_mode() == "columns" {
                                if let Some(item) = pane.get_selected_item() {
                                    let col_dir = if item.is_dir {
                                        item.path.clone()
                                    } else {
                                        item.path
                                            .parent()
                                            .map(std::path::Path::to_path_buf)
                                            .unwrap_or_else(|| path.clone())
                                    };
                                    w.terminal_drawer.sync_to_branches_folder(&col_dir);
                                }
                            }
                            if ql_for_sel.is_open() {
                                if let Some(item) = w.active_pane().get_selected_item() {
                                    ql_for_sel.update_if_open(&item);
                                }
                            } else if selected_count > 0 {
                                if let Some(item) = w.active_pane().get_selected_item() {
                                    ql_for_sel.prefetch_item(&item);
                                }
                            }
                            w.publish_menu_state(false);
                        }
                    }
                },
            )
        };

        let on_close_split = {
            let w_for_close = win_weak.clone();
            Rc::new(move || {
                if let Some(w) = w_for_close.borrow().upgrade() {
                    w.set_tab_split_view(tab_id, false);
                }
            })
        };

        let primary_pane = FolderPane::new(
            PaneId::Primary,
            initial_path.clone(),
            on_activated.clone(),
            on_path_changed.clone(),
            on_selection_changed.clone(),
            None,
        );

        let secondary_path = initial_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| initial_path.clone());
        let secondary_pane = FolderPane::new(
            PaneId::Secondary,
            secondary_path,
            on_activated,
            on_path_changed,
            on_selection_changed,
            Some(on_close_split),
        );
        secondary_pane.widget().set_visible(false);

        if let Some(ref view_mode) = inherited_view {
            primary_pane.set_view_mode(view_mode);
            secondary_pane.set_view_mode(view_mode);
        }

        let cfg = malus_de_common::config::BranchesConfig::load();
        primary_pane.apply_branches_config(&cfg);
        secondary_pane.apply_branches_config(&cfg);
        primary_pane.set_sidebar_inset(if self.show_sidebar.get() {
            BRANCHES_SIDEBAR_WIDTH
        } else {
            0
        });
        secondary_pane.set_sidebar_inset(0);
        let top_inset = self.current_top_inset.get();
        primary_pane.set_top_inset(top_inset);
        secondary_pane.set_top_inset(top_inset);
        let bottom_inset = self.current_bottom_inset.get();
        primary_pane.set_bottom_inset(bottom_inset);
        secondary_pane.set_bottom_inset(bottom_inset);

        let split_paned = Paned::builder()
            .orientation(Orientation::Horizontal)
            .position(420)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["branches-split-paned"])
            .build();
        split_paned.set_start_child(Some(primary_pane.widget()));
        split_paned.set_end_child(Some(secondary_pane.widget()));

        // Widget de pestaña en la barra de pestañas
        let tab_widget = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .hexpand(true)
            .valign(Align::Center)
            .css_classes(["branches-tab"])
            .build();

        let tab_title = Self::pane_display_title(&primary_pane);
        let tab_title_label = Label::builder()
            .label(&tab_title)
            .halign(Align::Center)
            .valign(Align::Center)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["branches-tab-label"])
            .build();

        let es = malus_de_common::is_spanish_locale();
        let close_btn = Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(if es {
                "Cerrar pestaña (Ctrl+W)"
            } else {
                "Close Tab (Ctrl+W)"
            })
            .valign(Align::Center)
            .has_frame(false)
            .css_classes(["branches-tab-close-btn"])
            .build();

        let right_spacer = GtkBox::builder()
            .valign(Align::Center)
            .css_classes(["branches-tab-spacer"])
            .build();

        {
            let bw_close = self.clone_ref();
            close_btn.connect_clicked(move |_| {
                bw_close.close_tab(tab_id);
            });
        }

        {
            let click = GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let bw_sel = self.clone_ref();
            click.connect_released(move |_, _, _, _| {
                bw_sel.select_tab(tab_id);
            });
            tab_widget.add_controller(click);
        }

        {
            let mid_click = GestureClick::new();
            mid_click.set_button(gdk::BUTTON_MIDDLE);
            let bw_mid = self.clone_ref();
            mid_click.connect_released(move |g, _, _, _| {
                g.set_state(gtk4::EventSequenceState::Claimed);
                bw_mid.close_tab(tab_id);
            });
            tab_widget.add_controller(mid_click);
        }

        tab_widget.append(&close_btn);
        tab_widget.append(&tab_title_label);
        tab_widget.append(&right_spacer);

        let stack_name = format!("tab-{tab_id}");
        self.tab_stack.add_named(&split_paned, Some(&stack_name));
        self.tabs_strip.append(&tab_widget);

        self.tabs.borrow_mut().push(BranchesTab {
            id: tab_id,
            primary_pane,
            secondary_pane,
            split_paned,
            active_pane_id,
            split_view_active,
            tab_widget,
            tab_title_label,
        });

        self.refresh_tab_bar_visibility();
        self.select_tab(tab_id);
    }

    fn find_tab_id_for_folder(&self, dir: &std::path::Path) -> Option<u64> {
        let tabs = self.tabs.borrow();
        for tab in tabs.iter() {
            let pane = if *tab.active_pane_id.borrow() == PaneId::Secondary
                && *tab.split_view_active.borrow()
            {
                &tab.secondary_pane
            } else {
                &tab.primary_pane
            };
            if !pane.is_recents()
                && !pane.is_applications()
                && pane.active_tag().is_none()
                && pane.current_path() == dir
            {
                return Some(tab.id);
            }
        }
        None
    }

    /// Enfoca la pestaña si la carpeta ya está abierta o abre una pestaña nueva con `dir`.
    pub fn open_or_focus_folder(&self, dir: PathBuf) {
        if let Some(tab_id) = self.find_tab_id_for_folder(&dir) {
            self.select_tab(tab_id);
            self.active_pane().sync_from_filesystem();
        } else {
            self.open_new_tab(Some(dir));
        }
    }

    /// Abre o enfoca `dir` y selecciona/desplaza hacia los elementos solicitados
    /// (p. ej. desde `org.freedesktop.FileManager1.ShowItems`).
    pub fn open_folder_and_select_items(&self, dir: PathBuf, item_names: &[String]) {
        if let Some(tab_id) = self.find_tab_id_for_folder(&dir) {
            self.select_tab(tab_id);
            self.active_pane().reveal_items(item_names, true);
        } else {
            self.open_new_tab(Some(dir));
            self.active_pane().reveal_items(item_names, false);
        }
    }

    /// Encola la selección de elementos en la pestaña activa recién creada.
    pub fn reveal_items_in_active_pane(&self, item_names: &[String]) {
        self.active_pane().reveal_items(item_names, false);
    }

    /// Abre la ventana «Obtener información» para una ruta concreta.
    pub fn open_info_for_path(&self, path: PathBuf) {
        self.open_get_info(Some(path));
    }

    /// Abre el diálogo modal de renombrado por lotes cuando hay 2 o más elementos seleccionados.
    pub fn open_batch_rename_dialog(&self) {
        let pane = self.active_pane();
        if pane.current_path().ends_with("Trash/files") || pane.is_applications() {
            return;
        }
        let selected: Vec<(PathBuf, bool)> = pane
            .get_selected_items()
            .into_iter()
            .filter(|it| it.path.parent().is_some())
            .map(|it| (it.path, it.is_dir))
            .collect();
        if selected.len() < 2 {
            if selected.len() == 1 {
                pane.rename_selected();
            }
            return;
        }
        let bw = self.clone_ref();
        crate::batch_rename::show_batch_rename_modal(
            self.window.upcast_ref::<gtk4::Window>(),
            selected,
            move |executed_pairs| {
                let first_name = executed_pairs
                    .first()
                    .and_then(|(_, to)| to.file_name())
                    .map(|n| n.to_string_lossy().to_string());
                bw.job_ui
                    .push_undo(UndoEntry::BatchRename { pairs: executed_pairs });
                if let Some(name) = first_name {
                    bw.active_pane().queue_select_name_active(&name);
                }
                bw.reload_all_panes();
            },
        );
    }

    fn refresh_tab_bar_visibility(&self) {
        let count = self.tabs.borrow().len();
        self.tab_bar_box
            .set_visible(self.force_show_tab_bar.get() || count > 1);
    }

    pub fn select_tab(&self, tab_id: u64) {
        let found = {
            let tabs = self.tabs.borrow();
            tabs.iter().any(|t| t.id == tab_id)
        };
        if !found {
            return;
        }
        *self.active_tab_id.borrow_mut() = tab_id;

        {
            let tabs = self.tabs.borrow();
            for tab in tabs.iter() {
                if tab.id == tab_id {
                    tab.tab_widget.add_css_class("branches-tab-active");
                } else {
                    tab.tab_widget.remove_css_class("branches-tab-active");
                }
            }
        }

        self.tab_stack
            .set_visible_child_name(&format!("tab-{tab_id}"));
        self.sync_active_tab_ui();
        self.refresh_all_cut_states();
    }

    pub fn close_tab(&self, tab_id: u64) {
        let (removed, next_id) = {
            let mut tabs = self.tabs.borrow_mut();
            if tabs.len() <= 1 {
                drop(tabs);
                self.window.close();
                return;
            }
            let Some(pos) = tabs.iter().position(|t| t.id == tab_id) else {
                return;
            };
            let removed = tabs.remove(pos);
            let next_pos = pos.min(tabs.len() - 1);
            let next_id = tabs[next_pos].id;
            (removed, next_id)
        };

        self.tabs_strip.remove(&removed.tab_widget);
        self.tab_stack.remove(&removed.split_paned);
        self.refresh_tab_bar_visibility();

        if *self.active_tab_id.borrow() == tab_id {
            self.select_tab(next_id);
        }
    }

    pub fn close_active_tab(&self) {
        let active_id = *self.active_tab_id.borrow();
        self.close_tab(active_id);
    }

    pub fn cycle_tab(&self, delta: isize) {
        let target_id = {
            let tabs = self.tabs.borrow();
            if tabs.len() <= 1 {
                return;
            }
            let active_id = *self.active_tab_id.borrow();
            let pos = tabs.iter().position(|t| t.id == active_id).unwrap_or(0);
            let next_pos = (pos as isize + delta).rem_euclid(tabs.len() as isize) as usize;
            tabs[next_pos].id
        };
        self.select_tab(target_id);
    }

    fn update_tab_title(&self, tab_id: u64) {
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.iter().find(|t| t.id == tab_id) {
            let pane = if *tab.active_pane_id.borrow() == PaneId::Secondary {
                &tab.secondary_pane
            } else {
                &tab.primary_pane
            };
            tab.tab_title_label
                .set_label(&Self::pane_display_title(pane));
        }
    }

    fn sync_view_mode_button(&self, mode: &str) {
        let (canonical, icon_name, _, _, es_name, en_name) =
            VIEW_MODES.into_iter().find(|m| m.0 == mode).unwrap_or(VIEW_MODES[0]);
        self.view_mode_icon.set_icon_name(Some(icon_name));
        self.view_mode_inline_label
            .set_label(if malus_de_common::is_spanish_locale() { es_name } else { en_name });
        for (id, segment) in self.view_mode_segments.iter() {
            if *id == canonical {
                segment.add_css_class("active");
            } else {
                segment.remove_css_class("active");
            }
            segment.queue_draw();
        }
    }

    fn set_active_view_mode(&self, mode: &str) {
        self.active_pane().set_view_mode(mode);
        self.sync_view_mode_button(mode);
        self.status_bar.set_zoom_visible(mode == "icons");
        self.publish_menu_state(false);
    }

    fn sync_active_tab_ui(&self) {
        let (pane, split_active) = {
            let active_id = *self.active_tab_id.borrow();
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.iter().find(|t| t.id == active_id) else {
                return;
            };
            let pane = if *tab.active_pane_id.borrow() == PaneId::Secondary {
                tab.secondary_pane.clone()
            } else {
                tab.primary_pane.clone()
            };
            let split_active = *tab.split_view_active.borrow();
            (pane, split_active)
        };

        if split_active {
            self.split_btn.add_css_class("active");
        } else {
            self.split_btn.remove_css_class("active");
        }

        self.syncing_ui.set(true);
        let view_mode = pane.view_mode();
        self.sync_view_mode_button(&view_mode);
        self.status_bar.set_zoom_visible(view_mode == "icons");
        let (sort_by, sort_order) = pane.sort_settings();
        self.group_by_action
            .set_state(&pane.group_by().as_str().to_variant());
        self.sort_by_action
            .set_state(&sort_by.as_str().to_variant());
        self.sort_order_action
            .set_state(&sort_order.as_str().to_variant());
        let query = pane.search_query();
        self.search_entry.set_text(&query);
        self.search_recursive_action
            .set_state(&pane.search_recursive().to_variant());
        let active_kind = pane.kind_filter().unwrap_or_else(|| "all".to_string());
        for (id, btn) in self.criteria_kind_btns.iter() {
            btn.set_active(*id == active_kind);
        }
        self.criteria_computer_btn
            .set_active(pane.search_computer_scope());
        self.criteria_recursive_btn.set_active(pane.search_recursive());
        if query.is_empty() {
            self.search_toggle_btn.remove_css_class("has-query");
            if !self.search_entry.has_focus() && self.is_search_expanded() {
                self.collapse_search(false);
            }
        } else {
            self.search_toggle_btn.add_css_class("has-query");
        }
        self.syncing_ui.set(false);

        if pane.is_recents() {
            self.trash_banner_box.set_visible(false);
            self.sync_path_bar_for_active_pane();
            let title = Self::pane_display_title(&pane);
            self.title_label.set_label(&title);
            self.sidebar.highlight_virtual("target_recents");
            self.back_btn.set_sensitive(pane.can_go_back());
            self.forward_btn.set_sensitive(pane.can_go_forward());
            let free = get_free_space(&pane.current_path());
            self.status_bar
                .update(pane.items_count(), pane.get_selected_items().len(), &free);
        } else if pane.is_applications() {
            self.trash_banner_box.set_visible(false);
            self.sync_path_bar_for_active_pane();
            let title = Self::pane_display_title(&pane);
            self.title_label.set_label(&title);
            self.sidebar.highlight_virtual("target_applications");
            self.back_btn.set_sensitive(pane.can_go_back());
            self.forward_btn.set_sensitive(pane.can_go_forward());
            let free = get_free_space(&pane.current_path());
            self.status_bar
                .update(pane.items_count(), pane.get_selected_items().len(), &free);
        } else if pane.is_all_tags() {
            self.trash_banner_box.set_visible(false);
            self.sync_path_bar_for_active_pane();
            let title = Self::pane_display_title(&pane);
            self.title_label.set_label(&title);
            self.sidebar.highlight_virtual("target_all_tags");
            self.back_btn.set_sensitive(pane.can_go_back());
            self.forward_btn.set_sensitive(pane.can_go_forward());
            let free = get_free_space(&pane.current_path());
            self.status_bar.update(0, 0, &free);
        } else if pane.is_malus_link() {
            self.trash_banner_box.set_visible(false);
            self.sync_path_bar_for_active_pane();
            let title = Self::pane_display_title(&pane);
            self.title_label.set_label(&title);
            let active_id = *self.active_tab_id.borrow();
            self.update_tab_title(active_id);
            self.sidebar.highlight_virtual("target_malus_link");
            self.back_btn.set_sensitive(pane.can_go_back());
            self.forward_btn.set_sensitive(pane.can_go_forward());
            self.status_bar.set_zoom_visible(false);
            self.status_bar.set_custom_text("");
        } else if let Some(tag_id) = pane.active_tag() {
            self.trash_banner_box.set_visible(false);
            self.sync_path_bar_for_active_pane();
            let title = Self::pane_display_title(&pane);
            self.title_label.set_label(&title);
            self.sidebar.highlight_tag(&tag_id);
            self.back_btn.set_sensitive(pane.can_go_back());
            self.forward_btn.set_sensitive(pane.can_go_forward());
            let free = get_free_space(&pane.current_path());
            self.status_bar
                .update(pane.items_count(), pane.get_selected_items().len(), &free);
        } else {
            let curr = pane.current_path();
            self.sync_active_ui(&curr);
            return;
        }
        self.publish_menu_state(false);
    }

    pub fn set_active_pane(&self, id: PaneId) {
        let active_tab_id = *self.active_tab_id.borrow();
        let changed = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.iter().find(|t| t.id == active_tab_id) else {
                return;
            };
            if *tab.active_pane_id.borrow() == id {
                false
            } else {
                *tab.active_pane_id.borrow_mut() = id;
                tab.primary_pane.set_is_active(id == PaneId::Primary);
                tab.secondary_pane.set_is_active(id == PaneId::Secondary);
                let active = if id == PaneId::Secondary {
                    &tab.secondary_pane
                } else {
                    &tab.primary_pane
                };
                tab.tab_title_label
                    .set_label(&Self::pane_display_title(active));
                true
            }
        };
        if changed {
            self.sync_active_tab_ui();
        }
    }

    pub fn toggle_split_view(&self) {
        let active_id = *self.active_tab_id.borrow();
        let current = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .map(|t| *t.split_view_active.borrow())
                .unwrap_or(false)
        };
        self.set_tab_split_view(active_id, !current);
    }

    pub fn toggle_quick_look(&self) {
        let pane = self.active_pane();
        let item = pane.get_selected_item();
        let items = pane.items_snapshot();
        self.toggle_quick_look_window(item, items);
    }

    /// Quick Look como ventana flotante propia (desenfoque del compositor, como en el escritorio).
    /// Si no hay aplicación GTK asociada, recurre a la tarjeta superpuesta dentro de la ventana.
    fn toggle_quick_look_window(
        &self,
        item: Option<crate::fs_backend::FileItem>,
        items: Vec<crate::fs_backend::FileItem>,
    ) {
        if !self.quick_look.is_open() {
            let pane = Rc::downgrade(&self.active_pane());
            self.quick_look
                .set_zoom_source_provider(Some(Rc::new(move |it: &crate::fs_backend::FileItem| {
                    pane.upgrade()?.quick_look_source_rect(it)
                })));
            self.quick_look
                .set_zoom_source_space(malus_de_common::ipc::QuickLookZoomSpace::ClientWindow);
            // Las flechas en Quick Look mueven la selección del panel (la vista previa la sigue).
            let pane = Rc::downgrade(&self.active_pane());
            self.quick_look.set_navigate_handler(Some(Rc::new(move |key| {
                pane.upgrade()
                    .is_some_and(|p| p.navigate_selection_for_quick_look(key))
            })));
        }
        match self.window.application() {
            Some(app) => self.quick_look.toggle_window(&app, item, items),
            None => self
                .quick_look
                .toggle_in_overlay(&self.root_overlay, item, items),
        }
    }

    pub fn open_quick_look_for_path(&self, target: &std::path::Path) {
        let pane = self.active_pane();
        let items = pane.items_snapshot();
        let item = items
            .iter()
            .find(|i| i.path == target)
            .cloned()
            .or_else(|| crate::fs_backend::FileItem::from_path(target));
        self.toggle_quick_look_window(item, items);
    }

    pub fn make_alias_for_paths(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let mut created_any = false;
        let mut last_err: Option<String> = None;
        for src in sources {
            let Some(parent) = src.parent() else {
                continue;
            };
            let is_dir = src.is_dir();
            let file_name = src
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "item".to_string());
            let (stem, ext) = if is_dir {
                (file_name.clone(), String::new())
            } else if let Some((s, e)) = file_name.rsplit_once('.') {
                if s.is_empty() {
                    (file_name.clone(), String::new())
                } else {
                    (s.to_string(), format!(".{}", e))
                }
            } else {
                (file_name.clone(), String::new())
            };

            let mut candidate = parent.join(format!("{} alias{}", stem, ext));
            let mut idx = 2usize;
            while candidate.symlink_metadata().is_ok() {
                candidate = parent.join(format!("{} alias {}{}", stem, idx, ext));
                idx += 1;
            }
            match std::os::unix::fs::symlink(&src, &candidate) {
                Ok(()) => created_any = true,
                Err(e) => last_err = Some(e.to_string()),
            }
        }
        if created_any {
            self.reload_all_panes();
        }
        if let Some(err) = last_err {
            gtk4::AlertDialog::builder()
                .message(err)
                .build()
                .show(Some(&self.window));
        }
    }

    fn share_via_malus_link(&self) {
        let paths = self.selected_paths();
        if paths.is_empty() {
            self.show_malus_link();
            return;
        }
        share_paths_via_malus_link(Some(self.window.upcast_ref()), None, paths);
    }

    pub fn open_get_info(&self, explicit_path: Option<PathBuf>) {
        let target = explicit_path.or_else(|| {
            self.active_pane()
                .get_selected_item()
                .map(|i| i.path)
                .or_else(|| Some(self.active_pane().current_path()))
        });
        let Some(path) = target else { return };
        let bw = self.clone_ref();
        crate::info_window::show_get_info_window(
            &self.window,
            path,
            Rc::new(move || {
                bw.reload_all_panes();
            }),
        );
    }

    fn attach_history_menu(bw: &Rc<Self>, btn: &Button, is_back: bool) {
        let long_press = gtk4::GestureLongPress::new();
        let bw_lp = bw.clone();
        let btn_lp = btn.clone();
        long_press.connect_pressed(move |_, _, _| {
            bw_lp.show_history_popover(&btn_lp, is_back);
        });
        btn.add_controller(long_press);

        let right_click = GestureClick::new();
        right_click.set_button(gdk::BUTTON_SECONDARY);
        let bw_rc = bw.clone();
        let btn_rc = btn.clone();
        right_click.connect_pressed(move |g, _, _, _| {
            g.set_state(gtk4::EventSequenceState::Claimed);
            bw_rc.show_history_popover(&btn_rc, is_back);
        });
        btn.add_controller(right_click);
    }

    fn show_history_popover(&self, anchor: &Button, is_back: bool) {
        let entries = if is_back {
            self.active_pane().history_back_list()
        } else {
            self.active_pane().history_forward_list()
        };
        if entries.is_empty() {
            return;
        }
        let popover = gtk4::Popover::builder()
            .css_classes(["malus-popover-menu"])
            .build();
        popover.set_parent(anchor);
        popover.connect_closed(|p| p.unparent());

        let vbox = GtkBox::new(Orientation::Vertical, 2);
        vbox.set_margin_top(4);
        vbox.set_margin_bottom(4);
        vbox.set_margin_start(4);
        vbox.set_margin_end(4);

        for (idx, path) in entries.into_iter().take(12).enumerate() {
            let label = Self::folder_display_title(&path);
            let item_btn = Button::builder()
                .label(&label)
                .has_frame(false)
                .css_classes(["popover-menu-item"])
                .build();
            if let Some(child) = item_btn.child() {
                if let Some(lbl) = child.downcast_ref::<Label>() {
                    lbl.set_xalign(0.0);
                }
            }
            malus_de_ui::button::style(&item_btn, malus_de_ui::button::Look::MenuRow, 8, 3);
            let bw = self.clone_ref();
            let pop = popover.clone();
            let steps = idx + 1;
            item_btn.connect_clicked(move |_| {
                pop.popdown();
                if is_back {
                    bw.active_pane().go_back_steps(steps);
                } else {
                    bw.active_pane().go_forward_steps(steps);
                }
            });
            vbox.append(&item_btn);
        }

        malus_de_ui::popover::set_content(&popover, &vbox);
        popover.popup();
    }

    pub fn show_recents(&self) {
        self.active_pane().show_recents();
        let title = if malus_de_common::is_spanish_locale() {
            "Recientes"
        } else {
            "Recents"
        };
        self.sync_path_bar_for_active_pane();
        self.title_label.set_label(title);
        self.sidebar.highlight_virtual("target_recents");
        let active_id = *self.active_tab_id.borrow();
        self.update_tab_title(active_id);
    }

    pub fn show_applications(&self) {
        self.active_pane().show_applications();
        let title = if malus_de_common::is_spanish_locale() {
            "Aplicaciones"
        } else {
            "Applications"
        };
        self.sync_path_bar_for_active_pane();
        self.title_label.set_label(title);
        self.sidebar.highlight_virtual("target_applications");
        let active_id = *self.active_tab_id.borrow();
        self.update_tab_title(active_id);
    }

    pub fn show_tag(&self, tag_name: &str) {
        self.active_pane().show_tag_filter(tag_name);
        self.sync_active_tab_ui();
        let active_id = *self.active_tab_id.borrow();
        self.update_tab_title(active_id);
    }

    pub fn open_search_focus(&self) {
        self.expand_search();
        self.search_entry.grab_focus();
    }

    pub fn open_smart_folder_search(&self) {
        self.search_criteria_bar.set_visible(true);
        self.expand_search();
        self.search_entry.grab_focus();
        self.sync_active_tab_ui();
    }

    pub fn open_connect_server(&self) {
        let bw_nav = self.clone_ref();
        crate::network::open_connect_server_dialog(
            self.window.upcast_ref::<gtk4::Window>(),
            move |path| {
                bw_nav.active_pane().navigate_to(path);
            },
        );
    }

    /// «Ir a la carpeta» (⇧⌘G), el mismo de macOS que usa el panel Abrir/Guardar.
    pub fn open_go_to_folder_dialog(&self) {
        let bw_nav = self.clone_ref();
        crate::sheet_dialogs::go_to_folder(
            self.window.upcast_ref(),
            &self.active_pane().current_path(),
            move |path| crate::file_chooser::navigate_to_path(&bw_nav.active_pane(), path),
        );
    }

    fn set_tab_split_view(&self, tab_id: u64, active: bool) {
        let (secondary, split_paned, is_current_tab) = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.iter().find(|t| t.id == tab_id) else {
                return;
            };
            *tab.split_view_active.borrow_mut() = active;
            tab.secondary_pane.widget().set_visible(active);
            tab.primary_pane.set_split_mode_active(active);
            tab.secondary_pane.set_split_mode_active(active);
            let inset = if self.show_sidebar.get() {
                BRANCHES_SIDEBAR_WIDTH
            } else {
                0
            };
            let top_inset = self.current_top_inset.get();
            if active {
                tab.split_paned.set_margin_start(inset);
                tab.split_paned.set_margin_top(top_inset);
                tab.primary_pane.set_sidebar_inset(0);
                tab.primary_pane.set_top_inset(0);
                tab.secondary_pane.set_top_inset(0);
            } else {
                tab.split_paned.set_margin_start(0);
                tab.split_paned.set_margin_top(0);
                tab.primary_pane.set_sidebar_inset(inset);
                tab.primary_pane.set_top_inset(top_inset);
                tab.secondary_pane.set_top_inset(top_inset);
            }
            self.apply_bottom_inset_to_tab(tab);
            (
                tab.secondary_pane.clone(),
                tab.split_paned.clone(),
                *self.active_tab_id.borrow() == tab_id,
            )
        };

        if active {
            if is_current_tab {
                self.split_btn.add_css_class("active");
            }
            split_paned.set_position(430);
            secondary.reload();
        } else {
            if is_current_tab {
                self.split_btn.remove_css_class("active");
                self.set_active_pane(PaneId::Primary);
            } else {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == tab_id) {
                    *tab.active_pane_id.borrow_mut() = PaneId::Primary;
                    tab.primary_pane.set_is_active(true);
                    tab.secondary_pane.set_is_active(false);
                }
            }
        }
    }

    pub fn sync_active_ui(&self, path: &PathBuf) {
        let active = self.active_pane();

        self.back_btn.set_sensitive(active.can_go_back());
        self.forward_btn.set_sensitive(active.can_go_forward());

        let folder_name = Self::folder_display_title(path);
        self.title_label.set_label(&folder_name);

        let active_id = *self.active_tab_id.borrow();
        self.update_tab_title(active_id);

        self.path_bar.widget().set_visible(self.show_path_bar.get());
        self.path_bar.update_path(path);
        self.terminal_drawer.sync_to_branches_folder(path);
        self.sidebar.highlight_path(path);
        let in_trash = crate::operations::is_in_trash_dir(path);
        self.trash_banner_box.set_visible(in_trash);
        if in_trash {
            // «Vaciar» solo se puede pulsar si hay algo que vaciar.
            let has_items = std::fs::read_dir(path).map(|mut rd| rd.next().is_some()).unwrap_or(false);
            if let Some(btn) = self.trash_banner_box.last_child() {
                btn.set_sensitive(has_items);
            }
        }

        let free = get_free_space(path);
        self.status_bar
            .set_zoom_visible(active.view_mode() == "icons");
        self.status_bar.update(
            active.items_count(),
            active.get_selected_items().len(),
            &free,
        );
        self.publish_menu_state(false);
    }

    fn refresh_all_cut_states(&self) {
        let panes: Vec<Rc<FolderPane>> = self
            .tabs
            .borrow()
            .iter()
            .flat_map(|t| [t.primary_pane.clone(), t.secondary_pane.clone()])
            .collect();
        for pane in panes {
            pane.refresh_cut_states();
        }
    }

    fn copy_selected(&self) {
        if self.active_pane().copy_selected() {
            self.refresh_all_cut_states();
        }
    }

    fn cut_selected(&self) {
        if self.active_pane().cut_selected() {
            self.refresh_all_cut_states();
        }
    }

    fn selected_paths_or(&self, fallback_path: PathBuf) -> Vec<PathBuf> {
        let selected: Vec<PathBuf> = self
            .active_pane()
            .get_selected_items()
            .into_iter()
            .map(|i| i.path)
            .collect();
        if selected.iter().any(|p| p == &fallback_path) && !selected.is_empty() {
            selected
        } else {
            vec![fallback_path]
        }
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.active_pane()
            .get_selected_items()
            .into_iter()
            .map(|i| i.path)
            .collect()
    }

    fn copy_or_cut_item_with_selection(
        &self,
        action: crate::operations::ClipboardAction,
        clicked_path: PathBuf,
    ) {
        let paths = self.selected_paths_or(clicked_path);
        crate::operations::set_clipboard(action, paths);
        self.refresh_all_cut_states();
    }

    fn paste_into_folder(&self, dest_dir: PathBuf) {
        if !dest_dir.is_dir() {
            return;
        }
        let job_ui = self.job_ui.clone();
        crate::operations::read_clipboard_payload_async(move |payload| {
            let Some(payload) = payload else { return };
            if payload.paths.is_empty() {
                return;
            }
            match payload.action {
                crate::operations::ClipboardAction::Copy => {
                    job_ui.start_job(
                        JobRequest::Copy {
                            sources: payload.paths,
                            dest_dir,
                        },
                        false,
                    );
                }
                crate::operations::ClipboardAction::Cut => {
                    job_ui.start_job(
                        JobRequest::Move {
                            sources: payload.paths,
                            dest_dir,
                        },
                        true,
                    );
                }
            }
        });
    }

    fn duplicate_paths(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        self.job_ui
            .start_job(JobRequest::Duplicate { sources }, false);
    }

    fn duplicate_selected(&self) {
        self.duplicate_paths(self.selected_paths());
    }

    fn trash_paths(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        if sources
            .iter()
            .any(|p| crate::operations::is_in_trash_dir(p))
        {
            self.confirm_delete_permanent(sources);
            return;
        }
        let cfg = malus_de_common::config::BranchesConfig::load();
        if cfg.warn_before_removing_from_cloud
            && sources
                .iter()
                .any(|p| crate::operations::is_cloud_managed_path(p, &cfg))
        {
            let es = malus_de_common::is_spanish_locale();
            let msg = if es {
                if sources.len() == 1 {
                    "¿Seguro que quieres eliminar este elemento del almacenamiento en la nube?"
                } else {
                    "¿Seguro que quieres eliminar estos elementos del almacenamiento en la nube?"
                }
            } else if sources.len() == 1 {
                "Are you sure you want to remove this item from Cloud Storage?"
            } else {
                "Are you sure you want to remove these items from Cloud Storage?"
            };
            let detail = if es {
                "Se trasladará al basurero y dejará de estar sincronizado en la nube."
            } else {
                "It will be moved to the Trash and removed from Cloud Storage."
            };
            let cancel_lbl = if es { "Cancelar" } else { "Cancel" };
            let confirm_lbl = if es {
                "Trasladar al basurero"
            } else {
                "Move to Trash"
            };
            let dialog = gtk4::AlertDialog::builder()
                .modal(true)
                .message(msg)
                .detail(detail)
                .buttons([cancel_lbl, confirm_lbl])
                .cancel_button(0)
                .default_button(1)
                .build();
            let job_ui = self.job_ui.clone();
            dialog.choose(
                Some(&self.window),
                gio::Cancellable::NONE,
                move |res| {
                    if res == Ok(1) {
                        job_ui.start_job(JobRequest::Trash { sources }, false);
                    }
                },
            );
            return;
        }
        self.job_ui.start_job(JobRequest::Trash { sources }, false);
    }

    fn trash_selected(&self) {
        self.trash_paths(self.selected_paths());
    }

    fn restore_trash_paths(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let mut restored_any = false;
        let mut last_err = None;
        for path in sources {
            match crate::operations::restore_from_trash(&path) {
                Ok(_) => restored_any = true,
                Err(e) => last_err = Some(e),
            }
        }
        if restored_any {
            self.reload_all_panes();
        }
        if let Some(err) = last_err {
            gtk4::AlertDialog::builder()
                .message(err)
                .build()
                .show(Some(&self.window));
        }
    }

    fn confirm_destructive_dialog<F: FnOnce() + 'static>(
        &self,
        title: &str,
        body: &str,
        confirm_label: &str,
        on_confirm: F,
    ) {
        let es = malus_de_common::is_spanish_locale();
        let dialog = gtk4::Window::builder()
            .transient_for(&self.window)
            .destroy_with_parent(true)
            .modal(true)
            .resizable(false)
            .title(title)
            .default_width(380)
            .build();

        let vbox = GtkBox::new(Orientation::Vertical, 12);
        vbox.set_margin_top(16);
        vbox.set_margin_bottom(16);
        vbox.set_margin_start(18);
        vbox.set_margin_end(18);

        let lbl = Label::builder().label(body).wrap(true).xalign(0.0).build();
        vbox.append(&lbl);

        let btns = GtkBox::new(Orientation::Horizontal, 8);
        btns.set_halign(Align::End);
        let cancel_btn = Button::with_label(if es { "Cancelar" } else { "Cancel" });
        let confirm_btn = Button::builder()
            .label(confirm_label)
            .css_classes(["destructive-action"])
            .build();
        btns.append(&cancel_btn);
        btns.append(&confirm_btn);
        vbox.append(&btns);
        dialog.set_child(Some(&vbox));

        let d_cancel = dialog.clone();
        cancel_btn.connect_clicked(move |_| d_cancel.close());

        let cb_slot = std::cell::RefCell::new(Some(on_confirm));
        let d_ok = dialog.clone();
        confirm_btn.connect_clicked(move |_| {
            d_ok.close();
            if let Some(f) = cb_slot.borrow_mut().take() {
                f();
            }
        });

        dialog.present();
    }

    fn confirm_delete_permanent(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            return;
        }
        let es = malus_de_common::is_spanish_locale();
        let body = if sources.len() == 1 {
            let name = sources[0]
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if es {
                format!("¿Seguro que quieres eliminar «{}» permanentemente? Esta acción no se puede deshacer.", name)
            } else {
                format!(
                    "Are you sure you want to permanently delete \"{}\"? This cannot be undone.",
                    name
                )
            }
        } else if es {
            format!("¿Seguro que quieres eliminar {} elementos permanentemente? Esta acción no se puede deshacer.", sources.len())
        } else {
            format!(
                "Are you sure you want to permanently delete {} items? This cannot be undone.",
                sources.len()
            )
        };
        let bw = self.clone_ref();
        self.confirm_destructive_dialog(
            if es {
                "Eliminar permanentemente"
            } else {
                "Delete Permanently"
            },
            &body,
            if es { "Eliminar" } else { "Delete" },
            move || {
                let mut changed = false;
                let mut last_err = None;
                for p in sources {
                    match crate::operations::delete_permanent(&p) {
                        Ok(()) => changed = true,
                        Err(e) => last_err = Some(e),
                    }
                }
                if changed {
                    bw.reload_all_panes();
                }
                if let Some(err) = last_err {
                    gtk4::AlertDialog::builder()
                        .message(err)
                        .build()
                        .show(Some(&bw.window));
                }
            },
        );
    }

    fn confirm_empty_trash(&self) {
        let is_empty = std::fs::read_dir(crate::operations::trash_files_dir())
            .map_or(true, |mut items| items.next().is_none());
        if is_empty {
            return;
        }
        let bw = self.clone_ref();
        malus_de_dialogs::empty_trash::confirm(Some(self.window.upcast_ref()), move || {
            match crate::operations::empty_trash() {
                Ok(_) => malus_de_common::alert_sound::play_effect(malus_de_common::alert_sound::Effect::EmptyTrash),
                Err(err) => gtk4::AlertDialog::builder().message(err).build().show(Some(&bw.window)),
            }
            bw.reload_all_panes();
        });
    }

    fn compress_paths(&self, sources: Vec<PathBuf>, format: ArchiveFormat) {
        if sources.is_empty() {
            return;
        }
        let dest_dir = sources[0]
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.active_pane().current_path());
        self.job_ui.start_job(
            JobRequest::Compress {
                sources,
                dest_dir,
                format,
            },
            false,
        );
    }

    fn extract_archive(&self, archive: PathBuf) {
        if !crate::jobs::is_supported_archive(&archive) {
            return;
        }
        let dest_dir = archive
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.active_pane().current_path());
        self.job_ui
            .start_job(JobRequest::Extract { archive, dest_dir }, false);
    }

    fn move_or_copy_paths_to(&self, dest_dir: PathBuf, sources: Vec<PathBuf>, is_copy: bool) {
        if sources.is_empty() || !dest_dir.is_dir() {
            return;
        }
        let req = if is_copy {
            JobRequest::Copy { sources, dest_dir }
        } else {
            JobRequest::Move { sources, dest_dir }
        };
        self.job_ui.start_job(req, false);
    }

    fn paste_into_active_pane(&self) {
        let active = self.active_pane();
        if active.is_recents() || active.is_applications() {
            return;
        }
        self.paste_into_folder(active.current_path());
    }

    fn setup_actions(&self) {
        let actions = gio::SimpleActionGroup::new();

        let bw_new_tab = self.clone_ref();
        let act_new_tab = gio::SimpleAction::new("new_tab", None);
        act_new_tab.connect_activate(move |_, _| {
            bw_new_tab.open_new_tab_matching_active();
        });
        actions.add_action(&act_new_tab);

        let bw_open_tab = self.clone_ref();
        let act_open_tab = gio::SimpleAction::new("open_in_new_tab", Some(glib::VariantTy::STRING));
        act_open_tab.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_open_tab.open_target_in_new_tab(target);
            }
        });
        actions.add_action(&act_open_tab);

        let bw_reload = self.clone_ref();
        let act_reload = gio::SimpleAction::new("reload", None);
        act_reload.connect_activate(move |_, _| {
            bw_reload.active_pane().reload();
        });
        actions.add_action(&act_reload);

        let bw_hidden = self.clone_ref();
        let act_hidden = gio::SimpleAction::new("toggle_hidden", None);
        act_hidden.connect_activate(move |_, _| {
            bw_hidden.active_pane().toggle_hidden();
        });
        actions.add_action(&act_hidden);

        let bw_term = self.clone_ref();
        let act_term = gio::SimpleAction::new("open_terminal", None);
        act_term.connect_activate(move |_, _| {
            bw_term.toggle_terminal_drawer();
        });
        actions.add_action(&act_term);

        let bw_mkdir = self.clone_ref();
        let act_mkdir = gio::SimpleAction::new("new_folder", None);
        act_mkdir.connect_activate(move |_, _| {
            bw_mkdir.prompt_new_folder();
        });
        actions.add_action(&act_mkdir);

        let bw_dup = self.clone_ref();
        let act_dup = gio::SimpleAction::new("duplicate", None);
        act_dup.connect_activate(move |_, _| {
            bw_dup.duplicate_selected();
        });
        actions.add_action(&act_dup);

        let bw_dup_item = self.clone_ref();
        let act_dup_item = gio::SimpleAction::new("duplicate_item", Some(glib::VariantTy::STRING));
        act_dup_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_dup_item.selected_paths_or(PathBuf::from(target));
                bw_dup_item.duplicate_paths(paths);
            }
        });
        actions.add_action(&act_dup_item);

        let bw_alias_item = self.clone_ref();
        let act_alias_item =
            gio::SimpleAction::new("make_alias_item", Some(glib::VariantTy::STRING));
        act_alias_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_alias_item.selected_paths_or(PathBuf::from(target));
                bw_alias_item.make_alias_for_paths(paths);
            }
        });
        actions.add_action(&act_alias_item);

        let bw_show_orig = self.clone_ref();
        let act_show_orig =
            gio::SimpleAction::new("show_original", Some(glib::VariantTy::STRING));
        act_show_orig.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_show_orig.show_original_for_path(std::path::Path::new(target));
            }
        });
        actions.add_action(&act_show_orig);

        let bw_pdf = self.clone_ref();
        let act_pdf = gio::SimpleAction::new("create_pdf", Some(glib::VariantTy::STRING));
        act_pdf.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths: Vec<PathBuf> = bw_pdf
                    .selected_paths_or(PathBuf::from(target))
                    .into_iter()
                    .filter(|p| crate::fs_backend::is_image_path(p))
                    .collect();
                if !paths.is_empty() {
                    bw_pdf.create_pdf_from_paths(paths);
                }
            }
        });
        actions.add_action(&act_pdf);

        let bw_conv = self.clone_ref();
        let act_conv = gio::SimpleAction::new("convert_images", Some(glib::VariantTy::STRING));
        act_conv.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths: Vec<PathBuf> = bw_conv
                    .selected_paths_or(PathBuf::from(target))
                    .into_iter()
                    .filter(|p| crate::fs_backend::is_image_path(p))
                    .collect();
                if !paths.is_empty() {
                    bw_conv.open_convert_images_dialog(paths);
                }
            }
        });
        actions.add_action(&act_conv);

        let bw_all_tags = self.clone_ref();
        let act_all_tags = gio::SimpleAction::new("show_all_tags", None);
        act_all_tags.connect_activate(move |_, _| {
            bw_all_tags.show_all_tags();
        });
        actions.add_action(&act_all_tags);

        let bw_malus_link = self.clone_ref();
        let act_malus_link = gio::SimpleAction::new("show_malus_link", None);
        act_malus_link.connect_activate(move |_, _| {
            bw_malus_link.show_malus_link();
        });
        actions.add_action(&act_malus_link);

        let bw_open_sf = self.clone_ref();
        let act_open_sf =
            gio::SimpleAction::new("open_smart_folder", Some(glib::VariantTy::INT64));
        act_open_sf.connect_activate(move |_, param| {
            if let Some(id) = param.and_then(|v| v.get::<i64>()) {
                bw_open_sf.open_saved_smart_folder(id);
            }
        });
        actions.add_action(&act_open_sf);

        let bw_info_path = self.clone_ref();
        let act_info_path =
            gio::SimpleAction::new("get_info_path", Some(glib::VariantTy::STRING));
        act_info_path.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_info_path.open_get_info(Some(PathBuf::from(target)));
            }
        });
        actions.add_action(&act_info_path);

        let bw_ql_item = self.clone_ref();
        let act_ql_item =
            gio::SimpleAction::new("quick_look_item", Some(glib::VariantTy::STRING));
        act_ql_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_ql_item.open_quick_look_for_path(std::path::Path::new(target));
            }
        });
        actions.add_action(&act_ql_item);

        let bw_undo = self.clone_ref();
        let act_undo = gio::SimpleAction::new("undo", None);
        act_undo.connect_activate(move |_, _| {
            bw_undo.job_ui.undo_last();
        });
        actions.add_action(&act_undo);

        let bw_redo = self.clone_ref();
        let act_redo = gio::SimpleAction::new("redo", None);
        act_redo.connect_activate(move |_, _| {
            bw_redo.job_ui.redo_last();
        });
        actions.add_action(&act_redo);

        let bw_batch_ren = self.clone_ref();
        let act_batch_ren = gio::SimpleAction::new("batch_rename", None);
        act_batch_ren.connect_activate(move |_, _| {
            bw_batch_ren.open_batch_rename_dialog();
        });
        actions.add_action(&act_batch_ren);

        let bw_undo_ren = self.clone_ref();
        let act_undo_ren = gio::SimpleAction::new(
            "record_undo_rename",
            Some(glib::VariantTy::new("(ss)").expect("valid variant type")),
        );
        act_undo_ren.connect_activate(move |_, param| {
            if let Some((old_s, new_s)) = param.and_then(|v| v.get::<(String, String)>()) {
                bw_undo_ren.job_ui.push_undo(UndoEntry::Rename {
                    from: PathBuf::from(old_s),
                    to: PathBuf::from(new_s),
                });
            }
        });
        actions.add_action(&act_undo_ren);

        let bw_undo_created = self.clone_ref();
        let act_undo_created =
            gio::SimpleAction::new("record_undo_created", Some(glib::VariantTy::STRING_ARRAY));
        act_undo_created.connect_activate(move |_, param| {
            if let Some(paths) = param.and_then(|v| v.get::<Vec<String>>()) {
                bw_undo_created.job_ui.push_undo(UndoEntry::CreatedPaths {
                    paths: paths.into_iter().map(PathBuf::from).collect(),
                });
            }
        });
        actions.add_action(&act_undo_created);

        let bw_move_to = self.clone_ref();
        let act_move_to = gio::SimpleAction::new(
            "move_paths_to",
            Some(glib::VariantTy::new("(sas)").expect("valid variant type")),
        );
        act_move_to.connect_activate(move |_, param| {
            if let Some((dest, paths)) = param.and_then(|v| v.get::<(String, Vec<String>)>()) {
                bw_move_to.move_or_copy_paths_to(
                    PathBuf::from(dest),
                    paths.into_iter().map(PathBuf::from).collect(),
                    false,
                );
            }
        });
        actions.add_action(&act_move_to);

        let bw_copy_to = self.clone_ref();
        let act_copy_to = gio::SimpleAction::new(
            "copy_paths_to",
            Some(glib::VariantTy::new("(sas)").expect("valid variant type")),
        );
        act_copy_to.connect_activate(move |_, param| {
            if let Some((dest, paths)) = param.and_then(|v| v.get::<(String, Vec<String>)>()) {
                bw_copy_to.move_or_copy_paths_to(
                    PathBuf::from(dest),
                    paths.into_iter().map(PathBuf::from).collect(),
                    true,
                );
            }
        });
        actions.add_action(&act_copy_to);

        let bw_comp_zip = self.clone_ref();
        let act_comp_zip = gio::SimpleAction::new("compress_zip", None);
        act_comp_zip.connect_activate(move |_, _| {
            bw_comp_zip.compress_paths(bw_comp_zip.selected_paths(), ArchiveFormat::Zip);
        });
        actions.add_action(&act_comp_zip);

        let bw_comp_targz = self.clone_ref();
        let act_comp_targz = gio::SimpleAction::new("compress_targz", None);
        act_comp_targz.connect_activate(move |_, _| {
            bw_comp_targz.compress_paths(bw_comp_targz.selected_paths(), ArchiveFormat::TarGz);
        });
        actions.add_action(&act_comp_targz);

        let bw_comp_item = self.clone_ref();
        let act_comp_item = gio::SimpleAction::new("compress_item", Some(glib::VariantTy::STRING));
        act_comp_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_comp_item.selected_paths_or(PathBuf::from(target));
                bw_comp_item.compress_paths(paths, ArchiveFormat::Zip);
            }
        });
        actions.add_action(&act_comp_item);

        let bw_extract = self.clone_ref();
        let act_extract = gio::SimpleAction::new("extract", None);
        act_extract.connect_activate(move |_, _| {
            if let Some(item) = bw_extract.active_pane().get_selected_item() {
                bw_extract.extract_archive(item.path);
            }
        });
        actions.add_action(&act_extract);

        let bw_extract_item = self.clone_ref();
        let act_extract_item =
            gio::SimpleAction::new("extract_item", Some(glib::VariantTy::STRING));
        act_extract_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_extract_item.extract_archive(PathBuf::from(target));
            }
        });
        actions.add_action(&act_extract_item);

        let bw_copy_sel = self.clone_ref();
        let act_copy = gio::SimpleAction::new("copy", None);
        act_copy.connect_activate(move |_, _| {
            bw_copy_sel.copy_selected();
        });
        actions.add_action(&act_copy);

        let bw_cut_sel = self.clone_ref();
        let act_cut = gio::SimpleAction::new("cut", None);
        act_cut.connect_activate(move |_, _| {
            bw_cut_sel.cut_selected();
        });
        actions.add_action(&act_cut);

        let bw_paste = self.clone_ref();
        let act_paste = gio::SimpleAction::new("paste", None);
        act_paste.connect_activate(move |_, _| {
            bw_paste.paste_into_active_pane();
        });
        actions.add_action(&act_paste);

        let bw_copy_item = self.clone_ref();
        let act_copy_item = gio::SimpleAction::new("copy_item", Some(glib::VariantTy::STRING));
        act_copy_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_copy_item.copy_or_cut_item_with_selection(
                    crate::operations::ClipboardAction::Copy,
                    PathBuf::from(target),
                );
            }
        });
        actions.add_action(&act_copy_item);

        let bw_cut_item = self.clone_ref();
        let act_cut_item = gio::SimpleAction::new("cut_item", Some(glib::VariantTy::STRING));
        act_cut_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_cut_item.copy_or_cut_item_with_selection(
                    crate::operations::ClipboardAction::Cut,
                    PathBuf::from(target),
                );
            }
        });
        actions.add_action(&act_cut_item);

        let bw_paste_into = self.clone_ref();
        let act_paste_into = gio::SimpleAction::new("paste_into", Some(glib::VariantTy::STRING));
        act_paste_into.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_paste_into.paste_into_folder(PathBuf::from(target));
            }
        });
        actions.add_action(&act_paste_into);

        let bw_trash = self.clone_ref();
        let act_trash = gio::SimpleAction::new("trash", None);
        act_trash.connect_activate(move |_, _| {
            bw_trash.trash_selected();
        });
        actions.add_action(&act_trash);

        let bw_trash_item = self.clone_ref();
        let act_trash_item = gio::SimpleAction::new("trash_item", Some(glib::VariantTy::STRING));
        act_trash_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_trash_item.selected_paths_or(PathBuf::from(target));
                bw_trash_item.trash_paths(paths);
            }
        });
        actions.add_action(&act_trash_item);

        let bw_get_info = self.clone_ref();
        let act_get_info = gio::SimpleAction::new("get_info", None);
        act_get_info.connect_activate(move |_, _| {
            bw_get_info.open_get_info(None);
        });
        actions.add_action(&act_get_info);

        let bw_get_info_item = self.clone_ref();
        let act_get_info_item =
            gio::SimpleAction::new("get_info_item", Some(glib::VariantTy::STRING));
        act_get_info_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                bw_get_info_item.open_get_info(Some(PathBuf::from(target)));
            }
        });
        actions.add_action(&act_get_info_item);

        {
            let bw_grp = self.clone_ref();
            let act_gb = self.group_by_action.clone();
            self.group_by_action.connect_activate(move |_, param| {
                if let Some(val) = param.and_then(|v| v.str()) {
                    let new_group = crate::state::GroupBy::from_str(val);
                    act_gb.set_state(&new_group.as_str().to_variant());
                    bw_grp.active_pane().set_group_by(new_group);
                    bw_grp.publish_menu_state(false);
                }
            });
            actions.add_action(&self.group_by_action);

            let bw_sort = self.clone_ref();
            let act_sb = self.sort_by_action.clone();
            let act_so_for_sb = self.sort_order_action.clone();
            self.sort_by_action.connect_activate(move |_, param| {
                if let Some(val) = param.and_then(|v| v.str()) {
                    let new_by = crate::state::SortBy::from_str(val);
                    act_sb.set_state(&new_by.as_str().to_variant());
                    let pane = bw_sort.active_pane();
                    let (prev_by, prev_order) = pane.sort_settings();
                    let next_order = if new_by != prev_by {
                        match new_by {
                            crate::state::SortBy::DateLastOpened
                            | crate::state::SortBy::DateAdded
                            | crate::state::SortBy::DateModified
                            | crate::state::SortBy::DateCreated
                            | crate::state::SortBy::Size => crate::state::SortOrder::Descending,
                            crate::state::SortBy::Name
                            | crate::state::SortBy::Kind
                            | crate::state::SortBy::Tags => crate::state::SortOrder::Ascending,
                        }
                    } else {
                        prev_order
                    };
                    act_so_for_sb.set_state(&next_order.as_str().to_variant());
                    pane.set_sort(new_by, next_order);
                    bw_sort.publish_menu_state(false);
                }
            });
            actions.add_action(&self.sort_by_action);

            let bw_dir = self.clone_ref();
            let act_so = self.sort_order_action.clone();
            self.sort_order_action.connect_activate(move |_, param| {
                if let Some(val) = param.and_then(|v| v.str()) {
                    act_so.set_state(&val.to_variant());
                    let pane = bw_dir.active_pane();
                    let (by, _) = pane.sort_settings();
                    pane.set_sort(by, crate::state::SortOrder::from_str(val));
                }
            });
            actions.add_action(&self.sort_order_action);
        }

        let bw_restore = self.clone_ref();
        let act_restore = gio::SimpleAction::new("restore_trash", None);
        act_restore.connect_activate(move |_, _| {
            bw_restore.restore_trash_paths(bw_restore.selected_paths());
        });
        actions.add_action(&act_restore);

        let bw_restore_item = self.clone_ref();
        let act_restore_item =
            gio::SimpleAction::new("restore_item", Some(glib::VariantTy::STRING));
        act_restore_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_restore_item.selected_paths_or(PathBuf::from(target));
                bw_restore_item.restore_trash_paths(paths);
            }
        });
        actions.add_action(&act_restore_item);

        let bw_empty_trash = self.clone_ref();
        let act_empty_trash = gio::SimpleAction::new("empty_trash", None);
        act_empty_trash.connect_activate(move |_, _| {
            bw_empty_trash.confirm_empty_trash();
        });
        actions.add_action(&act_empty_trash);

        let bw_del_perm = self.clone_ref();
        let act_del_perm = gio::SimpleAction::new("delete_permanent", None);
        act_del_perm.connect_activate(move |_, _| {
            bw_del_perm.confirm_delete_permanent(bw_del_perm.selected_paths());
        });
        actions.add_action(&act_del_perm);

        let bw_del_perm_item = self.clone_ref();
        let act_del_perm_item =
            gio::SimpleAction::new("delete_permanent_item", Some(glib::VariantTy::STRING));
        act_del_perm_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_del_perm_item.selected_paths_or(PathBuf::from(target));
                bw_del_perm_item.confirm_delete_permanent(paths);
            }
        });
        actions.add_action(&act_del_perm_item);

        let bw_toggle_tag = self.clone_ref();
        let act_toggle_tag = gio::SimpleAction::new("toggle_tag", Some(glib::VariantTy::STRING));
        act_toggle_tag.connect_activate(move |_, param| {
            if let Some(tag_id) = param.and_then(|v| v.str()) {
                let paths = bw_toggle_tag.selected_paths();
                bw_toggle_tag
                    .active_pane()
                    .toggle_tag_on_paths(tag_id, &paths);
            }
        });
        actions.add_action(&act_toggle_tag);

        let bw_toggle_tag_item = self.clone_ref();
        let act_toggle_tag_item = gio::SimpleAction::new(
            "toggle_tag_item",
            Some(glib::VariantTy::new("(ss)").expect("valid variant type")),
        );
        act_toggle_tag_item.connect_activate(move |_, param| {
            if let Some((tag_id, target)) = param.and_then(|v| v.get::<(String, String)>()) {
                let paths = bw_toggle_tag_item.selected_paths_or(PathBuf::from(target));
                bw_toggle_tag_item
                    .active_pane()
                    .toggle_tag_on_paths(&tag_id, &paths);
            }
        });
        actions.add_action(&act_toggle_tag_item);

        let bw_clear_tags = self.clone_ref();
        let act_clear_tags = gio::SimpleAction::new("clear_tags", None);
        act_clear_tags.connect_activate(move |_, _| {
            let paths = bw_clear_tags.selected_paths();
            bw_clear_tags.active_pane().clear_tags_on_paths(&paths);
        });
        actions.add_action(&act_clear_tags);

        let bw_clear_tags_item = self.clone_ref();
        let act_clear_tags_item =
            gio::SimpleAction::new("clear_tags_item", Some(glib::VariantTy::STRING));
        act_clear_tags_item.connect_activate(move |_, param| {
            if let Some(target) = param.and_then(|v| v.str()) {
                let paths = bw_clear_tags_item.selected_paths_or(PathBuf::from(target));
                bw_clear_tags_item.active_pane().clear_tags_on_paths(&paths);
            }
        });
        actions.add_action(&act_clear_tags_item);

        let bw_copy = self.clone_ref();
        let act_copy_path = gio::SimpleAction::new("copy_path", None);
        act_copy_path.connect_activate(move |_, _| {
            let path = if let Some(item) = bw_copy.active_pane().get_selected_item() {
                item.path
            } else {
                bw_copy.active_pane().current_path()
            };
            bw_copy.window.clipboard().set_text(&path.to_string_lossy());
        });
        actions.add_action(&act_copy_path);

        let bw_link = self.clone_ref();
        let act_link = gio::SimpleAction::new("share_malus_link", None);
        act_link.connect_activate(move |_, _| {
            bw_link.share_via_malus_link();
        });
        actions.add_action(&act_link);

        let bw_kde = self.clone_ref();
        let act_kde = gio::SimpleAction::new("share_kdeconnect", None);
        act_kde.connect_activate(move |_, _| {
            let path = if let Some(item) = bw_kde.active_pane().get_selected_item() {
                item.path
            } else {
                bw_kde.active_pane().current_path()
            };
            let _ = std::process::Command::new("kdeconnect-handler")
                .arg(&path)
                .spawn();
        });
        actions.add_action(&act_kde);

        let bw_email = self.clone_ref();
        let act_email = gio::SimpleAction::new("share_email", None);
        act_email.connect_activate(move |_, _| {
            let path = if let Some(item) = bw_email.active_pane().get_selected_item() {
                item.path
            } else {
                bw_email.active_pane().current_path()
            };
            // Codificar en porcentaje `subject` y `body` para impedir inyección de parámetros
            // `mailto:` (`&attach=`, `&bcc=`, saltos de línea; ADR 0024, B12).
            let encode_query = |s: &str| -> String {
                let mut out = String::with_capacity(s.len());
                for b in s.bytes() {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                        out.push(b as char);
                    } else {
                        out.push_str(&format!("%{:02X}", b));
                    }
                }
                out
            };
            let subject = encode_query("Compartido desde Malus DE");
            let body = encode_query(&path.to_string_lossy());
            let mailto = format!("mailto:?subject={subject}&body={body}");
            let mut cmd = std::process::Command::new("xdg-open");
            cmd.arg(mailto);
            malus_de_common::config::apply_isolated_environment(&mut cmd);
            let _ = cmd.spawn();
        });
        actions.add_action(&act_email);

        let bw_rec = self.clone_ref();
        self.search_recursive_action
            .connect_activate(move |act, _| {
                let next = !act.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
                act.set_state(&next.to_variant());
                if !bw_rec.syncing_ui.get() {
                    bw_rec.active_pane().set_search_recursive(next);
                }
            });
        actions.add_action(&self.search_recursive_action);

        let bw_conn = self.clone_ref();
        let act_conn = gio::SimpleAction::new("connect_server", None);
        act_conn.connect_activate(move |_, _| {
            let bw_nav = bw_conn.clone_ref();
            crate::network::open_connect_server_dialog(
                bw_conn.window.upcast_ref::<gtk4::Window>(),
                move |path| {
                    bw_nav.active_pane().navigate_to(path);
                },
            );
        });
        actions.add_action(&act_conn);

        let bw_vm = self.clone_ref();
        let act_vm = gio::SimpleAction::new("set_view_mode", Some(glib::VariantTy::STRING));
        act_vm.connect_activate(move |_, param| {
            if let Some(mode) = param.and_then(|v| v.str()) {
                bw_vm.active_pane().set_view_mode(mode);
                bw_vm.sync_active_tab_ui();
            }
        });
        actions.add_action(&act_vm);

        let bw_grp = self.clone_ref();
        let act_grp = gio::SimpleAction::new("toggle_use_groups", None);
        act_grp.connect_activate(move |_, _| {
            let pane = bw_grp.active_pane();
            pane.set_use_groups(!pane.use_groups());
            bw_grp.sync_active_tab_ui();
        });
        actions.add_action(&act_grp);

        let bw_crit = self.clone_ref();
        let act_crit = gio::SimpleAction::new("toggle_search_criteria", None);
        act_crit.connect_activate(move |_, _| {
            let next = !bw_crit.search_criteria_bar.is_visible();
            bw_crit.search_criteria_bar.set_visible(next);
            if next {
                if !bw_crit.is_search_expanded() {
                    bw_crit.expand_search();
                } else {
                    bw_crit.search_entry.grab_focus();
                }
            } else {
                bw_crit.active_pane().set_kind_filter(None);
            }
            bw_crit.sync_active_tab_ui();
        });
        actions.add_action(&act_crit);

        let bw_align = self.clone_ref();
        let act_align = gio::SimpleAction::new("align_icons", None);
        act_align.connect_activate(move |_, _| {
            bw_align.active_pane().align_icon_grid();
        });
        actions.add_action(&act_align);

        let bw_vo = self.clone_ref();
        let act_vo = gio::SimpleAction::new("show_view_options", None);
        act_vo.connect_activate(move |_, _| {
            bw_vo.toggle_view_options_window();
        });
        actions.add_action(&act_vo);

        self.window.insert_action_group("win", Some(&actions));
    }

    fn is_view_options_open(&self) -> bool {
        self.view_options_window.borrow().is_some()
    }

    fn current_view_options_snapshot(&self) -> crate::view_options::ViewOptionsSnapshot {
        let pane = self.active_pane();
        let folder_path = pane.current_path();
        let folder_name = Self::pane_display_title(&pane);
        let (sort_by, _) = pane.sort_settings();
        let always_open_view = crate::db::open_db()
            .ok()
            .and_then(|conn| crate::db::get_folder_always_open_view(&conn, &folder_path));
        crate::view_options::ViewOptionsSnapshot {
            folder_name,
            folder_path,
            view_mode: pane.view_mode(),
            group_by: pane.group_by(),
            sort_by,
            icon_layout_mode: pane.icon_layout_mode(),
            always_open_view,
        }
    }

    fn refresh_view_options_window(&self) {
        let win_opt = self.view_options_window.borrow().clone();
        if let Some(vo) = win_opt {
            vo.refresh(self.current_view_options_snapshot());
        }
    }

    fn toggle_view_options_window(&self) {
        if let Some(existing) = self.view_options_window.borrow_mut().take() {
            existing.close();
            self.publish_menu_state(true);
            return;
        }

        let snap = self.current_view_options_snapshot();
        let holder = self.view_options_window.clone();
        let bw_gb = self.clone_ref();
        let bw_sb = self.clone_ref();
        let bw_prev = self.clone_ref();
        let bw_save = self.clone_ref();
        let bw_closed = self.clone_ref();

        let callbacks = crate::view_options::ViewOptionsCallbacks {
            on_group_by: Rc::new(move |gb| {
                bw_gb.active_pane().set_group_by(gb);
                bw_gb.group_by_action.set_state(&gb.as_str().to_variant());
                bw_gb.publish_menu_state(false);
            }),
            on_sort_by: Rc::new(move |sb_opt| {
                let p = bw_sb.active_pane();
                if let Some(sb) = sb_opt {
                    if p.view_mode() == "icons" {
                        p.set_icon_layout_mode(crate::db::LayoutMode::Auto);
                    }
                    let (_, order) = p.sort_settings();
                    p.set_sort(sb, order);
                    bw_sb.sort_by_action.set_state(&sb.as_str().to_variant());
                } else if p.view_mode() == "icons" {
                    p.set_icon_layout_mode(crate::db::LayoutMode::Freeform);
                }
                bw_sb.publish_menu_state(false);
            }),
            on_config_preview: Rc::new(move |cfg| {
                bw_prev.apply_branches_config(&cfg);
            }),
            on_config_save_defaults: Rc::new(move |cfg| {
                let _ = cfg.save();
                bw_save.apply_branches_config(&cfg);
            }),
            on_always_open_changed: Rc::new(move |folder, mode_opt| {
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::set_folder_always_open_view(
                        &conn,
                        &folder,
                        mode_opt.as_deref(),
                    );
                }
            }),
            on_closed: Rc::new(move || {
                *holder.borrow_mut() = None;
                bw_closed.publish_menu_state(true);
            }),
        };

        let vo = crate::view_options::ViewOptionsWindow::new(&self.window, snap, callbacks);
        *self.view_options_window.borrow_mut() = Some(vo.clone());
        vo.present();
        self.publish_menu_state(true);
    }

    fn prompt_new_folder(&self) {
        self.active_pane().create_new_folder_and_rename();
    }

    fn setup_keybindings(&self) {
        let key_controller = EventControllerKey::new();
        // Fase Capture para interceptar Enter/Return (como en macOS Finder) antes de que
        // un GtkListBox hijo lo consuma como row-activated.
        key_controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let bw = self.clone_ref();
        let typeahead = Rc::new(RefCell::new(crate::views::TypeAheadState::new()));

        key_controller.connect_key_pressed(move |_, keyval, _keycode, state| {
            let is_alt = state.contains(gdk::ModifierType::ALT_MASK);
            let is_ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            let is_command =
                state.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK);
            let is_shift = state.contains(gdk::ModifierType::SHIFT_MASK);

            if is_ctrl
                && !is_alt
                && !is_shift
                && !is_command
                && matches!(keyval, gdk::Key::grave | gdk::Key::asciitilde)
            {
                bw.toggle_terminal_drawer();
                return glib::Propagation::Stop;
            }

            if bw.terminal_drawer.is_focused() {
                return glib::Propagation::Proceed;
            }

            if bw.quick_look.is_open() {
                if (is_ctrl || is_command)
                    && matches!(keyval, gdk::Key::c | gdk::Key::C)
                    && bw.quick_look.copy_live_text()
                {
                    return glib::Propagation::Stop;
                }
                if (is_ctrl || is_command)
                    && matches!(keyval, gdk::Key::a | gdk::Key::A)
                    && bw.quick_look.select_all_live_text()
                {
                    return glib::Propagation::Stop;
                }
                if !is_ctrl
                    && !is_alt
                    && matches!(
                        keyval,
                        gdk::Key::space | gdk::Key::KP_Space | gdk::Key::Escape
                    )
                {
                    bw.quick_look.close();
                    return glib::Propagation::Stop;
                }
                if !is_ctrl
                    && !is_alt
                    && !is_shift
                    && matches!(
                        keyval,
                        gdk::Key::Left | gdk::Key::Right | gdk::Key::Up | gdk::Key::Down
                    )
                    && bw.quick_look.navigate(keyval)
                {
                    return glib::Propagation::Stop;
                }
                if !is_ctrl && !is_alt && !is_shift && keyval == gdk::Key::Page_Up {
                    if bw.quick_look.step_pdf_page(-1) {
                        return glib::Propagation::Stop;
                    }
                }
                if !is_ctrl && !is_alt && !is_shift && keyval == gdk::Key::Page_Down {
                    if bw.quick_look.step_pdf_page(1) {
                        return glib::Propagation::Stop;
                    }
                }
            }

            if keyval == gdk::Key::Escape && bw.is_search_expanded() {
                bw.collapse_search(true);
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command) && !is_alt && !is_shift && matches!(keyval, gdk::Key::n | gdk::Key::N) {
                if let Some(app) = bw.window.application() {
                    Self::open_default(&app, &gtk4::glib::home_dir());
                }
                return glib::Propagation::Stop;
            }

            if is_ctrl && !is_alt && !is_shift && (keyval == gdk::Key::t || keyval == gdk::Key::T) {
                bw.open_new_tab_matching_active();
                return glib::Propagation::Stop;
            }

            if is_ctrl && !is_alt && !is_shift && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
                bw.close_active_tab();
                return glib::Propagation::Stop;
            }

            if is_ctrl && !is_alt && (keyval == gdk::Key::Tab || keyval == gdk::Key::ISO_Left_Tab) {
                bw.cycle_tab(if is_shift { -1 } else { 1 });
                return glib::Propagation::Stop;
            }

            if is_ctrl && !is_alt && !is_shift && keyval == gdk::Key::Page_Down {
                bw.cycle_tab(1);
                return glib::Propagation::Stop;
            }

            if is_ctrl && !is_alt && !is_shift && keyval == gdk::Key::Page_Up {
                bw.cycle_tab(-1);
                return glib::Propagation::Stop;
            }

            if is_ctrl && (keyval == gdk::Key::f || keyval == gdk::Key::F) {
                if bw.is_search_expanded() {
                    bw.collapse_search(true);
                } else {
                    bw.expand_search();
                }
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command) && (keyval == gdk::Key::i || keyval == gdk::Key::I) {
                bw.open_get_info(None);
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command) && !is_alt && !is_shift && keyval == gdk::Key::comma {
                crate::settings_window::spawn_branches_settings_process();
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command)
                && !is_alt
                && !is_shift
                && (keyval == gdk::Key::j || keyval == gdk::Key::J)
            {
                bw.toggle_view_options_window();
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command)
                && is_shift
                && !is_alt
                && keyval == gdk::Key::BackSpace
            {
                bw.confirm_empty_trash();
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command)
                && !is_alt
                && !is_shift
                && (keyval == gdk::Key::k || keyval == gdk::Key::K)
            {
                let bw_nav = bw.clone_ref();
                crate::network::open_connect_server_dialog(
                    bw.window.upcast_ref::<gtk4::Window>(),
                    move |path| {
                        bw_nav.active_pane().navigate_to(path);
                    },
                );
                return glib::Propagation::Stop;
            }

            if keyval == gdk::Key::F3 {
                bw.toggle_split_view();
                return glib::Propagation::Stop;
            }

            let focus_widget = gtk4::prelude::GtkWindowExt::focus(&bw.window);
            let focus_is_editable = focus_widget
                .as_ref()
                .is_some_and(|w| w.is::<gtk4::Editable>() || w.is::<gtk4::Text>());
            let focus_in_sidebar = focus_widget
                .as_ref()
                .and_then(|w| w.ancestor(gtk4::ListBox::static_type()))
                .is_some_and(|lb| lb.has_css_class("branches-sidebar"));

            let focus_in_header = focus_widget
                .as_ref()
                .and_then(|w| w.ancestor(gtk4::Box::static_type()))
                .is_some_and(|b| b.has_css_class("branches-header-toolbar"));

            // En la vista de rejilla/iconos, las teclas de dirección navegan entre carpetas/archivos
            // en lugar de escapar el foco hacia los botones superiores o de los paneles (accesibles con Tab / Shift+Tab).
            if !focus_is_editable
                && !focus_in_sidebar
                && !focus_in_header
                && !is_alt
                && !is_ctrl
                && !is_shift
                && matches!(
                    keyval,
                    gdk::Key::Left | gdk::Key::Right | gdk::Key::Up | gdk::Key::Down
                )
                && bw.active_pane().navigate_icon_grid(keyval)
            {
                return glib::Propagation::Stop;
            }

            // En macOS Finder, Enter / Return (y F2) activa el renombrado inline del archivo/carpeta
            // seleccionado o del marcador seleccionado en la barra lateral.
            if !focus_is_editable
                && !is_alt
                && !is_ctrl
                && !is_shift
                && matches!(
                    keyval,
                    gdk::Key::F2 | gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter
                )
            {
                if focus_in_sidebar {
                    if bw.sidebar.rename_selected_bookmark() {
                        return glib::Propagation::Stop;
                    }
                } else {
                    if bw.active_pane().get_selected_items().len() >= 2 {
                        bw.open_batch_rename_dialog();
                    } else {
                        bw.active_pane().rename_selected();
                    }
                    return glib::Propagation::Stop;
                }
            }

            if !focus_is_editable
                && ((is_ctrl && keyval == gdk::Key::Down)
                    || (is_ctrl && (keyval == gdk::Key::o || keyval == gdk::Key::O)))
            {
                bw.active_pane().open_selected();
                return glib::Propagation::Stop;
            }

            if !focus_is_editable
                && !is_ctrl
                && !is_alt
                && !is_command
                && matches!(keyval, gdk::Key::space | gdk::Key::KP_Space)
            {
                if !focus_in_sidebar && !focus_in_header && typeahead.borrow().is_active() {
                    let _ = bw
                        .active_pane()
                        .typeahead_select(' ', &mut typeahead.borrow_mut());
                    return glib::Propagation::Stop;
                }
                bw.toggle_quick_look();
                return glib::Propagation::Stop;
            }

            if is_alt && keyval == gdk::Key::Left {
                bw.active_pane().go_back();
                return glib::Propagation::Stop;
            }
            if is_alt && keyval == gdk::Key::Right {
                bw.active_pane().go_forward();
                return glib::Propagation::Stop;
            }
            if (is_alt && keyval == gdk::Key::Up)
                || (!focus_is_editable && keyval == gdk::Key::BackSpace)
            {
                bw.active_pane().go_up();
                return glib::Propagation::Stop;
            }
            if is_ctrl && (keyval == gdk::Key::h || keyval == gdk::Key::H) {
                bw.active_pane().toggle_hidden();
                return glib::Propagation::Stop;
            }
            if (is_ctrl && (keyval == gdk::Key::r || keyval == gdk::Key::R))
                || keyval == gdk::Key::F5
            {
                bw.active_pane().reload();
                return glib::Propagation::Stop;
            }

            if !focus_is_editable && (is_ctrl || is_command) && !is_alt && !is_shift {
                if keyval == gdk::Key::a || keyval == gdk::Key::A {
                    bw.active_pane().select_all();
                    return glib::Propagation::Stop;
                }
            }

            if !focus_is_editable && (is_ctrl || is_command) && !is_alt && !is_shift {
                if keyval == gdk::Key::c || keyval == gdk::Key::C {
                    bw.copy_selected();
                    return glib::Propagation::Stop;
                }
                if keyval == gdk::Key::x || keyval == gdk::Key::X {
                    bw.cut_selected();
                    return glib::Propagation::Stop;
                }
                if keyval == gdk::Key::v || keyval == gdk::Key::V {
                    bw.paste_into_active_pane();
                    return glib::Propagation::Stop;
                }
                if keyval == gdk::Key::z || keyval == gdk::Key::Z {
                    bw.job_ui.undo_last();
                    return glib::Propagation::Stop;
                }
                if keyval == gdk::Key::y || keyval == gdk::Key::Y {
                    bw.job_ui.redo_last();
                    return glib::Propagation::Stop;
                }
            }

            if !focus_is_editable
                && (is_ctrl || is_command)
                && !is_alt
                && is_shift
                && (keyval == gdk::Key::z || keyval == gdk::Key::Z)
            {
                bw.job_ui.redo_last();
                return glib::Propagation::Stop;
            }

            if (is_ctrl || is_command)
                && !is_alt
                && !is_shift
                && (keyval == gdk::Key::d || keyval == gdk::Key::D)
            {
                bw.duplicate_selected();
                return glib::Propagation::Stop;
            }
            if !focus_is_editable
                && ((is_shift && keyval == gdk::Key::Delete)
                    || (is_command && is_alt && keyval == gdk::Key::BackSpace))
            {
                bw.confirm_delete_permanent(bw.selected_paths());
                return glib::Propagation::Stop;
            }
            if !focus_is_editable && keyval == gdk::Key::Delete {
                bw.trash_selected();
                return glib::Propagation::Stop;
            }

            if is_ctrl {
                match keyval {
                    gdk::Key::_1 => {
                        bw.set_active_view_mode("icons");
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::_2 => {
                        bw.set_active_view_mode("list");
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::_3 => {
                        bw.set_active_view_mode("columns");
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::_4 => {
                        bw.set_active_view_mode("gallery");
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }

            if keyval == gdk::Key::Escape && typeahead.borrow().is_active() {
                typeahead.borrow_mut().clear();
                return glib::Propagation::Stop;
            }

            if !focus_is_editable
                && !focus_in_sidebar
                && !focus_in_header
                && !is_ctrl
                && !is_alt
                && !is_command
            {
                if let Some(ch) = keyval.to_unicode() {
                    if !ch.is_control() && ch != ' ' {
                        if bw
                            .active_pane()
                            .typeahead_select(ch, &mut typeahead.borrow_mut())
                        {
                            return glib::Propagation::Stop;
                        }
                    }
                }
            }

            glib::Propagation::Proceed
        });

        self.window.add_controller(key_controller);
    }

    fn is_search_expanded(&self) -> bool {
        self.search_expanded.get()
    }

    fn animate_search_width(&self, expand: bool) {
        self.search_expanded.set(expand);
        let next_gen = self.search_anim_gen.get().wrapping_add(1);
        self.search_anim_gen.set(next_gen);

        let start_p = self.search_anim_progress.get();
        let target_p = if expand { 1.0 } else { 0.0 };
        self.search_field.set_progress(start_p, expand);
        if expand {
            self.search_entry.grab_focus();
            if !self.search_entry.text().is_empty() {
                self.search_entry.select_region(0, -1);
            }
        }

        let started_at = std::time::Instant::now();
        let full_ms = if expand { BRANCHES_SEARCH_OPEN_MS } else { BRANCHES_SEARCH_CLOSE_MS };
        let animated = self.search_field.settings().is_gtk_enable_animations();
        let duration_ms = if animated { full_ms * (target_p - start_p).abs() } else { 0.0 };
        let gen_ref = self.search_anim_gen.clone();
        let prog_ref = self.search_anim_progress.clone();

        self.search_field.add_tick_callback(move |field, _| {
            if gen_ref.get() != next_gen {
                return glib::ControlFlow::Break;
            }
            let raw_t = if duration_ms <= 1.0 {
                1.0
            } else {
                (started_at.elapsed().as_secs_f64() * 1000.0 / duration_ms).clamp(0.0, 1.0)
            };
            let eased = 1.0 - (1.0 - raw_t).powi(3);
            let p = if raw_t >= 1.0 { target_p } else { start_p + (target_p - start_p) * eased };
            prog_ref.set(p);
            field.set_progress(p, expand);
            if raw_t >= 1.0 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }

    fn expand_search(&self) {
        if self.search_entry.text().is_empty() {
            let cfg = malus_de_common::config::BranchesConfig::load();
            let pane = self.active_pane();
            match cfg.search_scope.trim() {
                malus_de_common::config::BranchesConfig::SEARCH_SCOPE_COMPUTER => {
                    pane.set_search_computer_scope(true);
                }
                malus_de_common::config::BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER => {
                    pane.set_search_computer_scope(false);
                    pane.set_search_recursive(false);
                }
                _ => {
                    // SEARCH_SCOPE_PREVIOUS: conserva el último ámbito activo del panel
                }
            }
            self.syncing_ui.set(true);
            self.criteria_computer_btn
                .set_active(pane.search_computer_scope());
            self.criteria_recursive_btn
                .set_active(pane.search_recursive());
            self.syncing_ui.set(false);
        }
        self.animate_search_width(true);
    }

    fn collapse_search(&self, clear_query: bool) {
        self.animate_search_width(false);
        if clear_query && !self.search_entry.text().is_empty() {
            self.search_entry.set_text("");
        }
    }

    pub fn publish_menu_state(&self, force: bool) {
        self.sync_toolbar_contextual_sensitivity();
        self.refresh_view_options_window();
        if !force && !self.window.is_active() {
            return;
        }
        let pane = self.active_pane();
        let (sort_by, _) = pane.sort_settings();
        let snapshot = malus_de_common::ipc::IpcMessage::BranchesMenuStateChanged {
            view_mode: pane.view_mode(),
            sort_by: sort_by.as_str().to_string(),
            use_groups: pane.use_groups(),
            sidebar_visible: self.show_sidebar.get(),
            path_bar_visible: self.show_path_bar.get(),
            status_bar_visible: self.show_status_bar.get(),
            tab_bar_visible: self.tab_bar_box.is_visible(),
            toolbar_visible: self.header_slot.is_visible(),
            can_go_back: pane.can_go_back(),
            can_go_forward: pane.can_go_forward(),
            has_selection: !pane.get_selected_items().is_empty(),
            has_clipboard: crate::operations::has_clipboard_files(),
            can_undo: self.job_ui.can_undo(),
            tab_count: self.tabs.borrow().len(),
            is_fullscreen: self.window.is_fullscreen(),
            view_options_visible: self.is_view_options_open(),
            jobs_active: crate::progress_window::has_jobs(),
        };
        let serialized = serde_json::to_string(&snapshot).ok();
        let should_send = LAST_BRANCHES_MENU_STATE_JSON.with(|cell| {
            let mut prev = cell.borrow_mut();
            if !force && prev.as_deref() == serialized.as_deref() {
                false
            } else {
                *prev = serialized;
                true
            }
        });
        if should_send {
            std::thread::spawn(move || {
                let _ = malus_de_common::ipc::send_ipc_message(&snapshot);
            });
        }
        self.publish_graft_activity_if_changed(&pane);
    }

    fn publish_graft_activity_if_changed(&self, pane: &FolderPane) {
        let dir = pane.current_path();
        if !dir.is_dir() {
            return;
        }
        let view_mode = pane.view_mode();
        let portable = malus_de_common::graft::to_portable_path(&dir);
        let dedup_key = format!("{portable}|{view_mode}");
        let changed = LAST_BRANCHES_GRAFT_KEY.with(|cell| {
            let mut prev = cell.borrow_mut();
            if prev.as_deref() == Some(dedup_key.as_str()) {
                false
            } else {
                *prev = Some(dedup_key);
                true
            }
        });
        if !changed {
            return;
        }
        let title = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&portable)
            .to_string();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let activity = malus_de_common::graft::GraftActivity {
            activity_type: "malus.branches.folder".to_string(),
            app_id: "dev.malus.Branches".to_string(),
            title,
            target: malus_de_common::graft::GraftTarget::File {
                path: portable,
                size: 0,
                mtime: 0,
                is_dir: true,
            },
            state: serde_json::json!({ "view_mode": view_mode }),
            updated_at: now,
        };
        if let Ok(json) = serde_json::to_string(&activity) {
            std::thread::spawn(move || {
                if let Ok(conn) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
                    let _ = conn.call_sync(
                        Some("org.malus_de.Link"),
                        "/org/malus_de/Link",
                        "org.malus_de.Link",
                        "PublishGraftActivity",
                        Some(&("dev.malus.Branches", json).to_variant()),
                        Some(glib::VariantTy::new("(bs)").unwrap()),
                        gio::DBusCallFlags::NO_AUTO_START,
                        1500,
                        gio::Cancellable::NONE,
                    );
                }
            });
        }
    }

    /// Ejecuta una acción recibida desde la barra de menús global de Malus DE
    /// directamente sobre esta ventana activa de Branches.
    pub fn execute_menu_action(&self, action: &str, arg: Option<&str>) {
        match action {
            "sync_state" => {
                self.publish_menu_state(true);
                return;
            }
            // ---- Archivo ----
            "new_folder" => {
                self.active_pane().create_new_folder_and_rename();
            }
            "new_smart_folder" => {
                self.open_smart_folder_search();
            }
            "new_tab" => {
                self.open_new_tab_matching_active();
            }
            "open_selected" => {
                self.active_pane().open_selected();
            }
            "close_tab" => {
                if self.tabs.borrow().len() > 1 {
                    self.close_active_tab();
                } else {
                    self.window.close();
                    return;
                }
            }
            "get_info" => {
                self.open_get_info(None);
            }
            "rename" => {
                if self.active_pane().get_selected_items().len() >= 2 {
                    self.open_batch_rename_dialog();
                } else {
                    self.active_pane().rename_selected();
                }
            }
            "compress" => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.compress_paths(paths, ArchiveFormat::Zip);
                }
            }
            "duplicate" => {
                self.duplicate_selected();
            }
            "make_alias" => {
                let paths = self.selected_paths();
                if !paths.is_empty() {
                    self.make_alias_for_paths(paths);
                }
            }
            "quick_look" => {
                self.toggle_quick_look();
            }
            "share" => {
                self.share_via_malus_link();
            }
            "move_to_trash" => {
                self.trash_selected();
            }
            "empty_trash" => {
                self.confirm_empty_trash();
            }
            "toggle_tag" => {
                if let Some(tag_id) = arg {
                    let paths = self.selected_paths();
                    if !paths.is_empty() {
                        self.active_pane().toggle_tag_on_paths(tag_id, &paths);
                    }
                }
            }
            // ---- Edición ----
            "undo" => {
                self.job_ui.undo_last();
            }
            "redo" => {
                self.job_ui.redo_last();
            }
            "cut" => {
                self.cut_selected();
            }
            "copy" => {
                self.copy_selected();
            }
            "paste" => {
                self.paste_into_active_pane();
            }
            "select_all" => {
                self.active_pane().select_all();
            }
            "find" => {
                self.open_search_focus();
            }
            // ---- Visualización ----
            "set_view_mode" => {
                if let Some(mode) = arg {
                    self.active_pane().set_view_mode(mode);
                    self.sync_active_tab_ui();
                }
            }
            "toggle_use_groups" => {
                let pane = self.active_pane();
                pane.set_use_groups(!pane.use_groups());
                self.sync_active_tab_ui();
            }
            "group_by" => {
                if let Some(val) = arg {
                    self.group_by_action.activate(Some(&val.to_variant()));
                }
            }
            "sort_by" => {
                if let Some(val) = arg {
                    self.sort_by_action.activate(Some(&val.to_variant()));
                }
            }
            "clean_up" => {
                self.active_pane().align_icon_grid();
            }
            "clean_up_by" => {
                if let Some(val) = arg {
                    self.sort_by_action.activate(Some(&val.to_variant()));
                }
                self.active_pane().align_icon_grid();
            }
            "toggle_tab_bar" => {
                let next = !self.tab_bar_box.is_visible();
                self.force_show_tab_bar.set(next);
                self.refresh_tab_bar_visibility();
                let mut cfg = malus_de_common::config::BranchesConfig::load();
                cfg.show_tab_bar = next;
                let _ = cfg.save();
            }
            "toggle_sidebar" => {
                let next = !self.show_sidebar.get();
                self.set_sidebar_visible(next);
                let mut cfg = malus_de_common::config::BranchesConfig::load();
                cfg.show_sidebar = next;
                let _ = cfg.save();
            }
            "toggle_toolbar" => {
                let next = !self.header_slot.is_visible();
                if !next && self.toolbar_customizer.is_open() {
                    self.close_customize_toolbar();
                }
                self.header_slot.set_visible(next);
                let mut cfg = malus_de_common::config::BranchesConfig::load();
                cfg.show_toolbar = next;
                let _ = cfg.save();
            }
            "customize_toolbar" => {
                self.open_customize_toolbar();
            }
            "toggle_path_bar" => {
                let next = !self.show_path_bar.get();
                self.show_path_bar.set(next);
                self.sync_path_bar_for_active_pane();
                let mut cfg = malus_de_common::config::BranchesConfig::load();
                cfg.show_path_bar = next;
                let _ = cfg.save();
            }
            "toggle_status_bar" => {
                let next = !self.show_status_bar.get();
                self.show_status_bar.set(next);
                self.status_bar.widget().set_visible(next);
                self.status_bar.widget().queue_resize();
                let mut cfg = malus_de_common::config::BranchesConfig::load();
                cfg.show_status_bar = next;
                let _ = cfg.save();
            }
            "toggle_terminal" => {
                self.toggle_terminal_drawer();
            }
            "toggle_split_view" => {
                self.toggle_split_view();
            }
            "show_view_options" => {
                self.toggle_view_options_window();
            }
            "toggle_fullscreen" => {
                if self.window.is_fullscreen() {
                    self.window.unfullscreen();
                } else {
                    self.window.fullscreen();
                }
            }
            // ---- Ir ----
            "go_back" => {
                self.active_pane().go_back();
            }
            "go_forward" => {
                self.active_pane().go_forward();
            }
            "go_enclosing" => {
                self.active_pane().go_up();
            }
            "go_recents" => {
                self.show_recents();
            }
            "go_applications" => {
                self.show_applications();
            }
            "go_path" => {
                if let Some(path) = arg {
                    self.active_pane().navigate_to(PathBuf::from(path));
                }
            }
            "go_to_folder" => {
                self.open_go_to_folder_dialog();
            }
            "connect_server" => {
                self.open_connect_server();
            }
            // ---- Ventana ----
            "zoom" => {
                if self.window.is_maximized() {
                    self.window.unmaximize();
                } else {
                    self.window.maximize();
                }
            }
            "prev_tab" => {
                self.cycle_tab(-1);
            }
            "next_tab" => {
                self.cycle_tab(1);
            }
            "show_original" => {
                if let Some(item) = self.active_pane().get_selected_item() {
                    self.show_original_for_path(&item.path);
                }
            }
            "merge_all_windows" => {
                self.merge_all_open_windows();
            }
            "go_malus_link" | "go_airdrop" => {
                self.show_malus_link();
            }
            _ => {}
        }
        self.publish_menu_state(true);
    }

    pub fn show_all_tags(&self) {
        self.active_pane().show_all_tags();
        self.sync_active_tab_ui();
        self.publish_menu_state(false);
    }

    pub fn show_malus_link(&self) {
        self.active_pane().show_malus_link();
        self.sync_active_tab_ui();
        self.publish_menu_state(false);
    }

    pub fn toggle_terminal_drawer(&self) {
        let cwd = self.active_pane().current_path();
        self.terminal_drawer.toggle(&cwd);
    }

    fn show_title_hierarchy_popover(&self, anchor: &GtkBox) {
        let pane = self.active_pane();
        if pane.is_recents()
            || pane.is_applications()
            || pane.is_all_tags()
            || pane.is_malus_link()
        {
            return;
        }
        let current = pane.current_path();
        let mut chain: Vec<PathBuf> = current.ancestors().map(|p| p.to_path_buf()).collect();
        if chain.is_empty() {
            return;
        }
        let pop = Popover::builder()
            .autohide(true)
            .css_classes(["malus-popover-menu"])
            .build();
        pop.set_parent(anchor);
        pop.connect_closed(|p| p.unparent());

        let menu_box = GtkBox::new(Orientation::Vertical, 2);
        let home = std::env::var("HOME").ok().map(PathBuf::from);
        for ancestor in chain.drain(..) {
            let label_txt = if ancestor == std::path::Path::new("/") {
                malus_de_common::i18n::t("branches.app.root_disk_name").to_string()
            } else if home.as_ref() == Some(&ancestor) {
                malus_de_common::i18n::t("branches.sidebar.home").to_string()
            } else {
                ancestor
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "/".to_string())
            };
            let icon_name = if ancestor == std::path::Path::new("/") {
                "drive-harddisk-symbolic"
            } else if home.as_ref() == Some(&ancestor) {
                "user-home-symbolic"
            } else {
                "folder-symbolic"
            };
            let row = GtkBox::new(Orientation::Horizontal, 8);
            let ic = Image::from_icon_name(icon_name);
            ic.set_pixel_size(14);
            let lbl = Label::builder()
                .label(&label_txt)
                .halign(Align::Start)
                .hexpand(true)
                .build();
            row.append(&ic);
            row.append(&lbl);
            let btn = Button::builder().has_frame(false).child(&row).build();
            let bw_c = self.clone_ref();
            let p_c = pop.downgrade();
            btn.connect_clicked(move |_| {
                if let Some(p) = p_c.upgrade() {
                    p.popdown();
                }
                bw_c.active_pane().navigate_to(ancestor.clone());
            });
            menu_box.append(&btn);
        }
        malus_de_ui::popover::set_content(&pop, &menu_box);
        pop.popup();
    }

    fn open_save_smart_folder_dialog(&self) {
        let pane = self.active_pane();
        let query = pane.search_query();
        let kind_filter = pane.kind_filter();
        let recursive = pane.search_recursive();
        let computer_scope = pane.search_computer_scope();
        let root_path = pane.current_path();
        let default_name = if !query.trim().is_empty() {
            query.trim().to_string()
        } else {
            malus_de_common::i18n::t("branches.finder_extra.smart_folder_default_name").to_string()
        };

        let dlg = gtk4::Window::builder()
            .title(malus_de_common::i18n::t(
                "branches.finder_extra.smart_folder_dialog_title",
            ))
            .transient_for(&self.window)
            .modal(true)
            .resizable(false)
            .default_width(340)
            .build();

        let vbox = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(18)
            .margin_end(18)
            .build();
        let name_row = GtkBox::new(Orientation::Horizontal, 8);
        name_row.append(
            &Label::builder()
                .label(malus_de_common::i18n::t(
                    "branches.finder_extra.smart_folder_name_label",
                ))
                .build(),
        );
        let entry = gtk4::Entry::builder()
            .text(&default_name)
            .hexpand(true)
            .build();
        name_row.append(&entry);
        vbox.append(&name_row);

        let pin_cb = gtk4::CheckButton::builder()
            .label(malus_de_common::i18n::t(
                "branches.finder_extra.smart_folder_add_sidebar",
            ))
            .active(true)
            .build();
        vbox.append(&pin_cb);

        let btn_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::End)
            .build();
        let cancel_btn = Button::builder()
            .label(if malus_de_common::is_spanish_locale() {
                "Cancelar"
            } else {
                "Cancel"
            })
            .build();
        let save_btn = Button::builder()
            .label(malus_de_common::i18n::t(
                "branches.finder_extra.smart_folder_save_btn",
            ))
            .css_classes(["suggested-action"])
            .build();
        btn_row.append(&cancel_btn);
        btn_row.append(&save_btn);
        vbox.append(&btn_row);
        dlg.set_child(Some(&vbox));

        {
            let d = dlg.clone();
            cancel_btn.connect_clicked(move |_| d.close());
        }
        {
            let d = dlg.clone();
            let entry_c = entry.clone();
            let pin_c = pin_cb.clone();
            let scope_str = if computer_scope {
                malus_de_common::config::BranchesConfig::SEARCH_SCOPE_COMPUTER.to_string()
            } else {
                malus_de_common::config::BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER.to_string()
            };
            save_btn.connect_clicked(move |_| {
                let name = entry_c.text().trim().to_string();
                if name.is_empty() {
                    return;
                }
                if let Ok(conn) = crate::db::open_db() {
                    let _ = crate::db::save_smart_folder(
                        &conn,
                        &name,
                        &query,
                        kind_filter.as_deref(),
                        &scope_str,
                        recursive,
                        &root_path,
                        pin_c.is_active(),
                    );
                }
                crate::sidebar::refresh_all_sidebars();
                d.close();
            });
        }
        dlg.present();
        entry.grab_focus();
    }

    fn open_saved_smart_folder(&self, id: i64) {
        let Some(sf) = crate::db::open_db()
            .ok()
            .and_then(|conn| crate::db::get_smart_folder(&conn, id))
        else {
            return;
        };
        let pane = self.active_pane();
        if sf.root_path.is_dir() && pane.current_path() != sf.root_path {
            pane.navigate_to(sf.root_path.clone());
        }
        let computer =
            sf.scope == malus_de_common::config::BranchesConfig::SEARCH_SCOPE_COMPUTER;
        pane.set_search_computer_scope(computer);
        pane.set_search_recursive(sf.recursive || computer);
        pane.set_kind_filter(sf.kind_filter.clone());
        self.search_criteria_bar.set_visible(true);
        self.expand_search();
        self.search_entry.set_text(&sf.query);
        pane.set_search_query(sf.query);
        self.sync_active_tab_ui();
    }

    fn show_original_for_path(&self, path: &std::path::Path) {
        match crate::operations::resolve_original_target(path) {
            Ok(target) => {
                if let Some(parent) = target.parent().map(std::path::Path::to_path_buf) {
                    let fname = target
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned());
                    let pane = self.active_pane();
                    if let Some(ref name) = fname {
                        pane.queue_select_name_active(name);
                    }
                    pane.navigate_to(parent);
                }
            }
            Err(detail) => {
                show_branches_alert_modal(
                    Some(self.window.upcast_ref()),
                    malus_de_common::i18n::t("branches.finder_extra.show_original_broken_title"),
                    &detail,
                    false,
                );
            }
        }
    }

    fn create_pdf_from_paths(&self, paths: Vec<PathBuf>) {
        let bw = self.clone_ref();
        match crate::operations::create_pdf_from_images(&paths) {
            Ok(pdf_path) => {
                if let Some(fname) = pdf_path.file_name() {
                    bw.active_pane()
                        .queue_select_name_active(&fname.to_string_lossy());
                }
                bw.reload_all_panes();
            }
            Err(err) => {
                show_branches_alert_modal(
                    Some(self.window.upcast_ref()),
                    malus_de_common::i18n::t("branches.finder_extra.quick_action_create_pdf"),
                    &err,
                    false,
                );
            }
        }
    }

    fn open_convert_images_dialog(&self, paths: Vec<PathBuf>) {
        let dlg = gtk4::Window::builder()
            .title(malus_de_common::i18n::t(
                "branches.finder_extra.convert_dialog_title",
            ))
            .transient_for(&self.window)
            .modal(true)
            .resizable(false)
            .default_width(340)
            .build();

        let vbox = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_top(16)
            .margin_bottom(16)
            .margin_start(18)
            .margin_end(18)
            .build();

        let fmt_row = GtkBox::new(Orientation::Horizontal, 10);
        fmt_row.append(
            &Label::builder()
                .label(malus_de_common::i18n::t(
                    "branches.finder_extra.convert_format_label",
                ))
                .width_request(110)
                .xalign(0.0)
                .build(),
        );
        let fmt_dd = gtk4::DropDown::from_strings(&["PNG", "JPEG", "BMP"]);
        malus_de_ui::dropdown::style(&fmt_dd);
        fmt_dd.set_hexpand(true);
        fmt_row.append(&fmt_dd);
        vbox.append(&fmt_row);

        let size_row = GtkBox::new(Orientation::Horizontal, 10);
        size_row.append(
            &Label::builder()
                .label(malus_de_common::i18n::t(
                    "branches.finder_extra.convert_size_label",
                ))
                .width_request(110)
                .xalign(0.0)
                .build(),
        );
        let size_dd = gtk4::DropDown::from_strings(&[
            malus_de_common::i18n::t("branches.finder_extra.convert_size_actual"),
            malus_de_common::i18n::t("branches.finder_extra.convert_size_large"),
            malus_de_common::i18n::t("branches.finder_extra.convert_size_medium"),
            malus_de_common::i18n::t("branches.finder_extra.convert_size_small"),
        ]);
        malus_de_ui::dropdown::style(&size_dd);
        size_dd.set_hexpand(true);
        size_row.append(&size_dd);
        vbox.append(&size_row);

        let btn_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(8)
            .halign(Align::End)
            .build();
        let cancel_btn = Button::builder()
            .label(if malus_de_common::is_spanish_locale() {
                "Cancelar"
            } else {
                "Cancel"
            })
            .build();
        let conv_btn = Button::builder()
            .label(malus_de_common::i18n::t(
                "branches.finder_extra.convert_btn",
            ))
            .css_classes(["suggested-action"])
            .build();
        btn_row.append(&cancel_btn);
        btn_row.append(&conv_btn);
        vbox.append(&btn_row);
        dlg.set_child(Some(&vbox));

        {
            let d = dlg.clone();
            cancel_btn.connect_clicked(move |_| d.close());
        }
        {
            let d = dlg.clone();
            let bw = self.clone_ref();
            conv_btn.connect_clicked(move |_| {
                let fmt = match fmt_dd.selected() {
                    1 => "jpeg",
                    2 => "bmp",
                    _ => "png",
                };
                let max_dim = match size_dd.selected() {
                    1 => Some(1280),
                    2 => Some(640),
                    3 => Some(320),
                    _ => None,
                };
                let mut last_created: Option<PathBuf> = None;
                for p in &paths {
                    if let Ok(out) = crate::operations::convert_image_file(p, fmt, max_dim) {
                        last_created = Some(out);
                    }
                }
                if let Some(created) = last_created {
                    if let Some(fname) = created.file_name() {
                        bw.active_pane()
                            .queue_select_name_active(&fname.to_string_lossy());
                    }
                }
                bw.reload_all_panes();
                d.close();
            });
        }
        dlg.present();
    }

    fn merge_all_open_windows(&self) {
        let others: Vec<Rc<BranchesWindow>> = OPEN_BRANCHES_WINDOWS.with(|cell| {
            let mut list = cell.borrow_mut();
            list.retain(|w| w.strong_count() > 0);
            list.iter()
                .filter_map(Weak::upgrade)
                .filter(|w| w.window != self.window)
                .collect()
        });
        if others.is_empty() {
            return;
        }
        for other in others {
            let paths: Vec<PathBuf> = other
                .tabs
                .borrow()
                .iter()
                .map(|t| t.primary_pane.current_path())
                .collect();
            for p in paths {
                self.open_new_tab(Some(p));
            }
            other.window.close();
        }
        self.window.present();
    }

    fn clone_ref(&self) -> Rc<Self> {
        Rc::new(Self {
            window: self.window.clone(),
            root_overlay: self.root_overlay.clone(),
            right_pane: self.right_pane.clone(),
            sidebar_revealer: self.sidebar_revealer.clone(),
            toolbar_traffic_revealer: self.toolbar_traffic_revealer.clone(),
            header_slot: self.header_slot.clone(),
            header_toolbar: self.header_toolbar.clone(),
            header_handle: self.header_handle.clone(),
            toolbar_items_box: self.toolbar_items_box.clone(),
            toolbar_drop_indicator: self.toolbar_drop_indicator.clone(),
            toolbar_slot_widgets: self.toolbar_slot_widgets.clone(),
            toolbar_pool: self.toolbar_pool.clone(),
            toolbar_items: self.toolbar_items.clone(),
            toolbar_display_mode: self.toolbar_display_mode.clone(),
            toolbar_customizer: self.toolbar_customizer.clone(),
            sidebar: self.sidebar.clone(),
            path_bar: self.path_bar.clone(),
            status_bar: self.status_bar.clone(),
            terminal_drawer: self.terminal_drawer.clone(),
            show_sidebar: self.show_sidebar.clone(),
            force_show_tab_bar: self.force_show_tab_bar.clone(),
            show_path_bar: self.show_path_bar.clone(),
            show_status_bar: self.show_status_bar.clone(),
            current_top_inset: self.current_top_inset.clone(),
            current_bottom_inset: self.current_bottom_inset.clone(),
            tabs: self.tabs.clone(),
            active_tab_id: self.active_tab_id.clone(),
            next_tab_id: self.next_tab_id.clone(),
            win_weak_holder: self.win_weak_holder.clone(),
            tab_bar_box: self.tab_bar_box.clone(),
            tabs_strip: self.tabs_strip.clone(),
            trash_banner_box: self.trash_banner_box.clone(),
            search_criteria_bar: self.search_criteria_bar.clone(),
            criteria_kind_btns: self.criteria_kind_btns.clone(),
            criteria_computer_btn: self.criteria_computer_btn.clone(),
            criteria_recursive_btn: self.criteria_recursive_btn.clone(),
            last_sync_desktop_docs: self.last_sync_desktop_docs.clone(),
            last_remove_trash_30_days: self.last_remove_trash_30_days.clone(),
            last_search_scope: self.last_search_scope.clone(),
            view_options_window: self.view_options_window.clone(),
            tab_stack: self.tab_stack.clone(),
            split_btn: self.split_btn.clone(),
            back_btn: self.back_btn.clone(),
            forward_btn: self.forward_btn.clone(),
            title_label: self.title_label.clone(),
            view_mode_icon: self.view_mode_icon.clone(),
            view_mode_inline_label: self.view_mode_inline_label.clone(),
            view_mode_segments: self.view_mode_segments.clone(),
            quick_look: self.quick_look.clone(),
            job_ui: self.job_ui.clone(),
            group_by_action: self.group_by_action.clone(),
            sort_by_action: self.sort_by_action.clone(),
            sort_order_action: self.sort_order_action.clone(),
            search_recursive_action: self.search_recursive_action.clone(),
            search_field: self.search_field.clone(),
            search_entry: self.search_entry.clone(),
            search_toggle_btn: self.search_toggle_btn.clone(),
            search_expanded: self.search_expanded.clone(),
            search_anim_progress: self.search_anim_progress.clone(),
            search_anim_gen: self.search_anim_gen.clone(),
            syncing_ui: self.syncing_ui.clone(),
            _config_monitor: self._config_monitor.clone(),
        })
    }
}

pub fn share_paths_via_malus_link(
    parent: Option<&gtk4::Window>,
    app: Option<&gtk4::Application>,
    paths: Vec<PathBuf>,
) {
    let es = malus_de_common::is_spanish_locale();
    let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<(String, String, u32)>, String>>();
    std::thread::spawn(move || {
        let res = (|| -> Result<Vec<(String, String, u32)>, String> {
            let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
                .map_err(|e| e.to_string())?;
            let reply = conn
                .call_sync(
                    Some("org.malus_de.Link"),
                    "/org/malus_de/Link",
                    "org.malus_de.Link",
                    "GetConnectedDevices",
                    None,
                    Some(glib::VariantTy::new("(a(ssu))").expect("valid variant")),
                    gio::DBusCallFlags::NONE,
                    1500,
                    gio::Cancellable::NONE,
                )
                .map_err(|e| e.to_string())?;
            let (devices,) = reply
                .get::<(Vec<(String, String, u32)>,)>()
                .ok_or_else(|| "Respuesta inválida de PollenDrop".to_string())?;
            Ok(devices)
        })();
        let _ = tx.send(res);
    });

    let parent_opt = parent.cloned();
    let app_opt = app.cloned();
    glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
        match rx.try_recv() {
            Ok(Ok(devices)) => {
                let mut builder = gtk4::Window::builder()
                    .modal(true)
                    .resizable(false)
                    .title(malus_de_common::i18n::t("branches.dialogs.malus_link_title"))
                    .default_width(360);
                if let Some(ref p) = parent_opt {
                    builder = builder.transient_for(p).destroy_with_parent(true);
                }
                if let Some(ref a) = app_opt {
                    builder = builder.application(a);
                }
                let dialog = builder.build();
                let vbox = GtkBox::new(Orientation::Vertical, 8);
                vbox.set_margin_top(14);
                vbox.set_margin_bottom(14);
                vbox.set_margin_start(16);
                vbox.set_margin_end(16);
                let hdr = Label::builder()
                    .label(malus_de_common::i18n::t("branches.dialogs.malus_link_header"))
                    .halign(Align::Start)
                    .css_classes(["heading"])
                    .build();
                vbox.append(&hdr);

                let wire_share_btn =
                    |btn: &Button, target_id: String, d_ref: gtk4::Window, p_list: Vec<PathBuf>| {
                        btn.connect_clicked(move |_| {
                            d_ref.close();
                            let id = target_id.clone();
                            let send_paths = p_list.clone();
                            std::thread::spawn(move || {
                                if let Ok(conn) = gio::bus_get_sync(
                                    gio::BusType::Session,
                                    gio::Cancellable::NONE,
                                ) {
                                    for p in send_paths {
                                        let args = (id.clone(), p.to_string_lossy().into_owned())
                                            .to_variant();
                                        let _ = conn.call_sync(
                                            Some("org.malus_de.Link"),
                                            "/org/malus_de/Link",
                                            "org.malus_de.Link",
                                            "ShareFile",
                                            Some(&args),
                                            None,
                                            gio::DBusCallFlags::NONE,
                                            5000,
                                            gio::Cancellable::NONE,
                                        );
                                    }
                                }
                            });
                        });
                    };

                for (dev_id, dev_name, battery) in &devices {
                    let label = if *battery == 0 {
                        format!("📡 {}", dev_name)
                    } else {
                        format!("{} ({}%)", dev_name, battery)
                    };
                    let btn = Button::builder().label(&label).halign(Align::Fill).build();
                    wire_share_btn(&btn, dev_id.clone(), dialog.clone(), paths.clone());
                    vbox.append(&btn);
                }

                let auto_btn = Button::builder()
                    .label(malus_de_common::i18n::t("branches.dialogs.malus_link_auto_btn"))
                    .halign(Align::Fill)
                    .build();
                wire_share_btn(&auto_btn, "auto".to_string(), dialog.clone(), paths.clone());
                vbox.append(&auto_btn);

                if devices.is_empty() {
                    let hint = Label::builder()
                        .label(malus_de_common::i18n::t("branches.dialogs.malus_link_hint"))
                        .wrap(true)
                        .halign(Align::Start)
                        .css_classes(["dim-label"])
                        .build();
                    vbox.append(&hint);
                }

                dialog.set_child(Some(&vbox));
                dialog.present();
                glib::ControlFlow::Break
            }
            Ok(Err(err)) => {
                let mut alert = gtk4::AlertDialog::builder().message(if es {
                    format!("PollenDrop no está disponible: {}", err)
                } else {
                    format!("PollenDrop is unavailable: {}", err)
                });
                let _ = &mut alert;
                alert.build().show(parent_opt.as_ref());
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn search_button_fills_a_37_px_pill() {
        assert_eq!(malus_de_ui::glass::SEARCH_FIELD_HEIGHT, 37);

        let css = include_str!("styles/branches.css");
        let btn_block = css
            .split("button.branches-search-btn {")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("Debe existir button.branches-search-btn");
        // 29px de botón + 4px de margen interior de la cápsula por lado = 37px (como Finder)
        assert!(btn_block.contains("min-height: 29px;"));
        assert!(btn_block.contains("border: none;"));
    }
}

use gtk4::gdk;
use gtk4::prelude::*;
use gtk4::{
    Align, Application, Box as GtkBox, Button, CenterBox, DragSource, DrawingArea, DropTarget,
    Entry, EventControllerFocus, EventControllerKey, EventControllerMotion, GestureClick, Image,
    Label, ListBox, ListBoxRow, Orientation, PolicyType, Popover, ScrolledWindow, SelectionMode,
    Separator, Stack, StackTransitionType, Window, WindowHandle,
};
use malus_de_common::config::BranchesConfig;
use malus_de_common::i18n::t;
use malus_de_ui::switch::MacSwitch;
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const SETTINGS_WINDOW_WIDTH: i32 = 382;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Tags,
    Sidebar,
    Advanced,
}

impl SettingsTab {
    const ALL: [Self; 4] = [Self::General, Self::Tags, Self::Sidebar, Self::Advanced];

    fn stack_name(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Tags => "tags",
            Self::Sidebar => "sidebar",
            Self::Advanced => "advanced",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::General => t("branches.settings.tab_general"),
            Self::Tags => t("branches.settings.tab_tags"),
            Self::Sidebar => t("branches.settings.tab_sidebar"),
            Self::Advanced => t("branches.settings.tab_advanced"),
        }
    }
}

thread_local! {
    static ACTIVE_SETTINGS_WINDOW: RefCell<Option<glib::WeakRef<Window>>> =
        const { RefCell::new(None) };
}

/// Resuelve el directorio de inicio y las carpetas XDG del usuario para el selector de nuevas ventanas.
pub fn resolve_xdg_user_dir(home: &Path, xdg_key: &str, es_fallback: &str, en_fallback: &str) -> PathBuf {
    let xdg_cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    for candidate in [xdg_cfg.join("user-dirs.dirs"), home.join(".config/user-dirs.dirs")] {
        if let Ok(content) = std::fs::read_to_string(&candidate) {
            for line in content.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix(xdg_key) {
                    if let Some(val) = rest.strip_prefix('=') {
                        let cleaned = val.trim().trim_matches('"');
                        let path = if let Some(rel) = cleaned.strip_prefix("$HOME/") {
                            home.join(rel)
                        } else if cleaned == "$HOME" {
                            home.to_path_buf()
                        } else {
                            PathBuf::from(cleaned)
                        };
                        if path.exists() {
                            return path;
                        }
                    }
                }
            }
        }
    }
    let es_path = home.join(es_fallback);
    if es_path.exists() {
        return es_path;
    }
    let en_path = home.join(en_fallback);
    if en_path.exists() {
        return en_path;
    }
    es_path
}

/// Resuelve la ubicación configurada en `BranchesConfig::new_window_target` a un objetivo navegable.
/// Devuelve `None` cuando el objetivo es `"recents"` (vista virtual Recientes).
pub fn resolve_new_window_startup_path(target: &str, home: &Path) -> Option<PathBuf> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_RECENTS)
        || trimmed.eq_ignore_ascii_case("recents://")
    {
        return None;
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DESKTOP) {
        return Some(resolve_xdg_user_dir(
            home,
            "XDG_DESKTOP_DIR",
            "Escritorio",
            "Desktop",
        ));
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DOCUMENTS) {
        return Some(resolve_xdg_user_dir(
            home,
            "XDG_DOCUMENTS_DIR",
            "Documentos",
            "Documents",
        ));
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DOWNLOADS) {
        return Some(resolve_xdg_user_dir(
            home,
            "XDG_DOWNLOAD_DIR",
            "Descargas",
            "Downloads",
        ));
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_HOME) {
        return Some(home.to_path_buf());
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_COMPUTER) {
        return Some(PathBuf::from("/"));
    }
    let custom = PathBuf::from(trimmed);
    if custom.is_dir() {
        Some(custom)
    } else {
        Some(home.to_path_buf())
    }
}

fn target_display_info(target: &str, home: &Path) -> (String, &'static str) {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_RECENTS)
        || trimmed.eq_ignore_ascii_case("recents://")
    {
        return (
            t("branches.settings.target_recents").to_string(),
            "document-open-recent-symbolic",
        );
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_COMPUTER) || trimmed == "/" {
        return (
            t("branches.settings.target_computer").to_string(),
            "computer-symbolic",
        );
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_HOME)
        || Path::new(trimmed) == home
    {
        let home_name = home
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(t("branches.sidebar.home"))
            .to_string();
        return (home_name, "user-home-symbolic");
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DESKTOP) {
        return (
            t("branches.settings.target_desktop").to_string(),
            "user-desktop-symbolic",
        );
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DOCUMENTS) {
        return (
            t("branches.settings.target_documents").to_string(),
            "folder-documents-symbolic",
        );
    }
    if trimmed.eq_ignore_ascii_case(BranchesConfig::TARGET_DOWNLOADS) {
        return (
            t("branches.settings.target_downloads").to_string(),
            "folder-download-symbolic",
        );
    }
    let name = Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string();
    (name, "folder-symbolic")
}

/// Dibuja un engranaje vectorial limpio estilo SF Symbols (trazo fino).
fn draw_outline_gear(
    cr: &gtk4::cairo::Context,
    cx: f64,
    cy: f64,
    outer_r: f64,
    inner_r: f64,
    hole_r: f64,
    teeth: usize,
    phase: f64,
    line_width: f64,
) {
    let step = TAU / (teeth as f64);
    let half_tooth = step * 0.21;
    let half_valley = step * 0.29;
    cr.new_sub_path();
    for i in 0..teeth {
        let base = phase + (i as f64) * step;
        let a0 = base - half_valley;
        let a1 = base - half_tooth;
        let a2 = base + half_tooth;
        let a3 = base + half_valley;
        if i == 0 {
            cr.move_to(cx + inner_r * a0.cos(), cy + inner_r * a0.sin());
        } else {
            cr.line_to(cx + inner_r * a0.cos(), cy + inner_r * a0.sin());
        }
        cr.line_to(cx + outer_r * a1.cos(), cy + outer_r * a1.sin());
        cr.line_to(cx + outer_r * a2.cos(), cy + outer_r * a2.sin());
        cr.line_to(cx + inner_r * a3.cos(), cy + inner_r * a3.sin());
    }
    cr.close_path();
    cr.set_line_width(line_width);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    let _ = cr.stroke();

    cr.new_sub_path();
    cr.arc(cx, cy, hole_r, 0.0, TAU);
    cr.set_line_width(line_width);
    let _ = cr.stroke();
}

fn draw_settings_tab_icon(tab: SettingsTab, area: &DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
    let color = area.color();
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
    let cx = f64::from(w) * 0.5;
    let cy = f64::from(h) * 0.5;
    cr.set_line_join(gtk4::cairo::LineJoin::Round);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);

    match tab {
        SettingsTab::General => {
            draw_outline_gear(cr, cx, cy, 10.6, 7.8, 3.6, 8, -FRAC_PI_2, 1.55);
        }
        SettingsTab::Tags => {
            // Etiqueta inclinada estilo SF Symbol `tag`
            let _ = cr.save();
            cr.translate(cx, cy);
            cr.rotate(-PI / 4.0);
            let x0 = -9.5;
            let x1 = 4.0;
            let x_tip = 9.5;
            let hh = 5.4;
            let r = 2.0;
            cr.new_sub_path();
            cr.move_to(x0 + r, -hh);
            cr.line_to(x1, -hh);
            cr.line_to(x_tip, 0.0);
            cr.line_to(x1, hh);
            cr.line_to(x0 + r, hh);
            cr.arc(x0 + r, hh - r, r, FRAC_PI_2, PI);
            cr.line_to(x0, -hh + r);
            cr.arc(x0 + r, -hh + r, r, PI, 3.0 * FRAC_PI_2);
            cr.close_path();
            cr.set_line_width(1.55);
            let _ = cr.stroke();

            cr.new_sub_path();
            cr.arc(4.0, 0.0, 1.55, 0.0, TAU);
            cr.set_line_width(1.4);
            let _ = cr.stroke();
            let _ = cr.restore();
        }
        SettingsTab::Sidebar => {
            // Ventana con barra lateral estilo SF Symbol `sidebar.left`
            let bw = 20.0;
            let bh = 15.6;
            let x = cx - bw * 0.5;
            let y = cy - bh * 0.5;
            let r = 3.0;
            cr.new_sub_path();
            cr.arc(x + bw - r, y + r, r, -FRAC_PI_2, 0.0);
            cr.arc(x + bw - r, y + bh - r, r, 0.0, FRAC_PI_2);
            cr.arc(x + r, y + bh - r, r, FRAC_PI_2, PI);
            cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
            cr.close_path();
            cr.set_line_width(1.55);
            let _ = cr.stroke();

            // Separador vertical de la barra lateral
            let div_x = x + 7.2;
            cr.move_to(div_x, y + 0.6);
            cr.line_to(div_x, y + bh - 0.6);
            cr.set_line_width(1.4);
            let _ = cr.stroke();

            // Tres rayitas de elementos en la barra lateral
            cr.set_line_width(1.3);
            for row in 0..3 {
                let ly = y + 4.3 + (row as f64) * 3.5;
                cr.move_to(x + 2.4, ly);
                cr.line_to(x + 4.9, ly);
                let _ = cr.stroke();
            }
        }
        SettingsTab::Advanced => {
            // Dos engranajes enlazados estilo SF Symbol `gearshape.2`
            draw_outline_gear(cr, cx - 3.6, cy - 2.6, 7.6, 5.5, 2.5, 8, -FRAC_PI_2, 1.38);
            draw_outline_gear(cr, cx + 5.6, cy + 4.4, 5.4, 3.9, 1.7, 8, -FRAC_PI_2 + 0.32, 1.28);
        }
    }
}

fn draw_dropdown_chevrons(area: &DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
    let color = area.color();
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
    let cx = f64::from(w) * 0.5;
    let cy = f64::from(h) * 0.5;
    cr.set_line_width(1.55);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_join(gtk4::cairo::LineJoin::Round);

    // Flecha superior
    cr.move_to(cx - 3.2, cy - 1.8);
    cr.line_to(cx, cy - 5.0);
    cr.line_to(cx + 3.2, cy - 1.8);
    let _ = cr.stroke();

    // Flecha inferior
    cr.move_to(cx - 3.2, cy + 1.8);
    cr.line_to(cx, cy + 5.0);
    cr.line_to(cx + 3.2, cy + 1.8);
    let _ = cr.stroke();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacCheckboxMark {
    Checkmark,
    Dash,
}

fn draw_rounded_rect_path(cr: &gtk4::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let rad = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - rad, y + rad, rad, -FRAC_PI_2, 0.0);
    cr.arc(x + w - rad, y + h - rad, rad, 0.0, FRAC_PI_2);
    cr.arc(x + rad, y + h - rad, rad, FRAC_PI_2, PI);
    cr.arc(x + rad, y + rad, rad, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

/// Checkbox vectorial estilo macOS Tahoe (cuadrado redondeado 16×16 sin borde duro,
/// gris suave sin marcar y relleno de color de acento con ✓ o − blanco nítido al marcar).
fn create_mac_checkbox(
    initial_active: bool,
    mark: MacCheckboxMark,
    on_toggle: impl Fn(bool) + 'static,
) -> (Button, Rc<dyn Fn()>) {
    let active = Rc::new(Cell::new(initial_active));
    let btn = Button::builder()
        .has_frame(false)
        .valign(Align::Start)
        .css_classes(["branches-mac-checkbox"])
        .build();
    if initial_active {
        btn.add_css_class("checked");
    }

    let area = DrawingArea::new();
    area.set_content_width(16);
    area.set_content_height(16);
    area.set_halign(Align::Center);
    area.set_valign(Align::Center);
    area.set_can_target(false);

    let active_draw = active.clone();
    area.set_draw_func(move |da, cr, w, h| {
        let wf = f64::from(w);
        let hf = f64::from(h);
        let is_on = active_draw.get();
        let color = da.color();

        draw_rounded_rect_path(cr, 0.5, 0.5, wf - 1.0, hf - 1.0, 4.5);
        if is_on {
            cr.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                1.0,
            );
            let _ = cr.fill();

            cr.set_source_rgba(1.0, 1.0, 1.0, 0.98);
            cr.set_line_cap(gtk4::cairo::LineCap::Round);
            cr.set_line_join(gtk4::cairo::LineJoin::Round);
            match mark {
                MacCheckboxMark::Checkmark => {
                    cr.set_line_width(2.05);
                    cr.move_to(wf * 0.27, hf * 0.53);
                    cr.line_to(wf * 0.44, hf * 0.70);
                    cr.line_to(wf * 0.75, hf * 0.32);
                    let _ = cr.stroke();
                }
                MacCheckboxMark::Dash => {
                    cr.set_line_width(2.2);
                    cr.move_to(wf * 0.28, hf * 0.50);
                    cr.line_to(wf * 0.72, hf * 0.50);
                    let _ = cr.stroke();
                }
            }
        } else {
            // Fondo gris suave sin marcar (idéntico al diseño de macOS)
            cr.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                0.14,
            );
            let _ = cr.fill();
        }
    });
    btn.set_child(Some(&area));

    let toggle_fn: Rc<dyn Fn()> = {
        let active_t = active.clone();
        let btn_t = btn.clone();
        let area_t = area.clone();
        Rc::new(move || {
            let next = !active_t.get();
            active_t.set(next);
            if next {
                btn_t.add_css_class("checked");
            } else {
                btn_t.remove_css_class("checked");
            }
            area_t.queue_draw();
            on_toggle(next);
        })
    };

    {
        let toggle_click = toggle_fn.clone();
        btn.connect_clicked(move |_| {
            toggle_click();
        });
    }

    (btn, toggle_fn)
}

fn make_settings_checkbox_row(
    label_text: &str,
    subtitle: Option<&str>,
    initial_active: bool,
    on_toggle: impl Fn(bool) + 'static,
) -> GtkBox {
    let wrapper = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();

    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .valign(Align::Start)
        .build();

    let (check, toggle_cb) = create_mac_checkbox(initial_active, MacCheckboxMark::Checkmark, on_toggle);

    let lbl = Label::builder()
        .label(label_text)
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .valign(Align::Center)
        .css_classes(["branches-settings-option-label"])
        .build();

    // Permitir hacer clic también en el texto de la opción para alternar el checkbox
    let click = GestureClick::new();
    click.connect_released(move |_, _, _, _| {
        toggle_cb();
    });
    lbl.add_controller(click);

    row.append(&check);
    row.append(&lbl);
    wrapper.append(&row);

    if let Some(desc) = subtitle {
        let desc_lbl = Label::builder()
            .label(desc)
            .xalign(0.0)
            .wrap(true)
            .hexpand(true)
            .margin_start(28)
            .css_classes(["branches-settings-option-desc"])
            .build();
        wrapper.append(&desc_lbl);
    }

    wrapper
}

fn update_branches_config(mutator: impl FnOnce(&mut BranchesConfig)) {
    let mut cfg = BranchesConfig::load();
    mutator(&mut cfg);
    if let Err(err) = cfg.save() {
        tracing::warn!("No se pudo guardar branches.toml: {}", err);
    }
}

pub fn tags_sync_stamp_path() -> PathBuf {
    BranchesConfig::config_path()
        .parent()
        .map(|p| p.join(".branches-tags-sync"))
        .unwrap_or_else(|| PathBuf::from("/tmp/.branches-tags-sync"))
}

fn notify_tags_changed() {
    let path = tags_sync_stamp_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let _ = std::fs::write(path, nanos.to_string());
}

fn build_general_tab(parent_window: &Window) -> GtkBox {
    let cfg = BranchesConfig::load();
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));

    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["branches-settings-page"])
        .build();

    // 1. Mostrar estos elementos en el escritorio:
    let desktop_heading = Label::builder()
        .label(t("branches.settings.desktop_items_heading"))
        .xalign(0.0)
        .css_classes(["branches-settings-section-heading"])
        .build();
    page.append(&desktop_heading);

    let desktop_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(7)
        .margin_top(10)
        .margin_start(16)
        .build();

    desktop_list.append(&make_settings_checkbox_row(
        t("branches.settings.desktop_hard_disks"),
        None,
        cfg.show_hard_disks_on_desktop,
        |active| {
            update_branches_config(|c| c.show_hard_disks_on_desktop = active);
        },
    ));
    desktop_list.append(&make_settings_checkbox_row(
        t("branches.settings.desktop_external_disks"),
        None,
        cfg.show_external_disks_on_desktop,
        |active| {
            update_branches_config(|c| c.show_external_disks_on_desktop = active);
        },
    ));
    desktop_list.append(&make_settings_checkbox_row(
        t("branches.settings.desktop_optical_media"),
        None,
        cfg.show_optical_media_on_desktop,
        |active| {
            update_branches_config(|c| c.show_optical_media_on_desktop = active);
        },
    ));
    desktop_list.append(&make_settings_checkbox_row(
        t("branches.settings.desktop_connected_servers"),
        None,
        cfg.show_connected_servers_on_desktop,
        |active| {
            update_branches_config(|c| c.show_connected_servers_on_desktop = active);
        },
    ));
    page.append(&desktop_list);

    // 2. Las nuevas ventanas de Branches muestran:
    let new_win_heading = Label::builder()
        .label(t("branches.settings.new_windows_show_heading"))
        .xalign(0.0)
        .margin_top(22)
        .css_classes(["branches-settings-section-heading"])
        .build();
    page.append(&new_win_heading);

    let current_target = Rc::new(RefCell::new(cfg.new_window_target.clone()));
    let (init_label, init_icon) = target_display_info(&cfg.new_window_target, &home);

    let dropdown_btn = Button::builder()
        .has_frame(false)
        .hexpand(true)
        .margin_top(10)
        .margin_start(16)
        .css_classes(["branches-settings-dropdown-btn"])
        .build();

    let dropdown_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .build();

    let dropdown_icon = Image::builder()
        .icon_name(init_icon)
        .pixel_size(16)
        .css_classes(["branches-settings-dropdown-icon"])
        .build();
    let dropdown_label = Label::builder()
        .label(&init_label)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-settings-dropdown-label"])
        .build();
    let dropdown_chevrons = DrawingArea::new();
    dropdown_chevrons.set_content_width(14);
    dropdown_chevrons.set_content_height(16);
    dropdown_chevrons.set_valign(Align::Center);
    dropdown_chevrons.add_css_class("branches-settings-dropdown-chevrons");
    dropdown_chevrons.set_draw_func(|area, cr, w, h| {
        draw_dropdown_chevrons(area, cr, w, h);
    });

    dropdown_row.append(&dropdown_icon);
    dropdown_row.append(&dropdown_label);
    dropdown_row.append(&dropdown_chevrons);
    dropdown_btn.set_child(Some(&dropdown_row));

    let dropdown_popover = Popover::builder()
        .position(gtk4::PositionType::Bottom)
        .halign(Align::Start)
        .css_classes(["malus-popover-menu", "branches-settings-dropdown-popover"])
        .build();
    dropdown_popover.set_parent(&dropdown_btn);

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(264)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();
    malus_de_ui::popover::set_content(&dropdown_popover, &menu_box);
    // Después del cristal, que fija su propio desplazamiento.
    dropdown_popover.set_offset(0, 4);

    let apply_target_selection: Rc<dyn Fn(String)> = {
        let current_target = current_target.clone();
        let dropdown_label = dropdown_label.clone();
        let dropdown_icon = dropdown_icon.clone();
        let home_c = home.clone();
        Rc::new(move |new_target: String| {
            let (label, icon) = target_display_info(&new_target, &home_c);
            dropdown_label.set_label(&label);
            dropdown_icon.set_icon_name(Some(icon));
            *current_target.borrow_mut() = new_target.clone();
            update_branches_config(|c| c.new_window_target = new_target);
        })
    };

    let populate_dropdown_menu: Rc<dyn Fn()> = {
        let menu_box = menu_box.clone();
        let popover = dropdown_popover.clone();
        let current_target = current_target.clone();
        let apply_sel = apply_target_selection.clone();
        let parent_win_weak = parent_window.downgrade();
        let home_c = home.clone();
        Rc::new(move || {
            while let Some(child) = menu_box.first_child() {
                menu_box.remove(&child);
            }
            let active = current_target.borrow().clone();
            let presets = [
                BranchesConfig::TARGET_RECENTS,
                BranchesConfig::TARGET_COMPUTER,
                BranchesConfig::TARGET_HOME,
                BranchesConfig::TARGET_DESKTOP,
                BranchesConfig::TARGET_DOCUMENTS,
                BranchesConfig::TARGET_DOWNLOADS,
            ];

            let is_custom = !presets
                .iter()
                .any(|p| active.eq_ignore_ascii_case(p))
                && !active.trim().is_empty()
                && !active.eq_ignore_ascii_case("recents://");

            let add_item = |target_val: String, label: &str, icon: &str, selected: bool| {
                let btn = Button::builder()
                    .has_frame(false)
                    .css_classes(["popover-menu-item", "branches-settings-dropdown-item"])
                    .build();
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(7)
                    .margin_top(3)
                    .margin_bottom(3)
                    .margin_start(6)
                    .margin_end(10)
                    .build();
                let check_lbl = Label::builder()
                    .label(if selected { "✓" } else { "" })
                    .width_request(14)
                    .xalign(0.5)
                    .build();
                let img = Image::builder().icon_name(icon).pixel_size(15).build();
                let lbl = Label::builder()
                    .label(label)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .build();
                row.append(&check_lbl);
                row.append(&img);
                row.append(&lbl);
                btn.set_child(Some(&row));

                let pop = popover.clone();
                let apply = apply_sel.clone();
                btn.connect_clicked(move |_| {
                    pop.popdown();
                    apply(target_val.clone());
                });
                menu_box.append(&btn);
            };

            for preset in presets {
                let (lbl, icon) = target_display_info(preset, &home_c);
                let selected = active.eq_ignore_ascii_case(preset)
                    || (preset == BranchesConfig::TARGET_RECENTS
                        && (active.trim().is_empty() || active.eq_ignore_ascii_case("recents://")));
                add_item(preset.to_string(), &lbl, icon, selected);
            }

            if is_custom {
                let (lbl, icon) = target_display_info(&active, &home_c);
                add_item(active.clone(), &lbl, icon, true);
            }

            let sep = Separator::new(Orientation::Horizontal);
            sep.add_css_class("popover-separator");
            menu_box.append(&sep);

            let other_btn = Button::builder()
                .has_frame(false)
                .css_classes(["popover-menu-item", "branches-settings-dropdown-item"])
                .build();
            let other_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(7)
                .margin_top(3)
                .margin_bottom(3)
                .margin_start(6)
                .margin_end(10)
                .build();
            let spacer = Label::builder().label("").width_request(14).build();
            let other_lbl = Label::builder()
                .label(t("branches.settings.target_other"))
                .xalign(0.0)
                .hexpand(true)
                .build();
            other_row.append(&spacer);
            other_row.append(&other_lbl);
            other_btn.set_child(Some(&other_row));

            let pop_other = popover.clone();
            let apply_other = apply_sel.clone();
            let win_weak = parent_win_weak.clone();
            other_btn.connect_clicked(move |_| {
                pop_other.popdown();
                let request = malus_de_common::file_chooser::ChooserRequest::open_folder(t(
                    "branches.settings.choose_folder_title",
                ));
                let parent = win_weak.upgrade().map(|w| w.upcast::<gtk4::Window>());
                let apply_cb = apply_other.clone();
                malus_de_common::file_chooser::choose(parent.as_ref(), request, move |paths| {
                    if let Some(path) = paths.into_iter().next() {
                        apply_cb(path.to_string_lossy().to_string());
                    }
                });
            });
            menu_box.append(&other_btn);
        })
    };

    {
        let pop = dropdown_popover.clone();
        let populate = populate_dropdown_menu.clone();
        dropdown_btn.connect_clicked(move |_| {
            populate();
            pop.popup();
        });
    }
    let pop_unroot = dropdown_popover.clone();
    dropdown_btn.connect_unrealize(move |_| {
        pop_unroot.unparent();
    });

    page.append(&dropdown_btn);

    // 3. Sincronizar las carpetas Escritorio y Documentos
    let sync_block = make_settings_checkbox_row(
        t("branches.settings.sync_desktop_docs"),
        Some(t("branches.settings.sync_desktop_docs_desc")),
        cfg.sync_desktop_and_documents,
        |active| {
            update_branches_config(|c| c.sync_desktop_and_documents = active);
        },
    );
    sync_block.set_margin_top(22);
    page.append(&sync_block);

    // 4. Abrir carpetas en pestañas en vez de en ventanas
    let tabs_block = make_settings_checkbox_row(
        t("branches.settings.open_in_tabs"),
        None,
        cfg.open_folders_in_tabs,
        |active| {
            update_branches_config(|c| c.open_folders_in_tabs = active);
        },
    );
    tabs_block.set_margin_top(16);
    page.append(&tabs_block);

    // 5. Sugerir nombres de archivos
    let suggest_block = make_settings_checkbox_row(
        t("branches.settings.suggest_file_names"),
        Some(t("branches.settings.suggest_file_names_desc")),
        cfg.suggest_file_names,
        |active| {
            update_branches_config(|c| c.suggest_file_names = active);
        },
    );
    suggest_block.set_margin_top(16);
    page.append(&suggest_block);

    page
}

fn parse_hex_rgb(hex: &str) -> Option<(f64, f64, f64)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f64 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f64 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f64 / 255.0;
    Some((r, g, b))
}

fn create_settings_tag_dot(color_id: &str, diameter: i32) -> DrawingArea {
    let cid = color_id.to_string();
    let area = DrawingArea::new();
    area.set_content_width(diameter);
    area.set_content_height(diameter);
    area.set_valign(Align::Center);
    area.set_draw_func(move |da, cr, w, h| {
        let cx = f64::from(w) * 0.5;
        let cy = f64::from(h) * 0.5;
        let radius = (f64::from(w.min(h)) * 0.5 - 1.2).max(2.0);
        if cid == "none" {
            let fg = da.color();
            cr.set_source_rgba(
                f64::from(fg.red()),
                f64::from(fg.green()),
                f64::from(fg.blue()),
                0.48,
            );
            cr.set_line_width(1.25);
            cr.arc(cx, cy, radius, 0.0, TAU);
            let _ = cr.stroke();
        } else {
            let hex = crate::db::tag_color_hex(&cid);
            let (r, g, b) = parse_hex_rgb(hex).unwrap_or((0.56, 0.56, 0.58));
            cr.arc(cx, cy, radius, 0.0, TAU);
            cr.set_source_rgba(r, g, b, 0.88);
            let _ = cr.fill_preserve();
            cr.set_source_rgba((r * 0.82).max(0.0), (g * 0.82).max(0.0), (b * 0.82).max(0.0), 0.95);
            cr.set_line_width(0.95);
            let _ = cr.stroke();
        }
    });
    area
}

/// Actualiza la lista de hasta 7 etiquetas favoritas al soltar una etiqueta sobre un slot o sobre el área.
pub fn apply_favorite_tag_drop(favs: &mut Vec<String>, tag_id: &str, target_slot: Option<usize>) {
    let cid = crate::db::canonical_tag_id(tag_id);
    if cid.is_empty() {
        return;
    }
    let existing_pos = favs.iter().position(|t| crate::db::canonical_tag_id(t) == cid);
    match (existing_pos, target_slot) {
        (Some(from), Some(to)) => {
            if from != to && to < favs.len() {
                let item = favs.remove(from);
                let insert_at = to.min(favs.len());
                favs.insert(insert_at, item);
            }
        }
        (Some(_), None) => {}
        (None, Some(to)) => {
            if to < favs.len() {
                favs[to] = cid;
            } else if favs.len() < BranchesConfig::MAX_FAVORITE_TAGS {
                favs.push(cid);
            } else if let Some(last) = favs.last_mut() {
                *last = cid;
            }
        }
        (None, None) => {
            if favs.len() < BranchesConfig::MAX_FAVORITE_TAGS {
                favs.push(cid);
            } else if let Some(last) = favs.last_mut() {
                *last = cid;
            }
        }
    }
    favs.truncate(BranchesConfig::MAX_FAVORITE_TAGS);
}

fn load_favorite_tags() -> Vec<String> {
    let mut favs = BranchesConfig::load().favorite_tags;
    favs.truncate(BranchesConfig::MAX_FAVORITE_TAGS);
    favs
}

fn build_tags_tab() -> GtkBox {
    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["branches-settings-page", "branches-settings-tags-page"])
        .build();

    let heading = Label::builder()
        .label(t("branches.settings.tags_sidebar_heading"))
        .xalign(0.0)
        .css_classes(["branches-settings-section-heading"])
        .build();
    page.append(&heading);

    // Lista desplazable con borde y filas alternadas estilo macOS Finder
    let list_box = ListBox::builder()
        .selection_mode(SelectionMode::Single)
        .activate_on_single_click(false)
        .css_classes(["branches-settings-tags-list"])
        .build();

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_height(248)
        .max_content_height(248)
        .margin_top(6)
        .css_classes(["branches-settings-tags-frame"])
        .child(&list_box)
        .build();
    page.append(&scrolled);

    // Botón segmentado `+ | −` debajo de la lista
    let seg_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(0)
        .halign(Align::Start)
        .margin_top(8)
        .css_classes(["branches-settings-segmented"])
        .build();

    let add_btn = Button::builder()
        .label("+")
        .has_frame(false)
        .tooltip_text(t("branches.settings.tags_add_tooltip"))
        .css_classes(["branches-settings-seg-btn"])
        .build();
    let seg_div = Separator::new(Orientation::Vertical);
    seg_div.add_css_class("branches-settings-seg-divider");
    let remove_btn = Button::builder()
        .label("−")
        .has_frame(false)
        .sensitive(false)
        .tooltip_text(t("branches.settings.tags_remove_tooltip"))
        .css_classes(["branches-settings-seg-btn"])
        .build();

    seg_box.append(&add_btn);
    seg_box.append(&seg_div);
    seg_box.append(&remove_btn);
    page.append(&seg_box);

    // Texto explicativo de etiquetas favoritas
    let drag_hint = Label::builder()
        .label(t("branches.settings.tags_drag_hint"))
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .css_classes(["branches-settings-tags-hint"])
        .build();
    page.append(&drag_hint);

    // Tarjeta elevada de "Etiquetas favoritas" (zona de destino drag & drop)
    let fav_card = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .halign(Align::Center)
        .width_request(264)
        .margin_top(10)
        .css_classes(["branches-settings-fav-card"])
        .build();

    let fav_top_lbl = Label::builder()
        .label(t("branches.settings.tags_favorite_heading"))
        .xalign(0.0)
        .css_classes(["branches-settings-fav-title"])
        .build();
    fav_card.append(&fav_top_lbl);

    let fav_dots_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["branches-settings-fav-dots"])
        .build();
    fav_card.append(&fav_dots_row);

    let fav_bottom_lbl = Label::builder()
        .label(t("branches.settings.tags_favorite_footer"))
        .halign(Align::Center)
        .css_classes(["branches-settings-fav-footer"])
        .build();
    fav_card.append(&fav_bottom_lbl);
    page.append(&fav_card);

    // Tarjeta inferior con interruptor: "Teñir las carpetas según las etiquetas"
    let cfg_init = BranchesConfig::load();
    let tint_card = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(12)
        .margin_top(14)
        .css_classes(["branches-settings-tint-card"])
        .build();
    let tint_lbl = Label::builder()
        .label(t("branches.settings.tags_tint_folders"))
        .xalign(0.0)
        .hexpand(true)
        .valign(Align::Center)
        .css_classes(["branches-settings-option-label"])
        .build();
    let tint_switch = MacSwitch::builder()
        .active(cfg_init.tint_folders_by_tags)
        .valign(Align::Center)
        .build();
    tint_switch.connect_state_set(|_, active| {
        update_branches_config(|c| c.tint_folders_by_tags = active);
        glib::Propagation::Proceed
    });
    tint_card.append(&tint_lbl);
    tint_card.append(tint_switch.widget());
    page.append(&tint_card);

    let selected_tag_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let pending_inline_rename: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    // Reconstrucción de la barra de etiquetas favoritas
    let rebuild_favorites: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    {
        let fav_dots_row_c = fav_dots_row.clone();
        let rebuild_fav_self = rebuild_favorites.clone();
        let func: Rc<dyn Fn()> = Rc::new(move || {
            while let Some(child) = fav_dots_row_c.first_child() {
                fav_dots_row_c.remove(&child);
            }
            let es = malus_de_common::is_spanish_locale();
            let favs = load_favorite_tags();
            let conn = crate::db::open_db().ok();

            for (slot_idx, tag_id) in favs.iter().enumerate() {
                let meta = conn
                    .as_ref()
                    .map(|c| crate::db::get_tag_metadata(c, tag_id, es))
                    .unwrap_or_else(|| crate::db::TagMetadata {
                        tag_id: tag_id.clone(),
                        label: crate::db::tag_display_label(tag_id, es),
                        color_id: tag_id.clone(),
                        hidden_in_sidebar: false,
                    });

                let dot_btn = Button::builder()
                    .has_frame(false)
                    .valign(Align::Center)
                    .tooltip_text(&meta.label)
                    .css_classes(["branches-settings-fav-dot-btn"])
                    .build();
                dot_btn.set_child(Some(&create_settings_tag_dot(&meta.color_id, 15)));

                // Drag source para reordenar favoritas
                let drag = DragSource::new();
                drag.set_actions(gdk::DragAction::MOVE | gdk::DragAction::COPY);
                let drag_tid = meta.tag_id.clone();
                drag.connect_prepare(move |_, _, _| {
                    Some(gdk::ContentProvider::for_value(&drag_tid.to_value()))
                });
                dot_btn.add_controller(drag);

                // Drop target sobre cada slot para reemplazar o reordenar
                let drop = DropTarget::new(
                    glib::Type::STRING,
                    gdk::DragAction::COPY | gdk::DragAction::MOVE,
                );
                let rebuild_ref = rebuild_fav_self.clone();
                drop.connect_drop(move |_, value, _, _| {
                    if let Ok(dropped_tid) = value.get::<String>() {
                        update_branches_config(|c| {
                            apply_favorite_tag_drop(&mut c.favorite_tags, &dropped_tid, Some(slot_idx));
                        });
                        if let Some(f) = rebuild_ref.borrow().as_ref() {
                            f();
                        }
                        return true;
                    }
                    false
                });
                dot_btn.add_controller(drop);

                // Clic derecho para quitar de favoritas
                let pop = Popover::builder()
                    .css_classes(["malus-popover-menu", "branches-settings-dropdown-popover"])
                    .build();
                let rm_btn = Button::builder()
                    .label(t("branches.settings.tags_remove_favorite"))
                    .has_frame(false)
                    .css_classes(["popover-menu-item", "branches-settings-dropdown-item"])
                    .build();
                let pop_rm = pop.downgrade();
                let rm_tid = meta.tag_id.clone();
                let rebuild_rm = rebuild_fav_self.clone();
                rm_btn.connect_clicked(move |_| {
                    if let Some(p) = pop_rm.upgrade() {
                        p.popdown();
                    }
                    update_branches_config(|c| {
                        c.favorite_tags
                            .retain(|t| crate::db::canonical_tag_id(t) != rm_tid);
                    });
                    if let Some(f) = rebuild_rm.borrow().as_ref() {
                        f();
                    }
                });
                let pop_box = GtkBox::new(Orientation::Vertical, 2);
                pop_box.set_margin_top(4);
                pop_box.set_margin_bottom(4);
                pop_box.set_margin_start(4);
                pop_box.set_margin_end(4);
                pop_box.append(&rm_btn);
                malus_de_ui::popover::set_content(&pop, &pop_box);
                pop.set_parent(&dot_btn);
                let pop_unparent = pop.clone();
                dot_btn.connect_unrealize(move |_| {
                    pop_unparent.unparent();
                });

                let rclick = GestureClick::new();
                rclick.set_button(3);
                let pop_show = pop.clone();
                rclick.connect_pressed(move |_, _, _, _| {
                    pop_show.popup();
                });
                dot_btn.add_controller(rclick);

                fav_dots_row_c.append(&dot_btn);
            }
        });
        *rebuild_favorites.borrow_mut() = Some(func);
    }

    // Drop target sobre toda la tarjeta de Etiquetas favoritas
    {
        let card_drop = DropTarget::new(
            glib::Type::STRING,
            gdk::DragAction::COPY | gdk::DragAction::MOVE,
        );
        let card_enter = fav_card.clone();
        card_drop.connect_enter(move |_, _, _| {
            card_enter.add_css_class("drop-active");
            gdk::DragAction::COPY
        });
        let card_leave = fav_card.clone();
        card_drop.connect_leave(move |_| {
            card_leave.remove_css_class("drop-active");
        });
        let card_after = fav_card.clone();
        let rebuild_fav_c = rebuild_favorites.clone();
        card_drop.connect_drop(move |_, value, _, _| {
            card_after.remove_css_class("drop-active");
            if let Ok(dropped_tid) = value.get::<String>() {
                update_branches_config(|c| {
                    apply_favorite_tag_drop(&mut c.favorite_tags, &dropped_tid, None);
                });
                if let Some(f) = rebuild_fav_c.borrow().as_ref() {
                    f();
                }
                return true;
            }
            false
        });
        fav_card.add_controller(card_drop);
    }

    // Reconstrucción de la lista de etiquetas
    let rebuild_tags_list: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    {
        let list_box_c = list_box.clone();
        let remove_btn_c = remove_btn.clone();
        let selected_tid_c = selected_tag_id.clone();
        let pending_rename_c = pending_inline_rename.clone();
        let rebuild_self = rebuild_tags_list.clone();
        let rebuild_fav_c = rebuild_favorites.clone();

        let func: Rc<dyn Fn()> = Rc::new(move || {
            while let Some(child) = list_box_c.first_child() {
                list_box_c.remove(&child);
            }
            let es = malus_de_common::is_spanish_locale();
            let tags = crate::db::open_db()
                .map(|c| crate::db::get_all_configured_tags(&c, es))
                .unwrap_or_default();

            let desired_sel = selected_tid_c.borrow().clone();
            let want_rename = pending_rename_c.borrow_mut().take();
            let mut row_to_select: Option<ListBoxRow> = None;

            for (row_idx, meta) in tags.into_iter().enumerate() {
                let row = ListBoxRow::new();
                row.add_css_class("branches-settings-tag-row");
                if row_idx % 2 == 1 {
                    row.add_css_class("alt-row");
                }
                unsafe {
                    row.set_data("tag_id", meta.tag_id.clone());
                }

                let hbox = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(8)
                    .valign(Align::Center)
                    .build();

                // 1. Punto de color interactivo (clic para elegir color)
                let dot_btn = Button::builder()
                    .has_frame(false)
                    .valign(Align::Center)
                    .css_classes(["branches-settings-tag-dot-btn"])
                    .build();
                dot_btn.set_child(Some(&create_settings_tag_dot(&meta.color_id, 13)));

                let color_pop = Popover::builder()
                    .position(gtk4::PositionType::Right)
                    .css_classes(["malus-popover-menu", "branches-settings-dropdown-popover"])
                    .build();
                let color_box = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(1)
                    .margin_top(4)
                    .margin_bottom(4)
                    .margin_start(4)
                    .margin_end(4)
                    .build();
                let add_color_choice = |cid: &'static str, label: &str| {
                    let cbtn = Button::builder()
                        .has_frame(false)
                        .css_classes(["popover-menu-item", "branches-settings-dropdown-item"])
                        .build();
                    let crow = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(8)
                        .margin_top(3)
                        .margin_bottom(3)
                        .margin_start(8)
                        .margin_end(12)
                        .build();
                    crow.append(&create_settings_tag_dot(cid, 12));
                    crow.append(&Label::builder().label(label).xalign(0.0).build());
                    cbtn.set_child(Some(&crow));
                    let pop_w = color_pop.downgrade();
                    let tid = meta.tag_id.clone();
                    let r_list = rebuild_self.clone();
                    let r_fav = rebuild_fav_c.clone();
                    cbtn.connect_clicked(move |_| {
                        if let Some(p) = pop_w.upgrade() {
                            p.popdown();
                        }
                        if let Ok(conn) = crate::db::open_db() {
                            let _ = crate::db::set_tag_color(&conn, &tid, cid);
                            notify_tags_changed();
                        }
                        if let Some(f) = r_list.borrow().as_ref() {
                            f();
                        }
                        if let Some(f) = r_fav.borrow().as_ref() {
                            f();
                        }
                    });
                    color_box.append(&cbtn);
                };
                add_color_choice("none", t("branches.sidebar.tag_no_color"));
                for def in crate::db::TAG_CATALOG.iter() {
                    add_color_choice(def.id, def.label());
                }
                malus_de_ui::popover::set_content(&color_pop, &color_box);
                color_pop.set_parent(&dot_btn);
                let pop_unp = color_pop.clone();
                dot_btn.connect_unrealize(move |_| {
                    pop_unp.unparent();
                });
                let pop_open = color_pop.clone();
                dot_btn.connect_clicked(move |_| {
                    pop_open.popup();
                });
                hbox.append(&dot_btn);

                // 2. Nombre de la etiqueta (doble clic para renombrar inline)
                let name_stack = Stack::new();
                name_stack.set_hexpand(true);
                name_stack.set_valign(Align::Center);
                let name_lbl = Label::builder()
                    .label(&meta.label)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .css_classes(["branches-settings-tag-label"])
                    .build();
                let name_entry = Entry::builder()
                    .text(&meta.label)
                    .hexpand(true)
                    .css_classes(["branches-settings-tag-entry"])
                    .build();
                name_stack.add_named(&name_lbl, Some("label"));
                name_stack.add_named(&name_entry, Some("entry"));
                name_stack.set_visible_child_name("label");

                let committing = Rc::new(Cell::new(false));
                let commit_rename: Rc<dyn Fn(bool)> = {
                    let entry_c = name_entry.clone();
                    let stack_c = name_stack.clone();
                    let lbl_c = name_lbl.clone();
                    let tid = meta.tag_id.clone();
                    let orig_lbl = meta.label.clone();
                    let committing_c = committing.clone();
                    let r_fav = rebuild_fav_c.clone();
                    Rc::new(move |save: bool| {
                        if committing_c.replace(true) {
                            return;
                        }
                        if save {
                            let next = entry_c.text().trim().to_string();
                            if !next.is_empty() && next != orig_lbl {
                                if let Ok(conn) = crate::db::open_db() {
                                    let _ = crate::db::rename_tag(&conn, &tid, &next);
                                    notify_tags_changed();
                                }
                                lbl_c.set_label(&next);
                                if let Some(f) = r_fav.borrow().as_ref() {
                                    f();
                                }
                            }
                        } else {
                            entry_c.set_text(&orig_lbl);
                        }
                        stack_c.set_visible_child_name("label");
                        committing_c.set(false);
                    })
                };

                {
                    let commit_act = commit_rename.clone();
                    name_entry.connect_activate(move |_| commit_act(true));

                    let key_ctrl = EventControllerKey::new();
                    let commit_esc = commit_rename.clone();
                    key_ctrl.connect_key_pressed(move |_, keyval, _, _| {
                        if keyval == gdk::Key::Escape {
                            commit_esc(false);
                            return glib::Propagation::Stop;
                        }
                        glib::Propagation::Proceed
                    });
                    name_entry.add_controller(key_ctrl);

                    let focus_ctrl = EventControllerFocus::new();
                    let commit_blur = commit_rename.clone();
                    focus_ctrl.connect_leave(move |_| {
                        commit_blur(true);
                    });
                    name_entry.add_controller(focus_ctrl);
                }

                let start_inline_edit = {
                    let stack_c = name_stack.clone();
                    let entry_c = name_entry.clone();
                    let lbl_c = name_lbl.clone();
                    move || {
                        entry_c.set_text(&lbl_c.text());
                        stack_c.set_visible_child_name("entry");
                        entry_c.grab_focus();
                        entry_c.select_region(0, -1);
                    }
                };
                {
                    let dbl = GestureClick::new();
                    let start_edit = start_inline_edit.clone();
                    dbl.connect_pressed(move |_, n_press, _, _| {
                        if n_press == 2 {
                            start_edit();
                        }
                    });
                    name_lbl.add_controller(dbl);
                }
                hbox.append(&name_stack);

                // 3. Checkbox derecho de visibilidad en la barra lateral (estilo macOS con guion blanco)
                let tid_vis = meta.tag_id.clone();
                let (vis_check, _) = create_mac_checkbox(
                    !meta.hidden_in_sidebar,
                    MacCheckboxMark::Dash,
                    move |visible| {
                        if let Ok(conn) = crate::db::open_db() {
                            let _ = crate::db::set_tag_hidden_in_sidebar(&conn, &tid_vis, !visible);
                            notify_tags_changed();
                        }
                    },
                );
                vis_check.set_valign(Align::Center);
                hbox.append(&vis_check);

                row.set_child(Some(&hbox));

                // Drag source en cada fila para arrastrarla a "Etiquetas favoritas"
                let drag = DragSource::new();
                drag.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
                let drag_tid = meta.tag_id.clone();
                drag.connect_prepare(move |_, _, _| {
                    Some(gdk::ContentProvider::for_value(&drag_tid.to_value()))
                });
                row.add_controller(drag);

                if desired_sel.as_deref() == Some(meta.tag_id.as_str()) {
                    row_to_select = Some(row.clone());
                }
                if want_rename.as_deref() == Some(meta.tag_id.as_str()) {
                    row_to_select = Some(row.clone());
                    let start_now = start_inline_edit.clone();
                    glib::idle_add_local_once(move || {
                        start_now();
                    });
                }

                list_box_c.append(&row);
            }

            if let Some(sel_row) = row_to_select {
                list_box_c.select_row(Some(&sel_row));
                remove_btn_c.set_sensitive(true);
            } else {
                *selected_tid_c.borrow_mut() = None;
                remove_btn_c.set_sensitive(false);
            }
        });
        *rebuild_tags_list.borrow_mut() = Some(func);
    }

    // Selección de fila -> habilitar/deshabilitar botón `−`
    {
        let selected_tid_c = selected_tag_id.clone();
        let remove_btn_c = remove_btn.clone();
        list_box.connect_row_selected(move |_, row_opt| {
            let tid = row_opt.and_then(|r| {
                unsafe { r.data::<String>("tag_id") }.map(|p| unsafe { p.as_ref() }.clone())
            });
            remove_btn_c.set_sensitive(tid.is_some());
            *selected_tid_c.borrow_mut() = tid;
        });
    }

    // Botón `+` -> crear etiqueta personalizada y enfocar renombrado inline
    {
        let selected_tid_c = selected_tag_id.clone();
        let pending_rename_c = pending_inline_rename.clone();
        let rebuild_list_c = rebuild_tags_list.clone();
        add_btn.connect_clicked(move |_| {
            if let Ok(conn) = crate::db::open_db() {
                if let Ok(new_tid) = crate::db::create_custom_tag(
                    &conn,
                    t("branches.settings.tags_new_default"),
                    "none",
                ) {
                    *selected_tid_c.borrow_mut() = Some(new_tid.clone());
                    *pending_rename_c.borrow_mut() = Some(new_tid);
                    notify_tags_changed();
                }
            }
            if let Some(f) = rebuild_list_c.borrow().as_ref() {
                f();
            }
        });
    }

    // Botón `−` -> eliminar etiqueta seleccionada globalmente y de favoritas
    {
        let selected_tid_c = selected_tag_id.clone();
        let rebuild_list_c = rebuild_tags_list.clone();
        let rebuild_fav_c = rebuild_favorites.clone();
        remove_btn.connect_clicked(move |_| {
            let Some(tid) = selected_tid_c.borrow_mut().take() else {
                return;
            };
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::delete_tag_globally(&conn, &tid);
                notify_tags_changed();
            }
            update_branches_config(|c| {
                c.favorite_tags
                    .retain(|t| crate::db::canonical_tag_id(t) != tid);
            });
            if let Some(f) = rebuild_list_c.borrow().as_ref() {
                f();
            }
            if let Some(f) = rebuild_fav_c.borrow().as_ref() {
                f();
            }
        });
    }

    if let Some(f) = rebuild_tags_list.borrow().as_ref() {
        f();
    }
    if let Some(f) = rebuild_favorites.borrow().as_ref() {
        f();
    }

    page
}

fn read_machine_hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| t("branches.sidebar.this_computer").to_string())
}

#[derive(Debug, Clone, Copy)]
enum SidebarSettingIcon {
    Symbolic(&'static str),
    Cloud,
    MalusLink,
    RecentTags,
}

fn create_sidebar_setting_icon_widget(icon: SidebarSettingIcon) -> gtk4::Widget {
    match icon {
        SidebarSettingIcon::Symbolic(name) => Image::builder()
            .icon_name(name)
            .pixel_size(16)
            .valign(Align::Center)
            .css_classes(["branches-settings-sidebar-icon"])
            .build()
            .upcast(),
        SidebarSettingIcon::Cloud => {
            let area = DrawingArea::new();
            area.set_content_width(16);
            area.set_content_height(16);
            area.set_valign(Align::Center);
            area.add_css_class("branches-settings-sidebar-icon");
            area.set_draw_func(|da, cr, _, _| {
                let c = da.color();
                cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()));
                cr.set_line_width(1.35);
                cr.set_line_cap(gtk4::cairo::LineCap::Round);
                cr.set_line_join(gtk4::cairo::LineJoin::Round);
                cr.new_sub_path();
                cr.arc(4.8, 10.2, 2.6, FRAC_PI_2, 3.0 * FRAC_PI_2);
                cr.arc(8.2, 7.2, 3.3, PI, 0.0);
                cr.arc(11.6, 10.2, 2.5, -FRAC_PI_2, FRAC_PI_2);
                cr.close_path();
                let _ = cr.stroke();
            });
            area.upcast()
        }
        SidebarSettingIcon::MalusLink => {
            let area = DrawingArea::new();
            area.set_content_width(16);
            area.set_content_height(16);
            area.set_valign(Align::Center);
            area.add_css_class("branches-settings-sidebar-icon");
            area.set_draw_func(|da, cr, _, _| {
                let c = da.color();
                cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()));
                cr.set_line_width(1.25);
                cr.set_line_cap(gtk4::cairo::LineCap::Round);
                for r in [2.3, 4.5, 6.6] {
                    cr.new_sub_path();
                    cr.arc(8.0, 8.6, r, 0.72 * PI, 2.28 * PI);
                    let _ = cr.stroke();
                }
                cr.arc(8.0, 8.6, 1.0, 0.0, TAU);
                let _ = cr.fill();
            });
            area.upcast()
        }
        SidebarSettingIcon::RecentTags => {
            let area = DrawingArea::new();
            area.set_content_width(16);
            area.set_content_height(16);
            area.set_valign(Align::Center);
            area.add_css_class("branches-settings-sidebar-icon");
            area.set_draw_func(|da, cr, _, _| {
                let c = da.color();
                cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), f64::from(c.alpha()));
                cr.set_line_width(1.3);
                cr.new_sub_path();
                cr.arc(6.0, 8.0, 4.2, 0.0, TAU);
                let _ = cr.stroke();
                cr.new_sub_path();
                cr.arc(10.0, 8.0, 4.2, 0.0, TAU);
                let _ = cr.stroke();
            });
            area.upcast()
        }
    }
}

fn make_sidebar_setting_row(
    icon: SidebarSettingIcon,
    label_text: &str,
    initial_active: bool,
    mark: MacCheckboxMark,
    on_toggle: impl Fn(bool) + 'static,
) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .margin_start(10)
        .css_classes(["branches-settings-sidebar-row"])
        .build();

    let (check, toggle_cb) = create_mac_checkbox(initial_active, mark, on_toggle);
    check.set_valign(Align::Center);
    row.append(&check);

    let icon_widget = create_sidebar_setting_icon_widget(icon);
    row.append(&icon_widget);

    let lbl = Label::builder()
        .label(label_text)
        .xalign(0.0)
        .hexpand(true)
        .width_chars(1)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .valign(Align::Center)
        .css_classes(["branches-settings-option-label"])
        .build();

    let click = GestureClick::new();
    click.connect_released(move |_, _, _, _| {
        toggle_cb();
    });
    lbl.add_controller(click);
    row.append(&lbl);

    row
}

fn make_sidebar_section_label(text: &str) -> Label {
    Label::builder()
        .label(text)
        .xalign(0.0)
        .margin_start(10)
        .margin_top(14)
        .margin_bottom(4)
        .css_classes(["branches-settings-sidebar-section"])
        .build()
}

fn unhide_sidebar_default_if_enabled(enabled: bool, path_key: PathBuf) {
    if enabled {
        if let Ok(conn) = crate::db::open_db() {
            let _ = crate::db::unhide_sidebar_path(&conn, &path_key);
        }
    }
}

fn build_sidebar_tab() -> GtkBox {
    let cfg = BranchesConfig::load();
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    let home_name = home
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(t("branches.sidebar.home"))
        .to_string();
    let machine_name = read_machine_hostname();

    let desktop_path = resolve_xdg_user_dir(&home, "XDG_DESKTOP_DIR", "Escritorio", "Desktop");
    let docs_path = resolve_xdg_user_dir(&home, "XDG_DOCUMENTS_DIR", "Documentos", "Documents");
    let downloads_path = resolve_xdg_user_dir(&home, "XDG_DOWNLOAD_DIR", "Descargas", "Downloads");
    let videos_path = resolve_xdg_user_dir(&home, "XDG_VIDEOS_DIR", "Vídeos", "Videos");
    let music_path = resolve_xdg_user_dir(&home, "XDG_MUSIC_DIR", "Música", "Music");
    let pictures_path = resolve_xdg_user_dir(&home, "XDG_PICTURES_DIR", "Imágenes", "Pictures");
    let shared_path = resolve_xdg_user_dir(&home, "XDG_PUBLICSHARE_DIR", "Público", "Public");

    let content = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(5)
        .css_classes(["branches-settings-page", "branches-settings-sidebar-page"])
        .build();
    content.set_size_request(SETTINGS_WINDOW_WIDTH, -1);

    let heading = Label::builder()
        .label(t("branches.settings.sidebar_items_heading"))
        .xalign(0.0)
        .wrap(true)
        .margin_bottom(4)
        .css_classes(["branches-settings-section-heading"])
        .build();
    content.append(&heading);

    // 1. Accesos superiores: Recientes y Compartido
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("document-open-recent-symbolic"),
        t("branches.sidebar.recents"),
        cfg.sidebar_show_recents,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_recents = active);
            notify_tags_changed();
        },
    ));
    {
        let p = shared_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("system-users-symbolic"),
            t("branches.settings.sidebar_shared"),
            cfg.sidebar_show_shared,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_shared = active);
                notify_tags_changed();
            },
        ));
    }

    // 2. Favoritos
    content.append(&make_sidebar_section_label(t(
        "branches.sidebar.section_favorites",
    )));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("system-software-install-symbolic"),
        t("branches.sidebar.applications"),
        cfg.sidebar_show_applications,
        MacCheckboxMark::Checkmark,
        |active| {
            unhide_sidebar_default_if_enabled(active, PathBuf::from("@applications"));
            update_branches_config(|c| c.sidebar_show_applications = active);
            notify_tags_changed();
        },
    ));
    {
        let p = desktop_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("user-desktop-symbolic"),
            t("branches.sidebar.desktop"),
            cfg.sidebar_show_desktop,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_desktop = active);
                notify_tags_changed();
            },
        ));
    }
    {
        let p = docs_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("folder-documents-symbolic"),
            t("branches.sidebar.documents"),
            cfg.sidebar_show_documents,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_documents = active);
                notify_tags_changed();
            },
        ));
    }
    {
        let p = downloads_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("folder-download-symbolic"),
            t("branches.sidebar.downloads"),
            cfg.sidebar_show_downloads,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_downloads = active);
                notify_tags_changed();
            },
        ));
    }
    {
        let p = videos_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("folder-videos-symbolic"),
            t("branches.sidebar.videos"),
            cfg.sidebar_show_videos,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_videos = active);
                notify_tags_changed();
            },
        ));
    }
    {
        let p = music_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("folder-music-symbolic"),
            t("branches.sidebar.music"),
            cfg.sidebar_show_music,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_music = active);
                notify_tags_changed();
            },
        ));
    }
    {
        let p = pictures_path.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("folder-pictures-symbolic"),
            t("branches.sidebar.pictures"),
            cfg.sidebar_show_pictures,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_pictures = active);
                notify_tags_changed();
            },
        ));
    }

    // 3. Ubicaciones
    content.append(&make_sidebar_section_label(t(
        "branches.sidebar.section_locations",
    )));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Cloud,
        t("branches.settings.sidebar_cloud_storage"),
        cfg.sidebar_show_cloud_storage,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_cloud_storage = active);
            notify_tags_changed();
        },
    ));
    {
        let p = home.clone();
        content.append(&make_sidebar_setting_row(
            SidebarSettingIcon::Symbolic("user-home-symbolic"),
            &home_name,
            cfg.sidebar_show_home,
            MacCheckboxMark::Checkmark,
            move |active| {
                unhide_sidebar_default_if_enabled(active, p.clone());
                update_branches_config(|c| c.sidebar_show_home = active);
                notify_tags_changed();
            },
        ));
    }
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("computer-symbolic"),
        &machine_name,
        cfg.sidebar_show_computer,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_computer = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("drive-harddisk-symbolic"),
        t("branches.settings.sidebar_hard_disks"),
        cfg.sidebar_show_hard_disks,
        MacCheckboxMark::Dash,
        |active| {
            update_branches_config(|c| c.sidebar_show_hard_disks = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("drive-removable-media-symbolic"),
        t("branches.settings.sidebar_external_disks"),
        cfg.sidebar_show_external_disks,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_external_disks = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("media-optical-symbolic"),
        t("branches.settings.sidebar_optical_media"),
        cfg.sidebar_show_optical_media,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_optical_media = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::MalusLink,
        t("branches.settings.sidebar_malus_link"),
        cfg.sidebar_show_malus_link,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_malus_link = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("network-workgroup-symbolic"),
        t("branches.settings.sidebar_local_network"),
        cfg.sidebar_show_local_network,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_local_network = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("network-server-symbolic"),
        t("branches.settings.sidebar_connected_servers"),
        cfg.sidebar_show_connected_servers,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_connected_servers = active);
            notify_tags_changed();
        },
    ));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::Symbolic("user-trash-symbolic"),
        t("branches.sidebar.trash"),
        cfg.sidebar_show_trash,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_trash = active);
            notify_tags_changed();
        },
    ));

    // 4. Etiquetas
    content.append(&make_sidebar_section_label(t(
        "branches.sidebar.section_tags",
    )));
    content.append(&make_sidebar_setting_row(
        SidebarSettingIcon::RecentTags,
        t("branches.settings.sidebar_recent_tags"),
        cfg.sidebar_show_recent_tags,
        MacCheckboxMark::Checkmark,
        |active| {
            update_branches_config(|c| c.sidebar_show_recent_tags = active);
            notify_tags_changed();
        },
    ));

    content
}

fn search_scope_label(scope: &str) -> &'static str {
    match scope.trim() {
        BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER => t("branches.settings.adv_search_current_folder"),
        BranchesConfig::SEARCH_SCOPE_PREVIOUS => t("branches.settings.adv_search_previous_scope"),
        _ => t("branches.settings.adv_search_computer"),
    }
}

fn build_advanced_tab() -> GtkBox {
    let cfg = BranchesConfig::load();

    let page = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["branches-settings-page", "branches-settings-advanced-page"])
        .build();
    page.set_size_request(SETTINGS_WINDOW_WIDTH, -1);

    let top_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .build();

    top_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_show_extensions"),
        None,
        cfg.show_all_filename_extensions,
        |active| {
            update_branches_config(|c| c.show_all_filename_extensions = active);
            notify_tags_changed();
        },
    ));
    top_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_warn_change_ext"),
        None,
        cfg.warn_before_changing_extension,
        |active| {
            update_branches_config(|c| c.warn_before_changing_extension = active);
        },
    ));
    top_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_warn_remove_cloud"),
        None,
        cfg.warn_before_removing_from_cloud,
        |active| {
            update_branches_config(|c| c.warn_before_removing_from_cloud = active);
        },
    ));
    top_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_warn_empty_trash"),
        None,
        cfg.warn_before_emptying_trash,
        |active| {
            update_branches_config(|c| c.warn_before_emptying_trash = active);
        },
    ));
    top_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_remove_trash_30_days"),
        None,
        cfg.remove_trash_after_30_days,
        |active| {
            update_branches_config(|c| c.remove_trash_after_30_days = active);
        },
    ));
    page.append(&top_list);

    // Conservar las carpetas en la parte superior:
    let folders_heading = Label::builder()
        .label(t("branches.settings.adv_keep_folders_heading"))
        .xalign(0.0)
        .wrap(true)
        .margin_top(12)
        .css_classes(["branches-settings-section-heading"])
        .build();
    page.append(&folders_heading);

    let folders_list = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .margin_top(8)
        .margin_start(20)
        .build();
    folders_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_keep_folders_windows"),
        None,
        cfg.keep_folders_on_top_in_windows,
        |active| {
            update_branches_config(|c| c.keep_folders_on_top_in_windows = active);
            notify_tags_changed();
        },
    ));
    folders_list.append(&make_settings_checkbox_row(
        t("branches.settings.adv_keep_folders_desktop"),
        None,
        cfg.keep_folders_on_top_on_desktop,
        |active| {
            update_branches_config(|c| c.keep_folders_on_top_on_desktop = active);
        },
    ));
    page.append(&folders_list);

    // Al realizar una búsqueda:
    let search_heading = Label::builder()
        .label(t("branches.settings.adv_search_heading"))
        .xalign(0.0)
        .wrap(true)
        .margin_top(16)
        .css_classes(["branches-settings-section-heading"])
        .build();
    page.append(&search_heading);

    let current_scope = Rc::new(RefCell::new(cfg.search_scope.clone()));
    let dropdown_btn = Button::builder()
        .has_frame(false)
        .hexpand(true)
        .margin_top(8)
        .margin_start(20)
        .css_classes(["branches-settings-dropdown-btn"])
        .build();

    let dropdown_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .build();

    let dropdown_label = Label::builder()
        .label(search_scope_label(&cfg.search_scope))
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-settings-dropdown-label"])
        .build();

    let dropdown_chevrons = DrawingArea::new();
    dropdown_chevrons.set_content_width(14);
    dropdown_chevrons.set_content_height(16);
    dropdown_chevrons.set_valign(Align::Center);
    dropdown_chevrons.add_css_class("branches-settings-dropdown-chevrons");
    dropdown_chevrons.set_draw_func(|area, cr, w, h| {
        draw_dropdown_chevrons(area, cr, w, h);
    });

    dropdown_row.append(&dropdown_label);
    dropdown_row.append(&dropdown_chevrons);
    dropdown_btn.set_child(Some(&dropdown_row));

    let dropdown_popover = Popover::builder()
        .position(gtk4::PositionType::Bottom)
        .halign(Align::Start)
        .css_classes(["malus-popover-menu", "branches-settings-dropdown-popover"])
        .build();
    dropdown_popover.set_parent(&dropdown_btn);

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .width_request(264)
        .margin_top(4)
        .margin_bottom(4)
        .margin_start(4)
        .margin_end(4)
        .build();
    malus_de_ui::popover::set_content(&dropdown_popover, &menu_box);
    // Después del cristal, que fija su propio desplazamiento.
    dropdown_popover.set_offset(0, 4);

    let populate_scope_menu: Rc<dyn Fn()> = {
        let menu_box_c = menu_box.clone();
        let pop_c = dropdown_popover.clone();
        let scope_c = current_scope.clone();
        let lbl_c = dropdown_label.clone();
        Rc::new(move || {
            while let Some(child) = menu_box_c.first_child() {
                menu_box_c.remove(&child);
            }
            let active_scope = scope_c.borrow().clone();
            let scopes = [
                BranchesConfig::SEARCH_SCOPE_COMPUTER,
                BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER,
                BranchesConfig::SEARCH_SCOPE_PREVIOUS,
            ];
            for scope_id in scopes {
                let is_selected = active_scope.eq_ignore_ascii_case(scope_id)
                    || (scope_id == BranchesConfig::SEARCH_SCOPE_COMPUTER
                        && !matches!(
                            active_scope.as_str(),
                            BranchesConfig::SEARCH_SCOPE_CURRENT_FOLDER
                                | BranchesConfig::SEARCH_SCOPE_PREVIOUS
                        ));
                let item_btn = Button::builder()
                    .has_frame(false)
                    .css_classes(["popover-menu-item", "branches-settings-dropdown-item"])
                    .build();
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(7)
                    .margin_top(3)
                    .margin_bottom(3)
                    .margin_start(6)
                    .margin_end(10)
                    .build();
                let check_lbl = Label::builder()
                    .label(if is_selected { "✓" } else { "" })
                    .width_request(14)
                    .xalign(0.5)
                    .build();
                let text_lbl = Label::builder()
                    .label(search_scope_label(scope_id))
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .build();
                row.append(&check_lbl);
                row.append(&text_lbl);
                item_btn.set_child(Some(&row));

                let pop_click = pop_c.clone();
                let scope_click = scope_c.clone();
                let lbl_click = lbl_c.clone();
                item_btn.connect_clicked(move |_| {
                    pop_click.popdown();
                    *scope_click.borrow_mut() = scope_id.to_string();
                    lbl_click.set_label(search_scope_label(scope_id));
                    update_branches_config(|c| c.search_scope = scope_id.to_string());
                });
                menu_box_c.append(&item_btn);
            }
        })
    };

    {
        let pop_open = dropdown_popover.clone();
        let populate = populate_scope_menu.clone();
        dropdown_btn.connect_clicked(move |_| {
            populate();
            pop_open.popup();
        });
    }
    let pop_unp = dropdown_popover.clone();
    dropdown_btn.connect_unrealize(move |_| {
        pop_unp.unparent();
    });

    page.append(&dropdown_btn);
    page
}

fn build_settings_traffic_lights(window: &Window) -> GtkBox {
    let cluster = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .valign(Align::Center)
        .css_classes(["branches-settings-traffic-lights"])
        .build();

    let hovered = Rc::new(Cell::new(false));

    let close_btn = Button::builder()
        .has_frame(false)
        .valign(Align::Center)
        .css_classes(["branches-traffic-btn", "close"])
        .build();

    let glyph = DrawingArea::new();
    glyph.set_content_width(10);
    glyph.set_content_height(10);
    glyph.set_halign(Align::Center);
    glyph.set_valign(Align::Center);
    glyph.set_can_target(false);
    let hovered_draw = hovered.clone();
    glyph.set_draw_func(move |_, cr, w, h| {
        if !hovered_draw.get() {
            return;
        }
        let wf = f64::from(w);
        let hf = f64::from(h);
        cr.set_source_rgba(0.30, 0.0, 0.0, 0.78);
        cr.set_line_width(1.35);
        cr.set_line_cap(gtk4::cairo::LineCap::Round);
        let pad = 2.6;
        cr.move_to(pad, pad);
        cr.line_to(wf - pad, hf - pad);
        cr.move_to(wf - pad, pad);
        cr.line_to(pad, hf - pad);
        let _ = cr.stroke();
    });
    close_btn.set_child(Some(&glyph));

    let win_weak = window.downgrade();
    close_btn.connect_clicked(move |_| {
        if let Some(w) = win_weak.upgrade() {
            w.close();
        }
    });

    let motion = EventControllerMotion::new();
    let h_enter = hovered.clone();
    let g_enter = glyph.clone();
    motion.connect_enter(move |_, _, _| {
        h_enter.set(true);
        g_enter.queue_draw();
    });
    let h_leave = hovered.clone();
    let g_leave = glyph.clone();
    motion.connect_leave(move |_| {
        h_leave.set(false);
        g_leave.queue_draw();
    });
    close_btn.add_controller(motion);

    let min_dot = Button::builder()
        .has_frame(false)
        .sensitive(false)
        .can_focus(false)
        .valign(Align::Center)
        .css_classes(["branches-traffic-btn", "disabled"])
        .build();
    let max_dot = Button::builder()
        .has_frame(false)
        .sensitive(false)
        .can_focus(false)
        .valign(Align::Center)
        .css_classes(["branches-traffic-btn", "disabled"])
        .build();

    cluster.append(&close_btn);
    cluster.append(&min_dot);
    cluster.append(&max_dot);
    cluster
}

fn ease_out_cubic(t: f64) -> f64 {
    let clamped = t.clamp(0.0, 1.0);
    1.0 - (1.0 - clamped).powi(3)
}

fn build_settings_header(
    window: &Window,
    on_select_tab: Rc<dyn Fn(SettingsTab)>,
) -> GtkBox {
    let header_wrap = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["branches-settings-header"])
        .build();

    // Barra de título estilo macOS con semáforo (cerrar activo, minimizar/maximizar deshabilitados)
    let title_bar = CenterBox::builder()
        .css_classes(["branches-settings-titlebar"])
        .hexpand(true)
        .build();

    let traffic = build_settings_traffic_lights(window);
    title_bar.set_start_widget(Some(&traffic));

    let title_lbl = Label::builder()
        .label(t("branches.settings.window_title"))
        .valign(Align::Center)
        .css_classes(["branches-settings-title"])
        .build();
    title_bar.set_center_widget(Some(&title_lbl));

    let end_spacer = GtkBox::builder()
        .width_request(52)
        .valign(Align::Center)
        .build();
    title_bar.set_end_widget(Some(&end_spacer));

    let title_handle = WindowHandle::new();
    title_handle.set_child(Some(&title_bar));
    header_wrap.append(&title_handle);

    // Barra de pestañas centrada con 4 iconos de contorno (General, Etiquetas, Barra lateral, Avanzado)
    let tabs_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Center)
        .css_classes(["branches-settings-tabs"])
        .build();

    let tab_buttons: Rc<RefCell<Vec<(SettingsTab, Button, DrawingArea)>>> =
        Rc::new(RefCell::new(Vec::new()));

    for tab in SettingsTab::ALL {
        let btn = Button::builder()
            .has_frame(false)
            .css_classes(["branches-settings-tab-btn"])
            .build();
        if tab == SettingsTab::General {
            btn.add_css_class("active");
        }

        let inner = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .spacing(4)
            .halign(Align::Center)
            .valign(Align::Center)
            .build();

        let icon_area = DrawingArea::new();
        icon_area.set_content_width(26);
        icon_area.set_content_height(24);
        icon_area.set_halign(Align::Center);
        icon_area.add_css_class("branches-settings-tab-icon");
        icon_area.set_draw_func(move |area, cr, w, h| {
            draw_settings_tab_icon(tab, area, cr, w, h);
        });

        let lbl = Label::builder()
            .label(tab.label())
            .halign(Align::Center)
            .css_classes(["branches-settings-tab-label"])
            .build();

        inner.append(&icon_area);
        inner.append(&lbl);
        btn.set_child(Some(&inner));
        tabs_row.append(&btn);
        tab_buttons.borrow_mut().push((tab, btn, icon_area));
    }

    let btns_snapshot: Vec<(SettingsTab, Button)> = tab_buttons
        .borrow()
        .iter()
        .map(|(t, b, _)| (*t, b.clone()))
        .collect();
    for (clicked_tab, btn) in btns_snapshot {
        let all_btns = tab_buttons.clone();
        let select_cb = on_select_tab.clone();
        btn.connect_clicked(move |_| {
            select_cb(clicked_tab);
            for (tab, b, icon) in all_btns.borrow().iter() {
                if *tab == clicked_tab {
                    b.add_css_class("active");
                } else {
                    b.remove_css_class("active");
                }
                icon.queue_draw();
            }
        });
    }

    let tabs_handle = WindowHandle::new();
    tabs_handle.set_child(Some(&tabs_row));
    header_wrap.append(&tabs_handle);

    let divider = Separator::new(Orientation::Horizontal);
    divider.add_css_class("branches-settings-header-divider");
    header_wrap.append(&divider);

    header_wrap
}

pub fn show_branches_settings_window(app: Option<&Application>) {
    if let Some(existing) =
        ACTIVE_SETTINGS_WINDOW.with(|cell| cell.borrow().as_ref().and_then(|w| w.upgrade()))
    {
        existing.present();
        return;
    }

    let mut builder = Window::builder()
        .title(t("branches.settings.window_title"))
        .default_width(SETTINGS_WINDOW_WIDTH)
        .resizable(false)
        .decorated(false)
        .css_classes(["branches-settings-window"]);
    if let Some(a) = app {
        builder = builder.application(a);
    }
    let win = builder.build();

    let stack = Stack::builder()
        .transition_type(StackTransitionType::Crossfade)
        .transition_duration(180)
        .vhomogeneous(false)
        .hhomogeneous(false)
        .interpolate_size(false)
        .build();
    stack.set_size_request(SETTINGS_WINDOW_WIDTH, -1);

    let general_page = build_general_tab(&win);
    general_page.set_valign(Align::Start);
    general_page.set_size_request(SETTINGS_WINDOW_WIDTH, -1);
    let tags_page = build_tags_tab();
    tags_page.set_valign(Align::Start);
    tags_page.set_size_request(SETTINGS_WINDOW_WIDTH, -1);
    let sidebar_page = build_sidebar_tab();
    sidebar_page.set_valign(Align::Start);
    let advanced_page = build_advanced_tab();
    advanced_page.set_valign(Align::Start);

    stack.add_named(&general_page, Some(SettingsTab::General.stack_name()));
    stack.add_named(&tags_page, Some(SettingsTab::Tags.stack_name()));
    stack.add_named(&sidebar_page, Some(SettingsTab::Sidebar.stack_name()));
    stack.add_named(&advanced_page, Some(SettingsTab::Advanced.stack_name()));
    stack.set_visible_child_name(SettingsTab::General.stack_name());

    let stack_frame = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::External)
        .kinetic_scrolling(false)
        .propagate_natural_width(false)
        .propagate_natural_height(false)
        .min_content_width(SETTINGS_WINDOW_WIDTH)
        .max_content_width(SETTINGS_WINDOW_WIDTH)
        .valign(Align::Start)
        .vexpand(false)
        .child(&stack)
        .build();
    stack_frame.set_size_request(SETTINGS_WINDOW_WIDTH, -1);
    // Bloquear desplazamiento por rueda/trackpad en el contenedor de recorte animado
    // (sin impedir el scroll interno de la lista de etiquetas en la pestaña Etiquetas).
    let vadj = stack_frame.vadjustment();
    vadj.connect_value_changed(|adj| {
        if adj.value() != 0.0 {
            adj.set_value(0.0);
        }
    });

    let current_body_height = Rc::new(Cell::new(0.0_f64));
    let height_anim_gen = Rc::new(Cell::new(0_u64));
    let header_ref: Rc<RefCell<Option<GtkBox>>> = Rc::new(RefCell::new(None));

    let measure_tab_height = |stack_ref: &Stack, tab: SettingsTab| -> f64 {
        let Some(child) = stack_ref.child_by_name(tab.stack_name()) else {
            return 360.0;
        };
        // Medir siempre `nat_h` para `for_size = SETTINGS_WINDOW_WIDTH` (nunca `child.height()`,
        // porque `GtkStack` asigna al hijo toda la altura del stack y arrastraría la altura previa).
        let (_, nat_h, _, _) = child.measure(Orientation::Vertical, SETTINGS_WINDOW_WIDTH);
        f64::from(nat_h.max(120))
    };

    let on_select_tab: Rc<dyn Fn(SettingsTab)> = {
        let stack_c = stack.clone();
        let frame_c = stack_frame.clone();
        let win_c = win.clone();
        let header_c = header_ref.clone();
        let cur_h_c = current_body_height.clone();
        let gen_c = height_anim_gen.clone();
        Rc::new(move |tab: SettingsTab| {
            let to_h = measure_tab_height(&stack_c, tab);
            let live_h = f64::from(frame_c.height());
            let from_h = if cur_h_c.get() > 1.0 {
                cur_h_c.get()
            } else if live_h > 1.0 {
                live_h
            } else {
                to_h
            };

            stack_c.set_visible_child_name(tab.stack_name());

            let header_h = header_c
                .borrow()
                .as_ref()
                .map(|h| {
                    let live = h.height();
                    if live > 0 {
                        live
                    } else {
                        h.measure(Orientation::Vertical, SETTINGS_WINDOW_WIDTH).1
                    }
                })
                .unwrap_or(104);

            if (to_h - from_h).abs() < 1.0 {
                cur_h_c.set(to_h);
                let final_h = to_h.round() as i32;
                frame_c.set_min_content_height(final_h);
                frame_c.set_max_content_height(final_h);
                frame_c.set_size_request(SETTINGS_WINDOW_WIDTH, final_h);
                win_c.set_default_size(SETTINGS_WINDOW_WIDTH, header_h + final_h);
                return;
            }

            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);
            let start_instant = std::time::Instant::now();
            const ANIM_MS: f64 = 220.0;

            let gen_tick = gen_c.clone();
            let cur_h_tick = cur_h_c.clone();
            let win_tick = win_c.clone();
            frame_c.add_tick_callback(move |frame, _| {
                if gen_tick.get() != my_gen {
                    return glib::ControlFlow::Break;
                }
                let elapsed_ms = start_instant.elapsed().as_secs_f64() * 1000.0;
                let progress = (elapsed_ms / ANIM_MS).clamp(0.0, 1.0);
                let h = from_h + (to_h - from_h) * ease_out_cubic(progress);
                cur_h_tick.set(h);
                let h_px = h.round() as i32;
                frame.set_min_content_height(h_px);
                frame.set_max_content_height(h_px);
                frame.set_size_request(SETTINGS_WINDOW_WIDTH, h_px);
                win_tick.set_default_size(SETTINGS_WINDOW_WIDTH, header_h + h_px);
                if progress >= 1.0 {
                    cur_h_tick.set(to_h);
                    let final_h = to_h.round() as i32;
                    frame.set_min_content_height(final_h);
                    frame.set_max_content_height(final_h);
                    frame.set_size_request(SETTINGS_WINDOW_WIDTH, final_h);
                    win_tick.set_default_size(SETTINGS_WINDOW_WIDTH, header_h + final_h);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        })
    };

    let header = build_settings_header(&win, on_select_tab);
    *header_ref.borrow_mut() = Some(header.clone());

    let root = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .build();
    root.set_size_request(SETTINGS_WINDOW_WIDTH, -1);
    root.append(&header);
    root.append(&stack_frame);
    win.set_child(Some(&root));

    // Sincronizar la altura exacta de la pestaña inicial una vez que el árbol está
    // montado en la ventana y estilizado por CSS (antes del primer frame visible).
    let apply_initial_general_height = {
        let stack_init = stack.clone();
        let frame_init = stack_frame.clone();
        let win_init = win.clone();
        let header_init = header.clone();
        let cur_h_init = current_body_height.clone();
        move || {
            let init_h = measure_tab_height(&stack_init, SettingsTab::General);
            let header_h = {
                let live = header_init.height();
                if live > 0 {
                    live
                } else {
                    header_init
                        .measure(Orientation::Vertical, SETTINGS_WINDOW_WIDTH)
                        .1
                }
            };
            cur_h_init.set(init_h);
            let h_px = init_h.round() as i32;
            frame_init.set_min_content_height(h_px);
            frame_init.set_max_content_height(h_px);
            frame_init.set_size_request(SETTINGS_WINDOW_WIDTH, h_px);
            win_init.set_default_size(SETTINGS_WINDOW_WIDTH, header_h + h_px);
        }
    };
    apply_initial_general_height();
    {
        let apply_on_map = apply_initial_general_height.clone();
        win.connect_map(move |_| {
            apply_on_map();
        });
    }

    let key_ctrl = EventControllerKey::new();
    let win_close = win.clone();
    key_ctrl.connect_key_pressed(move |_, keyval, _, mods| {
        let cmd_or_ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK)
            || mods.contains(gdk::ModifierType::SUPER_MASK);
        if keyval == gdk::Key::Escape
            || (cmd_or_ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W))
        {
            win_close.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    win.add_controller(key_ctrl);

    win.connect_close_request(|_| {
        ACTIVE_SETTINGS_WINDOW.with(|cell| {
            *cell.borrow_mut() = None;
        });
        glib::Propagation::Proceed
    });

    ACTIVE_SETTINGS_WINDOW.with(|cell| {
        *cell.borrow_mut() = Some(win.downgrade());
    });
    win.present();
}

/// Lanza o enfoca la instancia única de Configuración de Branches (`dev.malus.Branches.Settings`).
pub fn spawn_branches_settings_process() {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("malus-de-branches"));
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--settings");
    malus_de_common::config::set_cursor_environment(&mut cmd);
    if let Err(err) = cmd.spawn() {
        tracing::warn!("No se pudo abrir Configuración de Branches: {}", err);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_new_window_startup_path_maps_presets_and_recents() {
        let home = Path::new("/tmp");
        assert_eq!(resolve_new_window_startup_path("recents", home), None);
        assert_eq!(resolve_new_window_startup_path("recents://", home), None);
        assert_eq!(resolve_new_window_startup_path("", home), None);
        assert_eq!(
            resolve_new_window_startup_path("home", home),
            Some(PathBuf::from("/tmp"))
        );
        assert_eq!(
            resolve_new_window_startup_path("computer", home),
            Some(PathBuf::from("/"))
        );
        assert_eq!(
            resolve_new_window_startup_path("/tmp", home),
            Some(PathBuf::from("/tmp"))
        );
    }

    #[test]
    fn apply_favorite_tag_drop_reorders_replaces_and_caps_at_seven() {
        let mut favs = BranchesConfig::default_favorite_tags();
        assert_eq!(favs.len(), 7);

        // Reordenar existente (mover "purple" al índice 1)
        apply_favorite_tag_drop(&mut favs, "purple", Some(1));
        assert_eq!(favs[1], "purple");
        assert_eq!(favs.len(), 7);

        // Reemplazar un slot con etiqueta nueva ("work")
        apply_favorite_tag_drop(&mut favs, "Trabajo", Some(6));
        assert_eq!(favs[6], "work");
        assert_eq!(favs.len(), 7);

        // Agregar a una lista corta (<7) sin slot específico la anexa
        let mut short_favs = vec!["red".to_string(), "blue".to_string()];
        apply_favorite_tag_drop(&mut short_favs, "Importante", None);
        assert_eq!(short_favs, vec!["red", "blue", "important"]);
    }
}

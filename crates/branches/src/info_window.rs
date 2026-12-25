use crate::fs_backend::{format_size, FileItem};
use gtk4::gdk;
use gtk4::gdk_pixbuf;
use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, CheckButton, ColorDialog, DrawingArea,
    DropDown, Entry, EventControllerFocus, FlowBox, Grid, Image, Label, Orientation, PackType,
    Picture, PolicyType, Popover, Revealer, RevealerTransitionType, ScrolledWindow, SelectionMode,
    StringList, TextView, Window, WindowControls, WindowHandle,
};
use malus_de_ui::folder_icon::{
    self, FolderCustomStyle, FOLDER_COLOR_PRESETS, FOLDER_GLYPH_CATALOG,
};
use malus_de_common::i18n::{t, tf};
use malus_de_common::is_spanish_locale;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{SystemTime, UNIX_EPOCH};

const INFO_WINDOW_WIDTH: i32 = 316;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DirStats {
    pub total_bytes: u64,
    pub disk_bytes: u64,
    pub item_count: usize,
}

#[cfg(unix)]
fn metadata_disk_bytes(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn metadata_disk_bytes(meta: &fs::Metadata) -> u64 {
    meta.len()
}

pub fn compute_dir_stats_cancellable(path: &Path, cancel: &AtomicBool) -> Option<DirStats> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut stats = DirStats::default();
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Some(stats);
    };
    if !meta.is_dir() {
        stats.total_bytes = meta.len();
        stats.disk_bytes = metadata_disk_bytes(&meta);
        stats.item_count = 1;
        return Some(stats);
    }

    stats.disk_bytes = metadata_disk_bytes(&meta);
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let p = entry.path();
            if let Ok(m) = fs::symlink_metadata(&p) {
                stats.item_count += 1;
                stats.disk_bytes = stats.disk_bytes.saturating_add(metadata_disk_bytes(&m));
                if m.is_dir() && !m.file_type().is_symlink() {
                    stack.push(p);
                } else {
                    stats.total_bytes = stats.total_bytes.saturating_add(m.len());
                }
            }
        }
    }
    Some(stats)
}

pub fn format_bytes_with_commas(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn format_where_breadcrumbs(path: &Path) -> String {
    let disk = t("branches.app.root_disk_name");
    let Some(parent) = path.parent() else {
        return disk.to_string();
    };
    let mut parts = vec![disk.to_string()];
    for comp in parent.components() {
        if let std::path::Component::Normal(seg) = comp {
            let s = seg.to_string_lossy();
            if !s.is_empty() {
                parts.push(s.into_owned());
            }
        }
    }
    parts.join(" ▸ ")
}

fn format_info_datetime(time: Option<SystemTime>) -> String {
    let Some(sys_time) = time else {
        return "--".to_string();
    };
    let Ok(dur) = sys_time.duration_since(UNIX_EPOCH) else {
        return "--".to_string();
    };
    let Ok(dt) = gtk4::glib::DateTime::from_unix_local(dur.as_secs() as i64) else {
        return "--".to_string();
    };
    let es = is_spanish_locale();
    let months_es = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ];
    let months_en = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m_idx = (dt.month().clamp(1, 12) - 1) as usize;
    let month_str = if es {
        months_es[m_idx]
    } else {
        months_en[m_idx]
    };
    let hour24 = dt.hour();
    let (hour12, meridiem) = match hour24 {
        0 => (12, "am"),
        1..=11 => (hour24, "am"),
        12 => (12, "pm"),
        _ => (hour24 - 12, "pm"),
    };
    format!(
        "{} {} {}, {}:{:02} {}",
        dt.day_of_month(),
        month_str,
        dt.year(),
        hour12,
        dt.minute(),
        meridiem
    )
}

fn parse_hex_rgb(hex: &str) -> (f64, f64, f64) {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&clean[0..2], 16),
            u8::from_str_radix(&clean[2..4], 16),
            u8::from_str_radix(&clean[4..6], 16),
        ) {
            return (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        }
    }
    malus_de_common::config::load_folder_tint_rgb()
}

fn read_xattr_bool(path: &Path, attr: &str) -> bool {
    let gfile = gio::File::for_path(path);
    gfile
        .query_info(attr, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()
        .and_then(|fi| fi.attribute_string(attr))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn write_xattr_bool(path: &Path, attr: &str, enabled: bool) {
    let gfile = gio::File::for_path(path);
    let _ = gfile.set_attribute_string(
        attr,
        if enabled { "1" } else { "0" },
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
}

fn build_info_titlebar(title_text: &str, proxy_icon: &Image) -> (WindowHandle, Label) {
    let bar = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .css_classes(["branches-info-titlebar"])
        .hexpand(true)
        .build();

    let controls_start = WindowControls::builder()
        .side(PackType::Start)
        .valign(Align::Center)
        .build();
    controls_start.set_visible(!controls_start.is_empty());
    controls_start.connect_empty_notify(|wc| {
        wc.set_visible(!wc.is_empty());
    });

    let center_box = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(5)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(true)
        .build();

    proxy_icon.set_valign(Align::Center);
    proxy_icon.add_css_class("branches-info-proxy-icon");
    center_box.append(proxy_icon);

    let title_lbl = Label::builder()
        .label(title_text)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .max_width_chars(24)
        .valign(Align::Center)
        .css_classes(["branches-info-window-title"])
        .build();
    center_box.append(&title_lbl);

    let controls_end = WindowControls::builder()
        .side(PackType::End)
        .valign(Align::Center)
        .build();
    controls_end.set_visible(!controls_end.is_empty());
    controls_end.connect_empty_notify(|wc| {
        wc.set_visible(!wc.is_empty());
    });

    bar.append(&controls_start);
    bar.append(&center_box);
    bar.append(&controls_end);

    let handle = WindowHandle::builder().child(&bar).hexpand(true).build();
    (handle, title_lbl)
}

fn build_divider() -> GtkBox {
    let div = GtkBox::new(Orientation::Horizontal, 0);
    div.add_css_class("branches-info-divider");
    div.set_hexpand(true);
    div
}

fn build_collapsible_section(title: &str, expanded: bool) -> (GtkBox, GtkBox) {
    let section = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .css_classes(["branches-info-section"])
        .hexpand(true)
        .build();

    let header_row = GtkBox::new(Orientation::Horizontal, 5);
    header_row.set_valign(Align::Center);
    let chevron = Image::from_icon_name(if expanded {
        "pan-down-symbolic"
    } else {
        "pan-end-symbolic"
    });
    chevron.set_pixel_size(12);
    chevron.add_css_class("branches-info-chevron");

    let lbl = Label::builder()
        .label(title)
        .halign(Align::Start)
        .hexpand(true)
        .css_classes(["branches-info-section-title"])
        .build();

    header_row.append(&chevron);
    header_row.append(&lbl);

    let toggle_btn = Button::builder()
        .child(&header_row)
        .has_frame(false)
        .hexpand(true)
        .css_classes(["branches-info-section-btn"])
        .build();

    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(6)
        .css_classes(["branches-info-section-body"])
        .hexpand(true)
        .build();

    let revealer = Revealer::builder()
        .transition_type(RevealerTransitionType::SlideDown)
        .transition_duration(140)
        .reveal_child(expanded)
        .child(&body)
        .build();

    let rev_ref = revealer.clone();
    let chev_ref = chevron.clone();
    toggle_btn.connect_clicked(move |_| {
        let next = !rev_ref.reveals_child();
        rev_ref.set_reveal_child(next);
        chev_ref.set_icon_name(Some(if next {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
    });

    section.append(&toggle_btn);
    section.append(&revealer);
    (section, body)
}

fn attach_kv_row(grid: &Grid, row: &mut i32, key: &str, val: &str) -> Label {
    let k = Label::builder()
        .label(key)
        .halign(Align::End)
        .valign(Align::Start)
        .css_classes(["branches-info-key"])
        .build();
    let v = Label::builder()
        .label(val)
        .halign(Align::Start)
        .valign(Align::Start)
        .xalign(0.0)
        .hexpand(true)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .css_classes(["branches-info-val"])
        .build();
    grid.attach(&k, 0, *row, 1, 1);
    grid.attach(&v, 1, *row, 1, 1);
    *row += 1;
    v
}

fn apply_folder_preview_image(
    img: &Image,
    gicon: &gio::Icon,
    style: &FolderCustomStyle,
    pixel_size: i32,
) {
    if let Some(tex) = folder_icon::tinted_folder_texture_with_overrides(
        gicon,
        pixel_size,
        style.color_hex.as_deref(),
        style.glyph_icon.as_deref(),
    ) {
        img.set_paintable(Some(&tex));
        img.set_pixel_size(pixel_size);
    } else {
        img.set_from_gicon(gicon);
        img.set_pixel_size(pixel_size);
    }
}

fn create_color_swatch_button(
    color_hex: Option<&'static str>,
    is_custom_wheel: bool,
    tooltip: &str,
    selected_state: Rc<RefCell<Option<String>>>,
) -> (Button, DrawingArea) {
    let area = DrawingArea::builder()
        .content_width(20)
        .content_height(20)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();

    let hex_owned = color_hex.map(str::to_string);
    let sel_draw = selected_state;
    area.set_draw_func(move |_, cr, w, h| {
        let cx = w as f64 * 0.5;
        let cy = h as f64 * 0.5;
        let outer_r = (w.min(h) as f64) * 0.5 - 1.5;

        let is_selected = {
            let cur = sel_draw.borrow();
            if is_custom_wheel {
                cur.as_deref().is_some_and(|c| {
                    !FOLDER_COLOR_PRESETS
                        .iter()
                        .any(|(preset, _, _)| preset.eq_ignore_ascii_case(c))
                })
            } else {
                match (&*cur, &hex_owned) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => false,
                }
            }
        };

        let _ = cr.save();
        if is_custom_wheel {
            let slices: [(f64, f64, f64); 6] = [
                (1.0, 0.23, 0.19),
                (1.0, 0.58, 0.0),
                (1.0, 0.80, 0.0),
                (0.20, 0.78, 0.35),
                (0.0, 0.48, 1.0),
                (0.69, 0.32, 0.87),
            ];
            let step = std::f64::consts::TAU / slices.len() as f64;
            for (i, &(r, g, b)) in slices.iter().enumerate() {
                let a0 = i as f64 * step - std::f64::consts::FRAC_PI_2;
                let a1 = a0 + step + 0.04;
                cr.move_to(cx, cy);
                cr.arc(cx, cy, outer_r, a0, a1);
                cr.close_path();
                cr.set_source_rgb(r, g, b);
                let _ = cr.fill();
            }
            if is_selected {
                if let Some(custom_hex) = sel_draw.borrow().as_deref() {
                    let (r, g, b) = parse_hex_rgb(custom_hex);
                    cr.arc(cx, cy, outer_r * 0.52, 0.0, std::f64::consts::TAU);
                    cr.set_source_rgb(r, g, b);
                    let _ = cr.fill();
                }
            }
        } else if let Some(ref hex) = hex_owned {
            let (r, g, b) = parse_hex_rgb(hex);
            cr.arc(cx, cy, outer_r, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill();
        } else {
            // Predeterminado: círculo del color global de carpeta con media luna sutil
            let (r, g, b) = malus_de_common::config::load_folder_tint_rgb();
            cr.arc(cx, cy, outer_r, 0.0, std::f64::consts::TAU);
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill();

            cr.move_to(cx, cy);
            cr.arc(
                cx,
                cy,
                outer_r,
                -std::f64::consts::FRAC_PI_4,
                3.0 * std::f64::consts::FRAC_PI_4,
            );
            cr.close_path();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.36);
            let _ = cr.fill();
        }

        // Borde sutil de contraste
        cr.arc(cx, cy, outer_r, 0.0, std::f64::consts::TAU);
        let is_dark = libadwaita::StyleManager::default().is_dark();
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.20);
        } else {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
        }
        cr.set_line_width(0.8);
        let _ = cr.stroke();

        // Indicador blanco interior cuando está seleccionado (estilo macOS)
        if is_selected {
            cr.arc(cx, cy, outer_r - 2.3, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.94);
            cr.set_line_width(1.7);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    });

    let btn = Button::builder()
        .child(&area)
        .has_frame(false)
        .tooltip_text(tooltip)
        .valign(Align::Center)
        .css_classes(["branches-info-color-swatch"])
        .build();
    (btn, area)
}

pub fn show_get_info_window(
    parent: &ApplicationWindow,
    path: PathBuf,
    on_tags_changed: Rc<dyn Fn()>,
) {
    let app = parent.application();
    show_get_info_impl(app.as_ref(), path, on_tags_changed);
}

pub fn show_get_info_standalone(app: &gtk4::Application, path: PathBuf) {
    show_get_info_impl(Some(app), path, Rc::new(|| {}));
}

fn show_applications_info_window(app: Option<&gtk4::Application>) {
    let title_name = t("branches.sidebar.applications");
    let items = crate::fs_backend::load_applications_items("");
    let total_bytes: u64 = items.iter().map(|i| i.size).sum();
    let count = items.len();
    let win_title = tf("branches.info.window_title", &[("name", title_name)]);

    let mut builder = Window::builder()
        .default_width(INFO_WINDOW_WIDTH)
        .default_height(340)
        .title(&win_title)
        .decorated(true)
        .resizable(true)
        .css_classes(["branches-info-window"]);
    if let Some(a) = app {
        builder = builder.application(a);
    }
    let win = builder.build();
    let dummy_titlebar = GtkBox::builder().visible(false).build();
    win.set_titlebar(Some(&dummy_titlebar));

    let root = GtkBox::new(Orientation::Vertical, 0);
    let proxy_icon = Image::from_icon_name("system-software-install");
    proxy_icon.set_pixel_size(16);
    let (titlebar, _) = build_info_titlebar(&win_title, &proxy_icon);
    root.append(&titlebar);

    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("branches-info-content");

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["branches-info-header"])
        .build();
    let icon = Image::from_icon_name("system-software-install");
    icon.set_pixel_size(40);
    icon.set_size_request(40, 40);
    icon.set_valign(Align::Center);
    header.append(&icon);

    let title_col = GtkBox::new(Orientation::Vertical, 2);
    title_col.set_hexpand(true);
    title_col.set_valign(Align::Center);
    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let name_lbl = Label::builder()
        .label(title_name)
        .halign(Align::Start)
        .hexpand(true)
        .css_classes(["branches-info-name"])
        .build();
    let size_text = format_size(total_bytes);
    let top_size = Label::builder()
        .label(&size_text)
        .halign(Align::End)
        .css_classes(["branches-info-size-top"])
        .build();
    top_row.append(&name_lbl);
    top_row.append(&top_size);
    let count_text = count.to_string();
    let sub_lbl = Label::builder()
        .label(tf(
            "branches.info.applications_size_summary",
            &[("size", &size_text), ("count", &count_text)],
        ))
        .halign(Align::Start)
        .css_classes(["branches-info-modified-top"])
        .build();
    title_col.append(&top_row);
    title_col.append(&sub_lbl);
    header.append(&title_col);
    outer.append(&header);

    outer.append(&build_divider());
    let (gen_sec, gen_body) = build_collapsible_section(t("branches.info.section_general"), true);
    let grid = Grid::builder().row_spacing(4).column_spacing(8).build();
    let mut row = 0;
    attach_kv_row(
        &grid,
        &mut row,
        t("branches.info.field_kind"),
        t("branches.info.kind_applications_folder"),
    );
    attach_kv_row(
        &grid,
        &mut row,
        t("branches.info.field_where"),
        "/usr/share/applications",
    );
    gen_body.append(&grid);
    outer.append(&gen_sec);

    let scroll = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_width(INFO_WINDOW_WIDTH)
        .max_content_width(INFO_WINDOW_WIDTH)
        .propagate_natural_width(true)
        .vexpand(true)
        .child(&outer)
        .build();
    root.append(&scroll);
    win.set_child(Some(&root));
    win.present();
}

fn show_get_info_impl(
    app: Option<&gtk4::Application>,
    initial_path: PathBuf,
    on_changed: Rc<dyn Fn()>,
) {
    if initial_path == Path::new("@applications") {
        show_applications_info_window(app);
        return;
    }
    let Some(item) = FileItem::from_path(&initial_path) else {
        return;
    };

    let current_path = Rc::new(RefCell::new(initial_path.clone()));
    let es = is_spanish_locale();
    let win_title = tf("branches.info.window_title", &[("name", &item.name)]);
    let default_height = if item.is_dir { 720 } else { 630 };

    let mut builder = Window::builder()
        .default_width(INFO_WINDOW_WIDTH)
        .default_height(default_height)
        .title(&win_title)
        .decorated(true)
        .resizable(true)
        .css_classes(["branches-info-window"]);
    if let Some(a) = app {
        builder = builder.application(a);
    }
    let win = builder.build();
    let dummy_titlebar = GtkBox::builder().visible(false).build();
    win.set_titlebar(Some(&dummy_titlebar));

    let root = GtkBox::new(Orientation::Vertical, 0);

    // 0. Barra de título estilo macOS (semáforo + ícono proxy + "Información de ...")
    let proxy_icon = crate::views::create_item_image(&item, 16, None);
    proxy_icon.set_size_request(16, 16);
    let (titlebar, titlebar_lbl) = build_info_titlebar(&win_title, &proxy_icon);
    root.append(&titlebar);

    let outer = GtkBox::new(Orientation::Vertical, 0);
    outer.add_css_class("branches-info-content");

    // 1. Cabecera superior (Icono + Nombre + Tamaño a la derecha + Fecha de modificación + Etiquetas)
    let summary_wrap = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(8)
        .css_classes(["branches-info-header-wrap"])
        .build();

    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .css_classes(["branches-info-header"])
        .build();
    let header_icon = crate::views::create_item_image(&item, 40, Some("branches-info-thumb"));
    header_icon.set_size_request(40, 40);
    header_icon.set_valign(Align::Center);
    header.append(&header_icon);

    let title_col = GtkBox::new(Orientation::Vertical, 2);
    title_col.set_hexpand(true);
    title_col.set_valign(Align::Center);

    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let name_lbl = Label::builder()
        .label(&item.name)
        .halign(Align::Start)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-info-name"])
        .build();
    let size_top_lbl = Label::builder()
        .label(if item.is_dir {
            "…"
        } else {
            &item.size_str
        })
        .halign(Align::End)
        .css_classes(["branches-info-size-top"])
        .build();
    top_row.append(&name_lbl);
    top_row.append(&size_top_lbl);

    let modified_formatted = format_info_datetime(item.modified);
    let modified_top_lbl = Label::builder()
        .label(tf(
            "branches.info.modified_prefix",
            &[("date", &modified_formatted)],
        ))
        .halign(Align::Start)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-info-modified-top"])
        .build();

    title_col.append(&top_row);
    title_col.append(&modified_top_lbl);
    header.append(&title_col);
    summary_wrap.append(&header);

    // Caja de etiquetas estilo macOS ("Agregar etiquetas...") con chips + selector popover
    let tags_frame = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .css_classes(["branches-info-tags-box", "malus-field"])
        .build();

    let chips_flow = FlowBox::builder()
        .selection_mode(SelectionMode::None)
        .row_spacing(4)
        .column_spacing(4)
        .homogeneous(false)
        .build();
    tags_frame.append(&chips_flow);

    let tags_input_row = GtkBox::new(Orientation::Horizontal, 4);
    let tags_entry = Entry::builder()
        .placeholder_text(t("branches.info.add_tags_placeholder"))
        .has_frame(false)
        .hexpand(true)
        .css_classes(["branches-info-tags-entry"])
        .build();

    let tag_picker_btn = Button::builder()
        .icon_name("tag-symbolic")
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(t("branches.info.section_tags"))
        .css_classes(["branches-info-tag-picker-btn"])
        .build();

    tags_input_row.append(&tags_entry);
    tags_input_row.append(&tag_picker_btn);
    tags_frame.append(&tags_input_row);

    let populate_tag_chips: Rc<dyn Fn()> = {
        let chips_c = chips_flow.clone();
        let path_c = current_path.clone();
        let cb_changed = on_changed.clone();
        Rc::new(move || {
            while let Some(ch) = chips_c.first_child() {
                chips_c.remove(&ch);
            }
            let Ok(conn) = crate::db::open_db() else {
                chips_c.set_visible(false);
                return;
            };
            let p_now = path_c.borrow().clone();
            let tags = crate::db::get_file_tags(&conn, &p_now);
            chips_c.set_visible(!tags.is_empty());
            for (tag_id, _) in tags {
                let chip = GtkBox::new(Orientation::Horizontal, 4);
                chip.add_css_class("branches-gallery-tag-chip");

                let meta = crate::db::get_tag_metadata(&conn, &tag_id, es);
                let dot = crate::sidebar::create_cairo_tag_dot(&meta.color_id, 8);
                dot.set_valign(Align::Center);
                chip.append(&dot);

                chip.append(
                    &Label::builder()
                        .label(&meta.label)
                        .css_classes(["branches-gallery-tag-chip-label"])
                        .build(),
                );

                let rm_btn = Button::builder()
                    .label("×")
                    .has_frame(false)
                    .css_classes(["branches-gallery-tag-remove"])
                    .build();
                let path_rm = path_c.clone();
                let tid_rm = tag_id.clone();
                let chip_rm = chip.clone();
                let flow_rm = chips_c.clone();
                let cb_rm = cb_changed.clone();
                rm_btn.connect_clicked(move |_| {
                    let p_cur = path_rm.borrow().clone();
                    if let Ok(c) = crate::db::open_db() {
                        let _ = crate::db::remove_file_tag(&c, &p_cur, &tid_rm);
                    }
                    if let Some(fb_child) = chip_rm.parent() {
                        flow_rm.remove(&fb_child);
                    }
                    if flow_rm.first_child().is_none() {
                        flow_rm.set_visible(false);
                    }
                    cb_rm();
                });
                chip.append(&rm_btn);
                chips_c.insert(&chip, -1);
            }
        })
    };
    populate_tag_chips();

    {
        let path_add = current_path.clone();
        let pop_c = populate_tag_chips.clone();
        let cb_c = on_changed.clone();
        tags_entry.connect_activate(move |e| {
            let raw = e.text().trim().to_string();
            if raw.is_empty() {
                return;
            }
            let p_cur = path_add.borrow().clone();
            if let Ok(conn) = crate::db::open_db() {
                let color = crate::db::tag_definition(&crate::db::canonical_tag_id(&raw))
                    .map(|d| d.color_hex)
                    .unwrap_or("#8e8e93");
                let _ = crate::db::set_file_tag(&conn, &p_cur, &raw, color);
            }
            e.set_text("");
            pop_c();
            cb_c();
        });
    }

    // Popover rápido de etiquetas de color al pulsar el botón de etiqueta
    let tags_popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .build();
    tags_popover.set_parent(&tag_picker_btn);
    let tags_pop_box = GtkBox::new(Orientation::Vertical, 2);
    tags_pop_box.set_margin_top(6);
    tags_pop_box.set_margin_bottom(6);
    tags_pop_box.set_margin_start(6);
    tags_pop_box.set_margin_end(6);

    let dots_row = GtkBox::new(Orientation::Horizontal, 6);
    dots_row.set_halign(Align::Center);
    for def in crate::db::TAG_CATALOG.iter() {
        let btn = Button::builder()
            .has_frame(false)
            .tooltip_text(def.label())
            .css_classes([
                "branches-context-tag-btn",
                &format!("branches-tag-color-{}", def.id),
            ])
            .build();
        let p_tag = current_path.clone();
        let tid = def.id.to_string();
        let pop_chips = populate_tag_chips.clone();
        let cb_tag = on_changed.clone();
        btn.connect_clicked(move |_| {
            let p_cur = p_tag.borrow().clone();
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::toggle_file_tag(&conn, &p_cur, &tid);
            }
            pop_chips();
            cb_tag();
        });
        dots_row.append(&btn);
    }
    tags_pop_box.append(&dots_row);

    let clear_tags_btn = Button::builder()
        .label(t("branches.menu.clear_tags"))
        .has_frame(false)
        .css_classes(["popover-menu-item"])
        .build();
    {
        let p_clr = current_path.clone();
        let pop_chips = populate_tag_chips.clone();
        let cb_clr = on_changed.clone();
        let pop_ref = tags_popover.clone();
        clear_tags_btn.connect_clicked(move |_| {
            let p_cur = p_clr.borrow().clone();
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::clear_file_tags(&conn, &p_cur);
            }
            pop_chips();
            cb_clr();
            pop_ref.popdown();
        });
    }
    tags_pop_box.append(&clear_tags_btn);
    malus_de_ui::popover::set_content(&tags_popover, &tags_pop_box);

    {
        let pop_open = tags_popover.clone();
        tag_picker_btn.connect_clicked(move |_| {
            pop_open.popup();
        });
    }

    summary_wrap.append(&tags_frame);
    outer.append(&summary_wrap);

    // 2. Sección General: (expandida por defecto)
    outer.append(&build_divider());
    let (gen_sec, gen_body) = build_collapsible_section(t("branches.info.section_general"), true);

    let gen_grid = Grid::builder()
        .row_spacing(4)
        .column_spacing(8)
        .css_classes(["branches-info-grid"])
        .build();
    let mut g_row = 0;

    attach_kv_row(&gen_grid, &mut g_row, t("branches.info.field_kind"), &item.kind_str);

    let initial_size_detail = if item.is_dir {
        t("branches.info.calculating_size").to_string()
    } else {
        let disk_bytes = fs::symlink_metadata(&initial_path)
            .map(|m| metadata_disk_bytes(&m))
            .unwrap_or(item.size);
        let bytes_str = format_bytes_with_commas(item.size);
        let disk_str = format_size(disk_bytes);
        tf(
            "branches.info.size_bytes_on_disk",
            &[("bytes", &bytes_str), ("disk", &disk_str)],
        )
    };
    let size_detail_lbl = attach_kv_row(
        &gen_grid,
        &mut g_row,
        t("branches.info.field_size"),
        &initial_size_detail,
    );

    let where_breadcrumbs = format_where_breadcrumbs(&initial_path);
    attach_kv_row(
        &gen_grid,
        &mut g_row,
        t("branches.info.field_where"),
        &where_breadcrumbs,
    );

    let created_str = format_info_datetime(item.created);
    attach_kv_row(
        &gen_grid,
        &mut g_row,
        t("branches.info.field_created"),
        &created_str,
    );
    attach_kv_row(
        &gen_grid,
        &mut g_row,
        t("branches.info.field_modified"),
        &modified_formatted,
    );

    if item.is_symlink {
        if let Ok(target) = fs::read_link(&initial_path) {
            attach_kv_row(
                &gen_grid,
                &mut g_row,
                t("branches.info.field_original"),
                &target.to_string_lossy(),
            );
        }
    }

    // Checkboxes estilo macOS alineados en la columna de valores
    let checks_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .margin_top(6)
        .css_classes(["branches-info-checks"])
        .build();

    let first_chk_attr = if item.is_dir {
        "xattr::user.malus.shared_folder"
    } else {
        "xattr::user.malus.stationery"
    };
    let first_chk = CheckButton::with_label(if item.is_dir {
        t("branches.info.checkbox_shared_folder")
    } else {
        t("branches.info.checkbox_stationery")
    });
    first_chk.set_active(read_xattr_bool(&initial_path, first_chk_attr));
    {
        let p_ref = current_path.clone();
        first_chk.connect_toggled(move |cb| {
            let p_cur = p_ref.borrow().clone();
            write_xattr_bool(&p_cur, first_chk_attr, cb.is_active());
        });
    }
    checks_box.append(&first_chk);

    let locked_chk = CheckButton::with_label(t("branches.info.checkbox_locked"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::symlink_metadata(&initial_path) {
            let is_readonly = (meta.permissions().mode() & 0o200) == 0;
            locked_chk.set_active(is_readonly);
            let p_ref = current_path.clone();
            locked_chk.connect_toggled(move |cb| {
                let p_cur = p_ref.borrow().clone();
                if let Ok(m) = fs::symlink_metadata(&p_cur) {
                    let mut mode = m.permissions().mode();
                    if cb.is_active() {
                        mode &= !0o222;
                    } else {
                        mode |= 0o200;
                    }
                    let _ = fs::set_permissions(&p_cur, fs::Permissions::from_mode(mode));
                }
            });
        }
    }
    checks_box.append(&locked_chk);
    gen_grid.attach(&checks_box, 1, g_row, 1, 1);

    gen_body.append(&gen_grid);
    outer.append(&gen_sec);

    // Cálculo asíncrono de tamaño real + tamaño en disco para carpetas
    let cancel_stats = Arc::new(AtomicBool::new(false));
    let more_items_val_holder: Rc<RefCell<Option<Label>>> = Rc::new(RefCell::new(None));
    if item.is_dir {
        let cancel_worker = cancel_stats.clone();
        let dir_path = initial_path.clone();
        let (tx, rx) = mpsc::channel::<DirStats>();
        std::thread::spawn(move || {
            if let Some(stats) = compute_dir_stats_cancellable(&dir_path, &cancel_worker) {
                let _ = tx.send(stats);
            }
        });
        let size_top_ref = size_top_lbl.clone();
        let size_det_ref = size_detail_lbl.clone();
        let more_items_ref = more_items_val_holder.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            match rx.try_recv() {
                Ok(stats) => {
                    let compact_size = format_size(stats.total_bytes);
                    let bytes_str = format_bytes_with_commas(stats.total_bytes);
                    let disk_str = format_size(stats.disk_bytes);
                    let count_str = stats.item_count.to_string();
                    size_top_ref.set_label(&compact_size);
                    let detail = tf(
                        "branches.info.folder_size_bytes_on_disk",
                        &[
                            ("bytes", &bytes_str),
                            ("disk", &disk_str),
                            ("count", &count_str),
                        ],
                    );
                    size_det_ref.set_label(&detail);
                    if let Some(ref lbl) = *more_items_ref.borrow() {
                        lbl.set_label(&count_str);
                    }
                    glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }

    let cancel_on_close = cancel_stats;
    win.connect_close_request(move |_| {
        cancel_on_close.store(true, Ordering::Relaxed);
        glib::Propagation::Proceed
    });

    // 3. Sección Más información: (contraída por defecto)
    outer.append(&build_divider());
    let (more_sec, more_body) =
        build_collapsible_section(t("branches.info.section_more_info"), false);
    let more_grid = Grid::builder()
        .row_spacing(4)
        .column_spacing(8)
        .css_classes(["branches-info-grid"])
        .build();
    let mut m_row = 0;

    let img_dimensions = if !item.is_dir {
        gdk_pixbuf::Pixbuf::file_info(&initial_path)
            .map(|(_fmt, w, h)| (w, h))
            .filter(|&(w, h)| w > 0 && h > 0)
    } else {
        None
    };
    if let Some((iw, ih)) = img_dimensions {
        attach_kv_row(
            &more_grid,
            &mut m_row,
            t("branches.info.field_dimensions"),
            &format!("{iw} × {ih}"),
        );
    }

    let accessed_str = format_info_datetime(item.accessed);
    attach_kv_row(
        &more_grid,
        &mut m_row,
        t("branches.info.field_last_opened"),
        &accessed_str,
    );

    if item.is_dir {
        let items_lbl = attach_kv_row(&more_grid, &mut m_row, t("branches.info.field_items"), "…");
        *more_items_val_holder.borrow_mut() = Some(items_lbl);
    } else {
        let gfile = gio::File::for_path(&initial_path);
        if let Some(ct) = gfile
            .query_info(
                "standard::content-type",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|fi| fi.content_type())
        {
            attach_kv_row(
                &more_grid,
                &mut m_row,
                t("branches.info.field_mime_type"),
                ct.as_str(),
            );
        }
    }
    more_body.append(&more_grid);
    outer.append(&more_sec);

    // 4. Sección Nombre y extensión: (contraída por defecto)
    outer.append(&build_divider());
    let (name_sec, name_body) =
        build_collapsible_section(t("branches.info.section_name_extension"), false);
    let rename_entry = Entry::builder()
        .text(&item.name)
        .hexpand(true)
        .css_classes(["branches-info-entry"])
        .build();
    let rename_err = Label::builder()
        .halign(Align::Start)
        .wrap(true)
        .visible(false)
        .css_classes(["error", "branches-info-small-note"])
        .build();

    let commit_rename: Rc<dyn Fn(&Entry)> = {
        let cur_path_ref = current_path.clone();
        let win_ref = win.clone();
        let title_lbl_ref = titlebar_lbl.clone();
        let name_lbl_ref = name_lbl.clone();
        let err_ref = rename_err.clone();
        let cb_ref = on_changed.clone();
        Rc::new(move |entry: &Entry| {
            let new_name = entry.text().trim().to_string();
            let old_path = cur_path_ref.borrow().clone();
            let old_name = old_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if new_name.is_empty() || new_name == old_name {
                err_ref.set_visible(false);
                return;
            }
            let apply_rename = {
                let cur_path_r = cur_path_ref.clone();
                let win_r = win_ref.clone();
                let title_lbl_r = title_lbl_ref.clone();
                let name_lbl_r = name_lbl_ref.clone();
                let err_r = err_ref.clone();
                let cb_r = cb_ref.clone();
                move |old_p: PathBuf, target_name: String| match crate::operations::rename_item(
                    &old_p,
                    &target_name,
                ) {
                    Ok(new_path) => {
                        *cur_path_r.borrow_mut() = new_path;
                        let new_win_title =
                            tf("branches.info.window_title", &[("name", &target_name)]);
                        win_r.set_title(Some(&new_win_title));
                        title_lbl_r.set_label(&new_win_title);
                        name_lbl_r.set_label(&target_name);
                        err_r.set_visible(false);
                        cb_r();
                    }
                    Err(e) => {
                        err_r.set_label(&e);
                        err_r.set_visible(true);
                    }
                }
            };

            let cfg = malus_de_common::config::BranchesConfig::load();
            if cfg.warn_before_changing_extension {
                if let Some((old_ext, new_ext_opt)) = crate::operations::detect_extension_change(
                    &old_name,
                    &new_name,
                    old_path.is_dir(),
                ) {
                    let es = malus_de_common::is_spanish_locale();
                    let (msg, keep_btn, use_btn) = match new_ext_opt {
                        Some(ref new_ext) => {
                            if es {
                                (
                                    format!("¿Seguro que quieres cambiar la extensión de «.{old_ext}» a «.{new_ext}»?"),
                                    format!("Conservar .{old_ext}"),
                                    format!("Usar .{new_ext}"),
                                )
                            } else {
                                (
                                    format!("Are you sure you want to change the extension from \".{old_ext}\" to \".{new_ext}\"?"),
                                    format!("Keep .{old_ext}"),
                                    format!("Use .{new_ext}"),
                                )
                            }
                        }
                        None => {
                            if es {
                                (
                                    format!("¿Seguro que quieres eliminar la extensión «.{old_ext}»?"),
                                    format!("Conservar .{old_ext}"),
                                    "Eliminar extensión".to_string(),
                                )
                            } else {
                                (
                                    format!("Are you sure you want to remove the extension \".{old_ext}\"?"),
                                    format!("Keep .{old_ext}"),
                                    "Remove Extension".to_string(),
                                )
                            }
                        }
                    };
                    let detail = if es {
                        "Si realizas este cambio, es posible que el archivo se abra con una aplicación distinta."
                    } else {
                        "If you make this change, your document may open in a different application."
                    };
                    let dialog = gtk4::AlertDialog::builder()
                        .modal(true)
                        .message(&msg)
                        .detail(detail)
                        .buttons([keep_btn.as_str(), use_btn.as_str()])
                        .cancel_button(0)
                        .default_button(1)
                        .build();
                    let entry_revert = entry.clone();
                    let old_name_revert = old_name.clone();
                    let old_p = old_path.clone();
                    let target_nm = new_name.clone();
                    dialog.choose(
                        Some(&win_ref),
                        gio::Cancellable::NONE,
                        move |res| {
                            if res == Ok(1) {
                                apply_rename(old_p, target_nm);
                            } else {
                                entry_revert.set_text(&old_name_revert);
                            }
                        },
                    );
                    return;
                }
            }
            apply_rename(old_path, new_name);
        })
    };
    {
        let commit_act = commit_rename.clone();
        rename_entry.connect_activate(move |e| commit_act(e));
    }
    {
        let focus = EventControllerFocus::new();
        let entry_ref = rename_entry.clone();
        let commit_leave = commit_rename;
        focus.connect_leave(move |_| commit_leave(&entry_ref));
        rename_entry.add_controller(focus);
    }

    name_body.append(&rename_entry);
    name_body.append(&rename_err);

    if !item.is_dir && initial_path.extension().is_some() {
        let hide_ext_chk = CheckButton::with_label(t("branches.info.hide_extension"));
        hide_ext_chk.set_active(read_xattr_bool(
            &initial_path,
            "xattr::user.malus.hide_extension",
        ));
        let p_ref = current_path.clone();
        hide_ext_chk.connect_toggled(move |cb| {
            let p_cur = p_ref.borrow().clone();
            write_xattr_bool(&p_cur, "xattr::user.malus.hide_extension", cb.is_active());
        });
        name_body.append(&hide_ext_chk);
    }
    outer.append(&name_sec);

    // 5. Sección Comentarios: (contraída por defecto)
    outer.append(&build_divider());
    let (comm_sec, comm_body) =
        build_collapsible_section(t("branches.info.section_comments"), false);
    let comm_view = TextView::builder()
        .wrap_mode(gtk4::WrapMode::WordChar)
        .accepts_tab(false)
        .css_classes(["branches-info-comments-view"])
        .build();
    let initial_comment = crate::db::open_db()
        .map(|c| crate::db::get_file_comment(&c, &initial_path))
        .unwrap_or_default();
    comm_view.buffer().set_text(&initial_comment);
    {
        let p_ref = current_path.clone();
        comm_view.buffer().connect_changed(move |buf| {
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            let p_cur = p_ref.borrow().clone();
            if let Ok(conn) = crate::db::open_db() {
                let _ = crate::db::set_file_comment(&conn, &p_cur, &text);
            }
        });
    }
    let comm_scroll = ScrolledWindow::builder()
        .min_content_height(58)
        .max_content_height(110)
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .css_classes(["branches-info-comments-scroll", "malus-field"])
        .child(&comm_view)
        .build();
    comm_body.append(&comm_scroll);
    outer.append(&comm_sec);

    // 6. Sección Abrir con: (solo para archivos, contraída por defecto)
    if !item.is_dir {
        outer.append(&build_divider());
        let (ow_sec, ow_body) =
            build_collapsible_section(t("branches.info.section_open_with"), false);
        let gfile = gio::File::for_path(&initial_path);
        let ctype = gfile
            .query_info(
                "standard::content-type",
                gio::FileQueryInfoFlags::NONE,
                gio::Cancellable::NONE,
            )
            .ok()
            .and_then(|fi| fi.content_type())
            .map(|s| s.to_string())
            .unwrap_or_default();
        let apps = if ctype.is_empty() {
            Vec::new()
        } else {
            gio::AppInfo::all_for_type(&ctype)
        };
        if !apps.is_empty() {
            let default_app = gio::AppInfo::default_for_type(&ctype, false);
            let names: Vec<String> = apps.iter().map(|a| a.display_name().to_string()).collect();
            let model = StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
            let dropdown = DropDown::new(Some(model), None::<gtk4::Expression>);
            malus_de_ui::dropdown::style(&dropdown);
            dropdown.set_hexpand(true);
            if let Some(ref def) = default_app {
                if let Some(pos) = apps.iter().position(|a| a.equal(def)) {
                    dropdown.set_selected(pos as u32);
                }
            }
            ow_body.append(&dropdown);

            let hint = Label::builder()
                .label(t("branches.info.open_with_hint"))
                .halign(Align::Center)
                .justify(gtk4::Justification::Center)
                .wrap(true)
                .css_classes(["branches-info-small-note"])
                .build();
            ow_body.append(&hint);

            let apps_rc = Rc::new(apps);
            let change_all_btn = Button::builder()
                .label(t("branches.info.change_all"))
                .halign(Align::Center)
                .css_classes(["branches-info-pill-btn"])
                .build();
            let status_app = Label::builder()
                .halign(Align::Center)
                .visible(false)
                .css_classes(["branches-info-small-note"])
                .build();
            let dd_ref = dropdown.clone();
            let apps_clone = apps_rc;
            let ctype_str = ctype;
            let status_ref = status_app.clone();
            change_all_btn.connect_clicked(move |_| {
                let idx = dd_ref.selected() as usize;
                if let Some(app_info) = apps_clone.get(idx) {
                    if app_info.set_as_default_for_type(&ctype_str).is_ok() {
                        status_ref.set_label(t("branches.info.default_app_updated"));
                        status_ref.set_visible(true);
                    }
                }
            });
            ow_body.append(&change_all_btn);
            ow_body.append(&status_app);
        } else {
            let none_lbl = Label::builder()
                .label("—")
                .halign(Align::Start)
                .css_classes(["branches-info-small-note"])
                .build();
            ow_body.append(&none_lbl);
        }
        outer.append(&ow_sec);
    }

    // 7. Sección Vista previa: (expandida por defecto)
    outer.append(&build_divider());
    let (prev_sec, prev_body) =
        build_collapsible_section(t("branches.info.section_preview"), true);
    let preview_stage = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["branches-info-preview-stage"])
        .build();

    let mut folder_preview_img: Option<Image> = None;
    if item.is_dir {
        let big_folder = crate::views::create_item_image(&item, 128, None);
        big_folder.set_size_request(128, 128);
        big_folder.set_halign(Align::Center);
        big_folder.add_css_class("branches-info-preview-icon");
        preview_stage.append(&big_folder);
        folder_preview_img = Some(big_folder);
    } else if img_dimensions.is_some() {
        if let Ok(pixbuf) = gdk_pixbuf::Pixbuf::from_file_at_scale(&initial_path, 520, 400, true) {
            let tex = gdk::Texture::for_pixbuf(&pixbuf);
            let pw = pixbuf.width() as f64;
            let ph = pixbuf.height() as f64;
            let scale = (264.0 / pw).min(200.0 / ph).min(1.0);
            let disp_w = (pw * scale).round().max(48.0) as i32;
            let disp_h = (ph * scale).round().max(48.0) as i32;
            let pic = Picture::for_paintable(&tex);
            pic.set_can_shrink(true);
            pic.set_size_request(disp_w, disp_h);
            pic.set_halign(Align::Center);
            pic.add_css_class("branches-info-preview-image");
            preview_stage.append(&pic);
        } else {
            let big_icon = crate::views::create_item_image(&item, 116, None);
            big_icon.set_size_request(116, 116);
            big_icon.add_css_class("branches-info-preview-icon");
            preview_stage.append(&big_icon);
        }
    } else {
        let big_icon = crate::views::create_item_image(&item, 116, None);
        big_icon.set_size_request(116, 116);
        big_icon.set_halign(Align::Center);
        big_icon.add_css_class("branches-info-preview-icon");
        preview_stage.append(&big_icon);
    }
    prev_body.append(&preview_stage);
    outer.append(&prev_sec);

    // 8. Personalización de carpeta (Color + Glifo) — SOLO para carpetas, expandida por defecto
    if item.is_dir {
        outer.append(&build_divider());
        let (cust_sec, cust_body) =
            build_collapsible_section(t("branches.info.section_customize_folder"), true);

        let initial_style =
            folder_icon::get_folder_custom_style(&initial_path).unwrap_or_default();
        let style_state = Rc::new(RefCell::new(initial_style.clone()));
        let selected_color_cell = Rc::new(RefCell::new(initial_style.color_hex.clone()));

        let default_glyph_name = item
            .gicon
            .downcast_ref::<gio::ThemedIcon>()
            .and_then(|ti| ti.names().into_iter().next())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "folder".to_string());

        let color_hdr = GtkBox::new(Orientation::Horizontal, 6);
        let color_lbl = Label::builder()
            .label(t("branches.info.folder_color_label"))
            .halign(Align::Start)
            .hexpand(true)
            .css_classes(["branches-info-sublabel"])
            .build();
        let reset_btn = Button::builder()
            .label(t("branches.info.folder_reset_style"))
            .has_frame(false)
            .sensitive(!initial_style.is_empty())
            .css_classes(["branches-info-reset-btn"])
            .build();
        color_hdr.append(&color_lbl);
        color_hdr.append(&reset_btn);
        cust_body.append(&color_hdr);

        let swatches_row = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .spacing(4)
            .halign(Align::Center)
            .css_classes(["branches-info-color-row"])
            .build();
        let swatch_areas: Rc<RefCell<Vec<DrawingArea>>> = Rc::new(RefCell::new(Vec::new()));
        let glyph_entries: Rc<RefCell<Vec<(String, Button, Image)>>> =
            Rc::new(RefCell::new(Vec::new()));

        let apply_folder_style: Rc<dyn Fn()> = {
            let p_ref = current_path.clone();
            let st_ref = style_state.clone();
            let sel_col_ref = selected_color_cell.clone();
            let gicon_ref = item.gicon.clone();
            let proxy_ref = proxy_icon.clone();
            let hdr_ref = header_icon.clone();
            let big_ref = folder_preview_img.clone();
            let areas_ref = swatch_areas.clone();
            let glyphs_ref = glyph_entries.clone();
            let reset_ref = reset_btn.clone();
            let def_glyph = default_glyph_name.clone();
            let cb_ref = on_changed.clone();
            Rc::new(move || {
                let st = st_ref.borrow().clone();
                let p_cur = p_ref.borrow().clone();
                let _ = folder_icon::set_folder_custom_style(
                    &p_cur,
                    if st.is_empty() { None } else { Some(st.clone()) },
                );
                *sel_col_ref.borrow_mut() = st.color_hex.clone();

                apply_folder_preview_image(&proxy_ref, &gicon_ref, &st, 16);
                apply_folder_preview_image(&hdr_ref, &gicon_ref, &st, 40);
                if let Some(ref big) = big_ref {
                    apply_folder_preview_image(big, &gicon_ref, &st, 128);
                }

                for area in areas_ref.borrow().iter() {
                    area.queue_draw();
                }

                let active_glyph = st.glyph_icon.as_deref().unwrap_or(def_glyph.as_str());
                let is_dark = libadwaita::StyleManager::default().is_dark();
                let idle_hex = if is_dark { "#e5e5ea" } else { "#2c2c2e" };
                let (ar, ag, ab) = malus_de_common::config::load_accent_color();
                let accent_hex = format!(
                    "#{:02x}{:02x}{:02x}",
                    (ar.clamp(0.0, 1.0) * 255.0).round() as u8,
                    (ag.clamp(0.0, 1.0) * 255.0).round() as u8,
                    (ab.clamp(0.0, 1.0) * 255.0).round() as u8,
                );
                let active_hex = st.color_hex.as_deref().unwrap_or(&accent_hex);

                for (g_name, btn, img) in glyphs_ref.borrow().iter() {
                    let is_active = g_name == active_glyph;
                    let glyph_hex = if is_active { active_hex } else { idle_hex };
                    if let Some(tex) =
                        folder_icon::standalone_folder_glyph_texture(g_name, glyph_hex, 18)
                    {
                        img.set_paintable(Some(&tex));
                        img.set_pixel_size(18);
                    }
                    if is_active {
                        btn.add_css_class("active");
                    } else {
                        btn.remove_css_class("active");
                    }
                }
                reset_ref.set_sensitive(!st.is_empty());
                cb_ref();
            })
        };

        // Botón "Predeterminado"
        {
            let (btn, area) = create_color_swatch_button(
                None,
                false,
                t("branches.info.folder_color_default"),
                selected_color_cell.clone(),
            );
            let st_c = style_state.clone();
            let apply_c = apply_folder_style.clone();
            btn.connect_clicked(move |_| {
                st_c.borrow_mut().color_hex = None;
                apply_c();
            });
            swatch_areas.borrow_mut().push(area);
            swatches_row.append(&btn);
        }

        // 9 colores predefinidos
        for &(hex, lbl_es, lbl_en) in FOLDER_COLOR_PRESETS {
            let (btn, area) = create_color_swatch_button(
                Some(hex),
                false,
                if es { lbl_es } else { lbl_en },
                selected_color_cell.clone(),
            );
            let st_c = style_state.clone();
            let apply_c = apply_folder_style.clone();
            let hex_s = hex.to_string();
            btn.connect_clicked(move |_| {
                st_c.borrow_mut().color_hex = Some(hex_s.clone());
                apply_c();
            });
            swatch_areas.borrow_mut().push(area);
            swatches_row.append(&btn);
        }

        // Selector de color personalizado (ColorDialog)
        {
            let (btn, area) = create_color_swatch_button(
                None,
                true,
                t("branches.info.folder_color_custom"),
                selected_color_cell.clone(),
            );
            let win_c = win.clone();
            let st_c = style_state.clone();
            let apply_c = apply_folder_style.clone();
            btn.connect_clicked(move |_| {
                let dialog = ColorDialog::builder().with_alpha(false).build();
                let (r, g, b) = st_c
                    .borrow()
                    .color_hex
                    .as_deref()
                    .map(parse_hex_rgb)
                    .unwrap_or_else(malus_de_common::config::load_folder_tint_rgb);
                let init_rgba = gdk::RGBA::new(r as f32, g as f32, b as f32, 1.0);
                let st_res = st_c.clone();
                let apply_res = apply_c.clone();
                dialog.choose_rgba(
                    Some(&win_c),
                    Some(&init_rgba),
                    gio::Cancellable::NONE,
                    move |res| {
                        if let Ok(rgba) = res {
                            let hex = format!(
                                "#{:02x}{:02x}{:02x}",
                                (rgba.red().clamp(0.0, 1.0) * 255.0).round() as u8,
                                (rgba.green().clamp(0.0, 1.0) * 255.0).round() as u8,
                                (rgba.blue().clamp(0.0, 1.0) * 255.0).round() as u8,
                            );
                            st_res.borrow_mut().color_hex = Some(hex);
                            apply_res();
                        }
                    },
                );
            });
            swatch_areas.borrow_mut().push(area);
            swatches_row.append(&btn);
        }
        cust_body.append(&swatches_row);

        // Cuadrícula de glifos de carpeta
        let glyph_lbl = Label::builder()
            .label(t("branches.info.folder_glyph_label"))
            .halign(Align::Start)
            .margin_top(4)
            .css_classes(["branches-info-sublabel"])
            .build();
        cust_body.append(&glyph_lbl);

        let glyph_flow = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .min_children_per_line(6)
            .max_children_per_line(6)
            .row_spacing(4)
            .column_spacing(4)
            .homogeneous(true)
            .css_classes(["branches-info-glyph-grid"])
            .build();

        let active_initial_glyph = initial_style
            .glyph_icon
            .as_deref()
            .unwrap_or(default_glyph_name.as_str());
        let is_dark_init = libadwaita::StyleManager::default().is_dark();
        let idle_hex_init = if is_dark_init { "#e5e5ea" } else { "#2c2c2e" };
        let (ar0, ag0, ab0) = malus_de_common::config::load_accent_color();
        let accent_hex_init = format!(
            "#{:02x}{:02x}{:02x}",
            (ar0.clamp(0.0, 1.0) * 255.0).round() as u8,
            (ag0.clamp(0.0, 1.0) * 255.0).round() as u8,
            (ab0.clamp(0.0, 1.0) * 255.0).round() as u8,
        );
        let active_hex_init = initial_style
            .color_hex
            .as_deref()
            .unwrap_or(&accent_hex_init);

        for &(icon_name, lbl_es, lbl_en) in FOLDER_GLYPH_CATALOG {
            let is_active = icon_name == active_initial_glyph;
            let glyph_hex = if is_active {
                active_hex_init
            } else {
                idle_hex_init
            };
            let img = Image::new();
            if let Some(tex) =
                folder_icon::standalone_folder_glyph_texture(icon_name, glyph_hex, 18)
            {
                img.set_paintable(Some(&tex));
            } else {
                img.set_icon_name(Some(icon_name));
            }
            img.set_pixel_size(18);
            img.set_size_request(18, 18);

            let btn = Button::builder()
                .child(&img)
                .has_frame(false)
                .tooltip_text(if es { lbl_es } else { lbl_en })
                .css_classes(["branches-info-glyph-btn"])
                .build();
            if is_active {
                btn.add_css_class("active");
            }

            let st_c = style_state.clone();
            let apply_c = apply_folder_style.clone();
            let g_name = icon_name.to_string();
            let def_g = default_glyph_name.clone();
            btn.connect_clicked(move |_| {
                st_c.borrow_mut().glyph_icon = if g_name == def_g {
                    None
                } else {
                    Some(g_name.clone())
                };
                apply_c();
            });

            glyph_entries
                .borrow_mut()
                .push((icon_name.to_string(), btn.clone(), img));
            glyph_flow.insert(&btn, -1);
        }
        cust_body.append(&glyph_flow);

        // Re-tintar glifos si cambia el tema claro/oscuro con la ventana abierta
        {
            let glyphs_theme = glyph_entries.clone();
            let st_theme = style_state.clone();
            let def_theme = default_glyph_name.clone();
            let win_weak = win.downgrade();
            libadwaita::StyleManager::default().connect_dark_notify(move |sm| {
                if win_weak.upgrade().is_none() {
                    return;
                }
                let st = st_theme.borrow();
                let active_glyph = st.glyph_icon.as_deref().unwrap_or(def_theme.as_str());
                let idle_hex = if sm.is_dark() { "#e5e5ea" } else { "#2c2c2e" };
                let (ar, ag, ab) = malus_de_common::config::load_accent_color();
                let accent_hex = format!(
                    "#{:02x}{:02x}{:02x}",
                    (ar.clamp(0.0, 1.0) * 255.0).round() as u8,
                    (ag.clamp(0.0, 1.0) * 255.0).round() as u8,
                    (ab.clamp(0.0, 1.0) * 255.0).round() as u8,
                );
                let active_hex = st.color_hex.as_deref().unwrap_or(&accent_hex);
                for (g_name, _, img) in glyphs_theme.borrow().iter() {
                    let glyph_hex = if g_name == active_glyph {
                        active_hex
                    } else {
                        idle_hex
                    };
                    if let Some(tex) =
                        folder_icon::standalone_folder_glyph_texture(g_name, glyph_hex, 18)
                    {
                        img.set_paintable(Some(&tex));
                    }
                }
            });
        }

        // Botón Restablecer
        {
            let st_c = style_state.clone();
            let apply_c = apply_folder_style;
            reset_btn.connect_clicked(move |_| {
                *st_c.borrow_mut() = FolderCustomStyle::default();
                apply_c();
            });
        }

        outer.append(&cust_sec);
    }

    // 9. Sección Compartir y permisos: (contraída por defecto)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::symlink_metadata(&initial_path) {
            if !meta.file_type().is_symlink() {
                outer.append(&build_divider());
                let (perm_sec, perm_body) =
                    build_collapsible_section(t("branches.info.section_permissions"), false);

                let mode_cell = Rc::new(RefCell::new(meta.permissions().mode()));
                let mode_str = format!("{:04o}", meta.permissions().mode() & 0o7777);
                let mode_lbl = Label::builder()
                    .label(tf("branches.info.octal_mode", &[("mode", &mode_str)]))
                    .halign(Align::Start)
                    .css_classes(["branches-info-small-note"])
                    .build();

                let pgrid = Grid::builder()
                    .row_spacing(4)
                    .column_spacing(10)
                    .css_classes(["branches-info-perm-grid"])
                    .build();
                let col_headers = [
                    t("branches.info.perm_read"),
                    t("branches.info.perm_write"),
                    t("branches.info.perm_exec"),
                ];
                for (c, h) in col_headers.iter().enumerate() {
                    let lbl = Label::builder()
                        .label(*h)
                        .css_classes(["branches-info-small-note"])
                        .build();
                    pgrid.attach(&lbl, (c + 1) as i32, 0, 1, 1);
                }

                let groups: [(&str, [u32; 3]); 3] = [
                    (t("branches.info.perm_owner"), [0o400, 0o200, 0o100]),
                    (t("branches.info.perm_group"), [0o040, 0o020, 0o010]),
                    (t("branches.info.perm_everyone"), [0o004, 0o002, 0o001]),
                ];
                let perm_err_lbl = Label::builder()
                    .halign(Align::Start)
                    .visible(false)
                    .css_classes(["error", "branches-info-small-note"])
                    .build();

                for (r_idx, (gname, bits)) in groups.iter().enumerate() {
                    let g_lbl = Label::builder()
                        .label(*gname)
                        .halign(Align::Start)
                        .css_classes(["branches-info-val"])
                        .build();
                    pgrid.attach(&g_lbl, 0, (r_idx + 1) as i32, 1, 1);
                    for (c_idx, &bit) in bits.iter().enumerate() {
                        let chk = CheckButton::new();
                        chk.set_active((*mode_cell.borrow() & bit) != 0);
                        chk.set_halign(Align::Center);
                        let p_perm = current_path.clone();
                        let mc = mode_cell.clone();
                        let ml = mode_lbl.clone();
                        let pel = perm_err_lbl.clone();
                        chk.connect_toggled(move |cb| {
                            let mut cur = *mc.borrow();
                            if cb.is_active() {
                                cur |= bit;
                            } else {
                                cur &= !bit;
                            }
                            let p_cur = p_perm.borrow().clone();
                            let perms = fs::Permissions::from_mode(cur);
                            match fs::set_permissions(&p_cur, perms) {
                                Ok(()) => {
                                    *mc.borrow_mut() = cur;
                                    let octal = format!("{:04o}", cur & 0o7777);
                                    ml.set_label(&tf(
                                        "branches.info.octal_mode",
                                        &[("mode", &octal)],
                                    ));
                                    pel.set_visible(false);
                                }
                                Err(e) => {
                                    pel.set_label(&format!("chmod: {}", e));
                                    pel.set_visible(true);
                                }
                            }
                        });
                        pgrid.attach(&chk, (c_idx + 1) as i32, (r_idx + 1) as i32, 1, 1);
                    }
                }
                perm_body.append(&pgrid);
                perm_body.append(&mode_lbl);
                perm_body.append(&perm_err_lbl);
                outer.append(&perm_sec);
            }
        }
    }

    let scrolled = ScrolledWindow::builder()
        .hscrollbar_policy(PolicyType::Never)
        .vscrollbar_policy(PolicyType::Automatic)
        .min_content_width(INFO_WINDOW_WIDTH)
        .max_content_width(INFO_WINDOW_WIDTH)
        .propagate_natural_width(true)
        .vexpand(true)
        .child(&outer)
        .build();
    root.append(&scrolled);
    win.set_child(Some(&root));
    win.present();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_stats_computes_recursive_size_and_respects_cancel() {
        let root = std::env::temp_dir().join("malus_branches_info_stats_test");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.bin"), vec![1u8; 100]).unwrap();
        fs::write(root.join("sub/b.bin"), vec![2u8; 250]).unwrap();

        let cancel = AtomicBool::new(false);
        let stats = compute_dir_stats_cancellable(&root, &cancel).unwrap();
        assert_eq!(stats.total_bytes, 350);
        assert_eq!(stats.item_count, 3); // sub + a.bin + b.bin

        cancel.store(true, Ordering::Relaxed);
        assert!(compute_dir_stats_cancellable(&root, &cancel).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bytes_and_breadcrumb_formatting_match_finder_info() {
        assert_eq!(format_bytes_with_commas(0), "0");
        assert_eq!(format_bytes_with_commas(969_471), "969,471");
        assert_eq!(format_bytes_with_commas(386_444_014), "386,444,014");

        let crumbs = format_where_breadcrumbs(Path::new("/home/cristian/Descargas/archivo.dmg"));
        assert!(crumbs.ends_with(" ▸ home ▸ cristian ▸ Descargas"));
    }
}

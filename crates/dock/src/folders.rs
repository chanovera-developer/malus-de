use gtk4::gdk;
use gtk4::gio;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, EventControllerMotion, FlowBox,
    GestureClick, GestureDrag, Image, Label, Orientation, Overlay, PolicyType, Popover,
    ScrolledWindow, SelectionMode,
};
use malus_de_common::config::{
    DockConfig, DockFolderConfig, DockFolderDisplayAs, DockFolderSortBy, DockFolderViewAs,
    DockPosition,
};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tracing::info;

static STACK_ANIM_ID: AtomicU64 = AtomicU64::new(1);
const STACK_ANIM_MS: u64 = 210;

thread_local! {
    static ACTIVE_OPEN_FOLDER: RefCell<Option<(u64, Rc<dyn Fn()>)>> = const { RefCell::new(None) };
}

/// Cierra con animación inversa la burbuja de carpeta actualmente abierta (si existe).
pub(crate) fn close_open_folder_stack_animated() {
    let cb = ACTIVE_OPEN_FOLDER.with(|cell| cell.borrow().as_ref().map(|(_, f)| f.clone()));
    if let Some(close_fn) = cb {
        close_fn();
    }
}

const MAX_STACK_PREVIEW_ITEMS: usize = 3;
const MAX_BUBBLE_ENTRIES: usize = 120;
const MAX_FAN_ENTRIES: usize = 8;
const GRID_THUMB_PX: i32 = 80;
const LIST_THUMB_PX: i32 = 20;
const FAN_THUMB_PX: i32 = 46;

const IMAGE_THUMB_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "tif", "tiff", "ico",
];

#[derive(Debug, Clone)]
pub(crate) struct FolderEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub modified: u64,
    pub created: u64,
    pub added: u64,
    pub ext_lower: String,
}

fn system_time_secs(t: Option<SystemTime>) -> u64 {
    t.and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(unix)]
fn metadata_ctime_secs(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ctime().max(0) as u64
}

#[cfg(not(unix))]
fn metadata_ctime_secs(meta: &fs::Metadata) -> u64 {
    system_time_secs(meta.modified().ok())
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            IMAGE_THUMB_EXTENSIONS
                .iter()
                .any(|cand| ext.eq_ignore_ascii_case(cand))
        })
}

pub(crate) fn extract_dropped_folders(file_list: &gdk::FileList) -> Vec<PathBuf> {
    file_list
        .files()
        .into_iter()
        .filter_map(|file| file.path())
        .filter(|path| path.is_dir())
        .collect()
}

pub(crate) fn drop_has_folder(target: &gtk4::DropTarget) -> Option<bool> {
    let value = target.value()?;
    let file_list = value.get::<gdk::FileList>().ok()?;
    Some(!extract_dropped_folders(&file_list).is_empty())
}

fn percent_decode_uri_path(raw: &str) -> Option<PathBuf> {
    let stripped = raw.strip_prefix("file://")?;
    let bytes = stripped.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok().map(PathBuf::from)
}

/// Detecta si un comando `malus-de-branches ...` apunta a una carpeta real del sistema
/// (p. ej. al elegir «Añadir al Dock» sobre una carpeta en la barra lateral de Branches).
pub(crate) fn extract_branches_folder_path(command: &str) -> Option<PathBuf> {
    let trimmed = command.trim();
    let rest = trimmed
        .strip_prefix("malus-de-branches ")
        .or_else(|| trimmed.strip_prefix("/usr/local/bin/malus-de-branches "))?
        .trim();
    if rest.is_empty() || rest.starts_with("--") {
        return None;
    }
    let unquoted = rest
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| rest.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(rest);
    let candidate = if unquoted.starts_with("file://") {
        percent_decode_uri_path(unquoted)?
    } else {
        PathBuf::from(unquoted)
    };
    if candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

pub(crate) fn folder_icon_name_for_path(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match name.as_str() {
        "downloads" | "descargas" => "folder-download",
        "documents" | "documentos" => "folder-documents",
        "desktop" | "escritorio" => "user-desktop",
        "pictures" | "imágenes" | "imagenes" => "folder-pictures",
        "music" | "música" | "musica" => "folder-music",
        "videos" | "vídeos" => "folder-videos",
        "public" | "público" | "publico" => "folder-publicshare",
        "templates" | "plantillas" => "folder-templates",
        "projects" | "proyectos" => "folder-projects",
        _ => "folder",
    }
}

pub(crate) fn build_directory_tree_segments(root: &Path, current: &Path) -> Vec<(String, PathBuf)> {
    let root_label = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let mut segments = vec![(root_label, root.to_path_buf())];

    if let Ok(rel) = current.strip_prefix(root) {
        let mut acc = root.to_path_buf();
        for comp in rel.components() {
            let part = comp.as_os_str().to_string_lossy().into_owned();
            if part.is_empty() || part == "." {
                continue;
            }
            acc.push(&part);
            segments.push((part, acc.clone()));
        }
    }
    segments
}

pub(crate) fn sort_folder_entries(entries: &mut [FolderEntry], sort_by: DockFolderSortBy) {
    entries.sort_by(|a, b| match sort_by {
        DockFolderSortBy::Name => cmp_ascii_ci(&a.name, &b.name),
        DockFolderSortBy::DateAdded => b
            .added
            .cmp(&a.added)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::DateModified => b
            .modified
            .cmp(&a.modified)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::DateCreated => b
            .created
            .cmp(&a.created)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
        DockFolderSortBy::Kind => b
            .is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.ext_lower.cmp(&b.ext_lower))
            .then_with(|| cmp_ascii_ci(&a.name, &b.name)),
    });
}

fn cmp_ascii_ci(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().flat_map(char::to_lowercase);
    let mut bi = b.chars().flat_map(char::to_lowercase);
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) => match ac.cmp(&bc) {
                Ordering::Equal => continue,
                ord => return ord,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return a.cmp(b),
        }
    }
}

pub(crate) fn load_folder_entries(
    dir: &Path,
    sort_by: DockFolderSortBy,
    max_items: usize,
) -> (Vec<FolderEntry>, usize) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return (Vec::new(), 0);
    };
    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        let meta = fs::metadata(&path).or_else(|_| fs::symlink_metadata(&path));
        let Ok(meta) = meta else {
            continue;
        };
        let is_dir = meta.is_dir();
        let modified = system_time_secs(meta.modified().ok());
        let created = system_time_secs(meta.created().ok()).max(modified);
        let added = metadata_ctime_secs(&meta).max(modified);
        let ext_lower = if is_dir {
            String::new()
        } else {
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default()
        };
        entries.push(FolderEntry {
            name,
            path,
            is_dir,
            modified,
            created,
            added,
            ext_lower,
        });
    }
    sort_folder_entries(&mut entries, sort_by);
    let total = entries.len();
    if entries.len() > max_items {
        entries.truncate(max_items);
    }
    (entries, total)
}

pub(crate) fn resolve_effective_view(
    view_as: DockFolderViewAs,
    item_count: usize,
    is_at_root: bool,
) -> DockFolderViewAs {
    match view_as {
        DockFolderViewAs::Automatic => {
            if is_at_root && item_count <= MAX_FAN_ENTRIES {
                DockFolderViewAs::Fan
            } else {
                DockFolderViewAs::Grid
            }
        }
        other => other,
    }
}

thread_local! {
    static STACK_THUMB_CACHE: RefCell<HashMap<(PathBuf, u64, i32), Option<gdk::Texture>>> =
        RefCell::new(HashMap::new());
}

fn load_cached_image_texture(path: &Path, modified: u64, target_px: i32) -> Option<gdk::Texture> {
    if !is_image_path(path) {
        return None;
    }
    let key = (path.to_path_buf(), modified, target_px);
    let cached = STACK_THUMB_CACHE.with(|c| c.borrow().get(&key).cloned());
    if let Some(hit) = cached {
        return hit;
    }
    let tex = gdk_pixbuf::Pixbuf::from_file_at_scale(path, target_px * 2, target_px * 2, true)
        .ok()
        .map(|pb| gdk::Texture::for_pixbuf(&pb));
    STACK_THUMB_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() > 256 {
            map.clear();
        }
        map.insert(key, tex.clone());
    });
    tex
}

fn resolve_entry_gicon(entry: &FolderEntry) -> gio::Icon {
    if entry.is_dir {
        return gio::ThemedIcon::new(folder_icon_name_for_path(&entry.path)).upcast();
    }
    if !entry.ext_lower.is_empty() {
        let sample = format!("file.{}", entry.ext_lower);
        let (guessed, uncertain) = gio::content_type_guess(Some(Path::new(&sample)), &[]);
        if !uncertain
            && guessed.as_str() != "application/octet-stream"
            && guessed.as_str() != "application/x-zerosize"
        {
            return gio::content_type_get_icon(guessed.as_str());
        }
    }
    gio::ThemedIcon::new("text-x-generic").upcast()
}

fn create_entry_visual_widget(entry: &FolderEntry, size_px: i32) -> gtk4::Widget {
    if let Some(tex) = load_cached_image_texture(&entry.path, entry.modified, size_px) {
        let img = Image::builder()
            .paintable(&tex)
            .pixel_size(size_px)
            .halign(Align::Center)
            .valign(Align::Center)
            .css_classes(["dock-stack-entry-thumb"])
            .build();
        img.set_size_request(size_px, size_px);
        return img.upcast();
    }
    let icon = resolve_entry_gicon(entry);
    let img = Image::builder()
        .gicon(&icon)
        .pixel_size(size_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .css_classes(["dock-stack-entry-icon"])
        .build();
    img.set_size_request(size_px, size_px);
    img.upcast()
}

fn open_path_with_default_app(path: &Path) {
    if path.is_dir() {
        let arg = path.to_string_lossy().into_owned();
        crate::spawn_dock_app("Branches", "malus-de-branches", &[arg.as_str()]);
        return;
    }
    let gfile = gio::File::for_path(path);
    if let Ok(handler) = gfile.query_default_handler(gio::Cancellable::NONE) {
        if handler
            .launch(&[gfile], None::<&gio::AppLaunchContext>)
            .is_ok()
        {
            return;
        }
    }
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Construye un único `Overlay` directamente compatible con la magnificación del Dock (sin `GtkStack`,
/// evitando cualquier recorte superior al hacer zoom) que contiene el visual cerrado (carpeta o pila)
/// y el chevron abierto (`⌄`), devolviendo `(overlay, closed_widgets, open_chevron_widget)`.
fn create_folder_icon_overlay(
    folder_cfg: &DockFolderConfig,
    icon_size: i32,
) -> (Overlay, Vec<gtk4::Widget>, gtk4::Widget) {
    let placeholder = GtkBox::new(Orientation::Horizontal, 0);
    placeholder.add_css_class("dock-icon-placeholder");
    placeholder.set_size_request(icon_size, icon_size);

    let overlay = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::End)
        .build();
    overlay.set_overflow(gtk4::Overflow::Visible);
    overlay.set_child(Some(&placeholder));

    let dir_path = Path::new(&folder_cfg.path);
    let mut closed_widgets: Vec<gtk4::Widget> = Vec::new();

    let entries = if folder_cfg.display_as == DockFolderDisplayAs::Folder {
        Vec::new()
    } else {
        load_folder_entries(dir_path, folder_cfg.sort_by, MAX_STACK_PREVIEW_ITEMS).0
    };

    if folder_cfg.display_as == DockFolderDisplayAs::Folder || entries.is_empty() {
        let img = Image::builder()
            .icon_name(folder_icon_name_for_path(dir_path))
            .pixel_size(icon_size)
            .css_classes(["dock-primary-icon", "dock-folder-visual"])
            .halign(Align::Center)
            .valign(Align::End)
            .build();
        img.set_overflow(gtk4::Overflow::Visible);
        overlay.add_overlay(&img);
        overlay.set_measure_overlay(&img, false);
        overlay.set_clip_overlay(&img, false);
        closed_widgets.push(img.upcast());
    } else {
        let preview_pixbufs: Vec<Option<gdk_pixbuf::Pixbuf>> = entries
            .iter()
            .map(|entry| {
                if is_image_path(&entry.path) {
                    gdk_pixbuf::Pixbuf::from_file_at_scale(&entry.path, 160, 160, true).ok()
                } else {
                    None
                }
            })
            .collect();
        let front_icon = resolve_entry_gicon(&entries[0]);

        let stack_area = DrawingArea::builder()
            .width_request(icon_size)
            .height_request(icon_size)
            .halign(Align::Center)
            .valign(Align::End)
            .can_target(false)
            .css_classes(["dock-icon-shadow", "dock-folder-stack-canvas", "dock-folder-visual"])
            .build();
        stack_area.set_overflow(gtk4::Overflow::Visible);

        let front_has_image = preview_pixbufs.first().and_then(|o| o.as_ref()).is_some();
        let count = entries.len().min(MAX_STACK_PREVIEW_ITEMS);
        stack_area.set_draw_func(move |_area, cr, w, h| {
            let wf = f64::from(w).max(1.0);
            let hf = f64::from(h).max(1.0);
            let is_dark = libadwaita::StyleManager::default().is_dark();

            // Dibujar tarjetas de atrás hacia adelante (índice count-1 ..= 0)
            for layer in (0..count).rev() {
                let depth = layer as f64;
                let scale = 1.0 - depth * 0.085;
                let card_w = (wf * 0.84 * scale).max(12.0);
                let card_h = (hf * 0.80 * scale).max(12.0);
                let cx = (wf - card_w) * 0.5;
                let cy = (hf - card_h - 2.0 - depth * (hf * 0.085)).max(1.0);
                let radius = (card_w * 0.16).clamp(4.0, 12.0);

                let _ = cr.save();
                crate::build_tahoe_bubble_path(cr, cx, cy + 1.4, card_w, card_h, radius, None);
                cr.set_source_rgba(0.0, 0.0, 0.0, if layer == 0 { 0.28 } else { 0.18 });
                let _ = cr.fill();

                crate::build_tahoe_bubble_path(cr, cx, cy, card_w, card_h, radius, None);
                if let Some(Some(pb)) = preview_pixbufs.get(layer) {
                    let _ = cr.save();
                    crate::build_tahoe_bubble_path(cr, cx, cy, card_w, card_h, radius, None);
                    let _ = cr.clip();
                    let pw = f64::from(pb.width().max(1));
                    let ph = f64::from(pb.height().max(1));
                    let sx = card_w / pw;
                    let sy = card_h / ph;
                    let cover = sx.max(sy);
                    let dx = cx + (card_w - pw * cover) * 0.5;
                    let dy = cy + (card_h - ph * cover) * 0.5;
                    cr.translate(dx, dy);
                    cr.scale(cover, cover);
                    gtk4::prelude::GdkCairoContextExt::set_source_pixbuf(cr, pb, 0.0, 0.0);
                    let _ = cr.paint();
                    if layer > 0 {
                        cr.set_source_rgba(0.0, 0.0, 0.0, 0.14 * depth);
                        let _ = cr.paint();
                    }
                    let _ = cr.restore();
                } else {
                    let shade = if is_dark {
                        0.24 - depth * 0.04
                    } else {
                        0.96 - depth * 0.07
                    };
                    cr.set_source_rgba(shade, shade, shade + 0.015, 0.96);
                    let _ = cr.fill();
                }

                crate::build_tahoe_bubble_path(
                    cr,
                    cx + 0.5,
                    cy + 0.5,
                    card_w - 1.0,
                    card_h - 1.0,
                    radius,
                    None,
                );
                cr.set_line_width(1.0);
                if is_dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.72);
                }
                let _ = cr.stroke();
                let _ = cr.restore();
            }
        });

        overlay.add_overlay(&stack_area);
        overlay.set_measure_overlay(&stack_area, false);
        overlay.set_clip_overlay(&stack_area, false);
        closed_widgets.push(stack_area.upcast());

        if !front_has_image {
            let front_img = Image::builder()
                .gicon(&front_icon)
                .pixel_size(((icon_size as f64) * 0.56).round().max(20.0) as i32)
                .halign(Align::Center)
                .valign(Align::End)
                .margin_bottom(((icon_size as f64) * 0.12).round() as i32)
                .css_classes(["dock-folder-stack-front-icon", "dock-folder-visual"])
                .build();
            front_img.set_overflow(gtk4::Overflow::Visible);
            overlay.add_overlay(&front_img);
            overlay.set_measure_overlay(&front_img, false);
            overlay.set_clip_overlay(&front_img, false);
            closed_widgets.push(front_img.upcast());
        }
    }

    let open_chevron = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .halign(Align::Center)
        .valign(Align::End)
        .width_request(icon_size)
        .height_request(icon_size)
        .can_target(false)
        .css_classes(["dock-folder-open-chevron", "dock-folder-visual"])
        .build();
    open_chevron.set_overflow(gtk4::Overflow::Visible);
    let chevron = Image::builder()
        .icon_name("pan-down-symbolic")
        .pixel_size(((icon_size as f64) * 0.44).round().max(18.0) as i32)
        .halign(Align::Center)
        .valign(Align::Center)
        .vexpand(true)
        .hexpand(true)
        .build();
    open_chevron.append(&chevron);
    open_chevron.set_opacity(0.0);
    open_chevron.set_visible(false);

    overlay.add_overlay(&open_chevron);
    overlay.set_measure_overlay(&open_chevron, false);
    overlay.set_clip_overlay(&open_chevron, false);

    (overlay, closed_widgets, open_chevron.upcast())
}

/// Dibuja el círculo con flecha curva estilo macOS Tahoe para el botón «Abrir en Branches».
fn create_open_in_branches_circle_icon(size_px: i32) -> DrawingArea {
    let area = DrawingArea::builder()
        .content_width(size_px)
        .content_height(size_px)
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    area.set_draw_func(move |w, cr, width, height| {
        let wf = f64::from(width);
        let hf = f64::from(height);
        let cx = wf * 0.5;
        let cy = hf * 0.5;
        let r = (wf.min(hf) * 0.44).max(8.0);
        let fg = w.color();

        let _ = cr.save();
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            0.78,
        );
        cr.set_line_width(2.0);
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();

        // Flecha curva interior apuntando hacia arriba-derecha (estilo macOS)
        let s = r * 0.52;
        cr.new_path();
        cr.move_to(cx - s * 0.72, cy + s * 0.62);
        cr.curve_to(
            cx - s * 0.72,
            cy - s * 0.15,
            cx - s * 0.25,
            cy - s * 0.30,
            cx + s * 0.16,
            cy - s * 0.30,
        );
        cr.line_to(cx + s * 0.16, cy - s * 0.72);
        cr.line_to(cx + s * 0.82, cy - s * 0.06);
        cr.line_to(cx + s * 0.16, cy + s * 0.56);
        cr.line_to(cx + s * 0.16, cy + s * 0.14);
        cr.curve_to(
            cx - s * 0.24,
            cy + s * 0.14,
            cx - s * 0.52,
            cy + s * 0.30,
            cx - s * 0.72,
            cy + s * 0.62,
        );
        cr.close_path();
        let _ = cr.fill();
        let _ = cr.restore();
    });
    area
}

/// Construye la cabecera con el árbol de directorios en la parte superior de la burbuja.
/// Permite navegar hacia atrás y saltar directamente a cualquier carpeta ancestro dentro de la burbuja.
fn build_directory_tree_header(
    root_path: &Path,
    current_path: &Path,
    on_navigate: Rc<dyn Fn(PathBuf)>,
) -> GtkBox {
    let header = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(4)
        .halign(Align::Fill)
        .hexpand(true)
        .css_classes(["dock-stack-tree-bar"])
        .build();

    let segments = build_directory_tree_segments(root_path, current_path);
    let is_nested = segments.len() > 1;

    if is_nested {
        let back_btn = Button::builder()
            .icon_name("go-previous-symbolic")
            .has_frame(false)
            .valign(Align::Center)
            .css_classes(["dock-stack-tree-back"])
            .build();
        let parent_target = segments[segments.len() - 2].1.clone();
        let nav_back = on_navigate.clone();
        back_btn.connect_clicked(move |_| {
            nav_back(parent_target.clone());
        });
        header.append(&back_btn);
    }

    let crumb_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(3)
        .halign(if is_nested {
            Align::Start
        } else {
            Align::Center
        })
        .valign(Align::Center)
        .hexpand(true)
        .build();

    for (idx, (label, seg_path)) in segments.iter().enumerate() {
        if idx > 0 {
            let sep = Label::builder()
                .label("›")
                .css_classes(["dock-stack-tree-sep"])
                .build();
            crumb_row.append(&sep);
        }
        let is_last = idx + 1 == segments.len();
        let lbl = Label::builder()
            .label(label)
            .ellipsize(pango::EllipsizeMode::Middle)
            .max_width_chars(24)
            .build();

        let crumb_btn = Button::builder()
            .has_frame(false)
            .child(&lbl)
            .css_classes(if is_last {
                &["dock-stack-tree-crumb", "dock-stack-tree-crumb-active"][..]
            } else {
                &["dock-stack-tree-crumb"][..]
            })
            .build();
        if !is_last {
            let target = seg_path.clone();
            let nav_cb = on_navigate.clone();
            crumb_btn.connect_clicked(move |_| {
                nav_cb(target.clone());
            });
        } else {
            crumb_btn.set_can_target(false);
        }
        crumb_row.append(&crumb_btn);
    }

    if is_nested {
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(PolicyType::Automatic)
            .vscrollbar_policy(PolicyType::Never)
            .propagate_natural_height(true)
            .hexpand(true)
            .child(&crumb_row)
            .build();
        header.append(&scroll);
    } else {
        header.append(&crumb_row);
    }

    header
}

fn populate_stack_bubble_content(
    bubble_box: &GtkBox,
    on_close: Rc<dyn Fn()>,
    root_path: &Path,
    current_path: &Path,
    folder_cfg: &DockFolderConfig,
    on_navigate: Rc<dyn Fn(PathBuf)>,
) {
    while let Some(child) = bubble_box.first_child() {
        bubble_box.remove(&child);
    }

    let es = malus_de_common::is_spanish_locale();
    let is_at_root = current_path == root_path;
    let (entries, total_count) =
        load_folder_entries(current_path, folder_cfg.sort_by, MAX_BUBBLE_ENTRIES);
    let effective_view = resolve_effective_view(folder_cfg.view_as, total_count, is_at_root);

    // 1. Árbol de directorios en la parte superior de la burbuja
    let tree_header = build_directory_tree_header(root_path, current_path, on_navigate.clone());
    bubble_box.append(&tree_header);

    let open_branches_label = if es {
        "Abrir en Branches"
    } else {
        "Open in Branches"
    };

    match effective_view {
        DockFolderViewAs::List => {
            bubble_box.set_size_request(280, -1);
            let list_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(2)
                .margin_start(4)
                .margin_end(4)
                .build();

            if entries.is_empty() {
                let empty_lbl = Label::builder()
                    .label(if es { "Carpeta vacía" } else { "Empty folder" })
                    .css_classes(["dock-stack-empty-label"])
                    .margin_top(16)
                    .margin_bottom(16)
                    .build();
                list_box.append(&empty_lbl);
            } else {
                for entry in &entries {
                    let row = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(8)
                        .valign(Align::Center)
                        .build();
                    row.append(&create_entry_visual_widget(entry, LIST_THUMB_PX));
                    let lbl = Label::builder()
                        .label(&entry.name)
                        .xalign(0.0)
                        .hexpand(true)
                        .ellipsize(pango::EllipsizeMode::Middle)
                        .max_width_chars(28)
                        .build();
                    row.append(&lbl);
                    if entry.is_dir {
                        let chev = Label::builder()
                            .label("›")
                            .css_classes(["dock-stack-list-chevron"])
                            .build();
                        row.append(&chev);
                    }
                    let btn = Button::builder()
                        .has_frame(false)
                        .child(&row)
                        .css_classes(["dock-stack-list-item"])
                        .build();
                    let target = entry.path.clone();
                    let is_dir = entry.is_dir;
                    let close_c = on_close.clone();
                    let nav_c = on_navigate.clone();
                    btn.connect_clicked(move |_| {
                        if is_dir {
                            nav_c(target.clone());
                        } else {
                            close_c();
                            open_path_with_default_app(&target);
                        }
                    });
                    list_box.append(&btn);
                }
            }

            let scroll = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .propagate_natural_height(true)
                .max_content_height(380)
                .child(&list_box)
                .build();
            bubble_box.append(&scroll);

            crate::append_dock_menu_separator(bubble_box);
            let open_btn = crate::make_dock_menu_button(open_branches_label, false);
            let close_open = on_close.clone();
            let curr_open = current_path.to_path_buf();
            open_btn.connect_clicked(move |_| {
                close_open();
                open_path_with_default_app(&curr_open);
            });
            bubble_box.append(&open_btn);
        }
        DockFolderViewAs::Fan => {
            bubble_box.set_size_request(290, -1);
            let fan_box = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(6)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build();

            let open_row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(10)
                .valign(Align::Center)
                .build();
            open_row.append(&create_open_in_branches_circle_icon(34));
            let fan_more_text = if total_count > MAX_FAN_ENTRIES {
                let extra = total_count - MAX_FAN_ENTRIES;
                if es {
                    format!("{extra} más en Branches")
                } else {
                    format!("{extra} more in Branches")
                }
            } else {
                open_branches_label.to_string()
            };
            let open_lbl = Label::builder()
                .label(&fan_more_text)
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["dock-stack-fan-label"])
                .build();
            open_row.append(&open_lbl);
            let open_btn = Button::builder()
                .has_frame(false)
                .child(&open_row)
                .css_classes(["dock-stack-fan-item"])
                .build();
            let close_open = on_close.clone();
            let curr_open = current_path.to_path_buf();
            open_btn.connect_clicked(move |_| {
                close_open();
                open_path_with_default_app(&curr_open);
            });
            fan_box.append(&open_btn);

            for entry in entries.iter().take(MAX_FAN_ENTRIES).rev() {
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(10)
                    .valign(Align::Center)
                    .build();
                row.append(&create_entry_visual_widget(entry, FAN_THUMB_PX));
                let lbl = Label::builder()
                    .label(&entry.name)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::Middle)
                    .max_width_chars(24)
                    .css_classes(["dock-stack-fan-label"])
                    .build();
                row.append(&lbl);
                if entry.is_dir {
                    let chev = Label::builder()
                        .label("›")
                        .css_classes(["dock-stack-list-chevron"])
                        .build();
                    row.append(&chev);
                }
                let btn = Button::builder()
                    .has_frame(false)
                    .child(&row)
                    .css_classes(["dock-stack-fan-item"])
                    .build();
                let target = entry.path.clone();
                let is_dir = entry.is_dir;
                let close_c = on_close.clone();
                let nav_c = on_navigate.clone();
                btn.connect_clicked(move |_| {
                    if is_dir {
                        nav_c(target.clone());
                    } else {
                        close_c();
                        open_path_with_default_app(&target);
                    }
                });
                fan_box.append(&btn);
            }
            bubble_box.append(&fan_box);
        }
        DockFolderViewAs::Grid | DockFolderViewAs::Automatic => {
            bubble_box.set_size_request(496, -1);
            let flow = FlowBox::builder()
                .homogeneous(true)
                .min_children_per_line(4)
                .max_children_per_line(4)
                .column_spacing(10)
                .row_spacing(10)
                .selection_mode(SelectionMode::None)
                .margin_top(6)
                .margin_bottom(14)
                .margin_start(18)
                .margin_end(18)
                .build();

            for entry in &entries {
                let tile_box = GtkBox::builder()
                    .orientation(Orientation::Vertical)
                    .spacing(5)
                    .halign(Align::Center)
                    .valign(Align::Start)
                    .width_request(102)
                    .build();
                tile_box.append(&create_entry_visual_widget(entry, GRID_THUMB_PX));
                let lbl = Label::builder()
                    .label(&entry.name)
                    .ellipsize(pango::EllipsizeMode::Middle)
                    .max_width_chars(14)
                    .single_line_mode(true)
                    .halign(Align::Center)
                    .css_classes(["dock-stack-grid-label"])
                    .build();
                tile_box.append(&lbl);

                let btn = Button::builder()
                    .has_frame(false)
                    .child(&tile_box)
                    .css_classes(["dock-stack-grid-item"])
                    .build();
                let target = entry.path.clone();
                let is_dir = entry.is_dir;
                let close_c = on_close.clone();
                let nav_c = on_navigate.clone();
                btn.connect_clicked(move |_| {
                    if is_dir {
                        nav_c(target.clone());
                    } else {
                        close_c();
                        open_path_with_default_app(&target);
                    }
                });
                flow.insert(&btn, -1);
            }

            // Tarjeta final «Abrir en Branches» con círculo y flecha curva estilo macOS Tahoe
            let open_tile = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .spacing(8)
                .halign(Align::Center)
                .valign(Align::Center)
                .width_request(102)
                .build();
            let circle_holder = GtkBox::builder()
                .orientation(Orientation::Vertical)
                .halign(Align::Center)
                .valign(Align::Center)
                .width_request(GRID_THUMB_PX)
                .height_request(GRID_THUMB_PX)
                .build();
            circle_holder.append(&create_open_in_branches_circle_icon(56));
            open_tile.append(&circle_holder);
            let open_lbl = Label::builder()
                .label(open_branches_label)
                .ellipsize(pango::EllipsizeMode::End)
                .max_width_chars(16)
                .single_line_mode(true)
                .halign(Align::Center)
                .css_classes(["dock-stack-grid-label"])
                .build();
            open_tile.append(&open_lbl);
            let open_btn = Button::builder()
                .has_frame(false)
                .child(&open_tile)
                .css_classes(["dock-stack-grid-item"])
                .build();
            let close_open = on_close;
            let curr_open = current_path.to_path_buf();
            open_btn.connect_clicked(move |_| {
                close_open();
                open_path_with_default_app(&curr_open);
            });
            flow.insert(&open_btn, -1);

            let scroll = ScrolledWindow::builder()
                .hscrollbar_policy(PolicyType::Never)
                .vscrollbar_policy(PolicyType::Automatic)
                .propagate_natural_height(true)
                .max_content_height(400)
                .child(&flow)
                .build();
            bubble_box.append(&scroll);
        }
    }
}

fn create_context_section_header(title: &str) -> Label {
    Label::builder()
        .label(title)
        .xalign(0.0)
        .margin_start(25)
        .margin_end(12)
        .margin_top(4)
        .margin_bottom(2)
        .css_classes(["dock-folder-menu-section-header"])
        .build()
}

fn build_folder_context_menu(
    anchor_btn: &Button,
    folder_cfg: &DockFolderConfig,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) -> (Popover, Rc<Cell<crate::DockPopoverTailAnchor>>) {
    let es = malus_de_common::is_spanish_locale();
    let popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .position(gtk4::PositionType::Top)
        .build();
    crate::apply_popover_dock_placement(&popover, crate::DOCK_CURRENT_POSITION.get());

    let menu_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    menu_box.set_size_request(214, -1);

    let folder_path_str = folder_cfg.path.clone();
    let display_name = folder_cfg.display_name();

    // 1. Ordenar por
    menu_box.append(&create_context_section_header(if es {
        "Ordenar por"
    } else {
        "Sort by"
    }));
    let sort_options = [
        (
            DockFolderSortBy::Name,
            if es { "Nombre" } else { "Name" },
        ),
        (
            DockFolderSortBy::DateAdded,
            if es {
                "Fecha en que se agregó"
            } else {
                "Date Added"
            },
        ),
        (
            DockFolderSortBy::DateModified,
            if es {
                "Fecha de modificación"
            } else {
                "Date Modified"
            },
        ),
        (
            DockFolderSortBy::DateCreated,
            if es {
                "Fecha de creación"
            } else {
                "Date Created"
            },
        ),
        (DockFolderSortBy::Kind, if es { "Clase" } else { "Kind" }),
    ];
    for (mode, label) in sort_options {
        let checked = if folder_cfg.sort_by == mode {
            Some("✓")
        } else {
            None
        };
        let btn = crate::make_dock_menu_button_with_gutter(checked, label, false, true);
        let p = popover.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.sort_by = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
    }

    crate::append_dock_menu_separator(&menu_box);

    // 2. Mostrar como
    menu_box.append(&create_context_section_header(if es {
        "Mostrar como"
    } else {
        "Display as"
    }));
    for (mode, label) in [
        (
            DockFolderDisplayAs::Folder,
            if es { "Carpeta" } else { "Folder" },
        ),
        (
            DockFolderDisplayAs::Stack,
            if es { "Pila" } else { "Stack" },
        ),
    ] {
        let checked = if folder_cfg.display_as == mode {
            Some("✓")
        } else {
            None
        };
        let btn = crate::make_dock_menu_button_with_gutter(checked, label, false, true);
        let p = popover.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.display_as = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
    }

    crate::append_dock_menu_separator(&menu_box);

    // 3. Ver contenido como
    menu_box.append(&create_context_section_header(if es {
        "Ver contenido como"
    } else {
        "View content as"
    }));
    for (mode, label) in [
        (DockFolderViewAs::Fan, if es { "Abanico" } else { "Fan" }),
        (
            DockFolderViewAs::Grid,
            if es { "Cuadrícula" } else { "Grid" },
        ),
        (DockFolderViewAs::List, if es { "Lista" } else { "List" }),
        (
            DockFolderViewAs::Automatic,
            if es { "Automático" } else { "Automatic" },
        ),
    ] {
        let checked = if folder_cfg.view_as == mode {
            Some("✓")
        } else {
            None
        };
        let btn = crate::make_dock_menu_button_with_gutter(checked, label, false, true);
        let p = popover.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn.connect_clicked(move |_| {
            p.popdown();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.update_folder(&path_c, |f| f.view_as = mode) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
        menu_box.append(&btn);
    }

    crate::append_dock_menu_separator(&menu_box);

    // 4. Submenú «Opciones ›» con burbuja lateral Liquid Glass
    let options_btn = Button::builder()
        .has_frame(false)
        .css_classes(["popover-menu-item", "malus-squircle-menu-item"])
        .build();
    let opt_row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(5)
        .margin_top(3)
        .margin_bottom(3)
        .margin_start(6)
        .margin_end(10)
        .build();
    let opt_gutter = Label::builder().label("").width_request(14).build();
    let opt_lbl = Label::builder()
        .label(if es { "Opciones" } else { "Options" })
        .xalign(0.0)
        .hexpand(true)
        .build();
    let opt_chev = Image::builder()
        .icon_name("go-next-symbolic")
        .pixel_size(12)
        .valign(Align::Center)
        .build();
    opt_row.append(&opt_gutter);
    opt_row.append(&opt_lbl);
    opt_row.append(&opt_chev);
    options_btn.set_child(Some(&opt_row));
    crate::attach_squircle_menu_hover_for_folder(&options_btn);

    let sub_popover = Popover::builder()
        .css_classes(["malus-popover-menu"])
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Right)
        .build();
    let sub_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(1)
        .build();
    sub_box.set_size_request(178, -1);

    let btn_remove = crate::make_dock_menu_button(
        if es {
            "Eliminar del Dock"
        } else {
            "Remove from Dock"
        },
        false,
    );
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let cfg_rc = dock_config.clone();
        let path_c = folder_path_str.clone();
        let rf = on_refresh.clone();
        btn_remove.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            let mut cfg = cfg_rc.borrow_mut();
            if cfg.unpin_folder(&path_c) {
                let _ = cfg.save();
                drop(cfg);
                rf();
            }
        });
    }
    sub_box.append(&btn_remove);

    let btn_show_branches = crate::make_dock_menu_button(
        if es {
            "Mostrar en Branches"
        } else {
            "Show in Branches"
        },
        false,
    );
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let parent_dir = Path::new(&folder_path_str)
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .to_path_buf();
        btn_show_branches.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            open_path_with_default_app(&parent_dir);
        });
    }
    sub_box.append(&btn_show_branches);

    let sub_surface = create_submenu_surface(&sub_box);
    sub_popover.set_child(Some(&sub_surface));
    sub_popover.set_parent(&options_btn);
    crate::apply_dock_popover_input_region(&sub_popover, 18, 0);

    let open_sub = {
        let sp = sub_popover.clone();
        let surf = sub_surface.clone();
        Rc::new(move || {
            let side = if crate::DOCK_CURRENT_POSITION.get() == DockPosition::Right {
                gtk4::PositionType::Left
            } else {
                gtk4::PositionType::Right
            };
            sp.set_position(side);
            sp.set_offset(if side == gtk4::PositionType::Right { -20 } else { 20 }, 0);
            if !sp.is_visible() {
                sp.popup();
                surf.queue_draw();
            }
        })
    };
    {
        let open_c = open_sub.clone();
        options_btn.connect_clicked(move |_| open_c());
        let motion = EventControllerMotion::new();
        let open_h = open_sub;
        motion.connect_enter(move |_, _, _| open_h());
        options_btn.add_controller(motion);
    }
    {
        let sp_close = sub_popover.clone();
        popover.connect_closed(move |_| {
            if sp_close.is_visible() {
                sp_close.popdown();
            }
        });
    }
    {
        let sp_unparent = sub_popover.clone();
        options_btn.connect_unrealize(move |_| {
            sp_unparent.unparent();
        });
    }

    menu_box.append(&options_btn);
    crate::append_dock_menu_separator(&menu_box);

    // 5. Abrir «Nombre»
    let open_label = if es {
        format!("Abrir “{display_name}”")
    } else {
        format!("Open “{display_name}”")
    };
    let btn_open = crate::make_dock_menu_button_with_gutter(None, &open_label, false, true);
    {
        let sub_p = sub_popover.clone();
        let main_p = popover.clone();
        let target = PathBuf::from(&folder_path_str);
        btn_open.connect_clicked(move |_| {
            sub_p.popdown();
            main_p.popdown();
            open_path_with_default_app(&target);
        });
    }
    menu_box.append(&btn_open);

    // Cerrar submenú si el puntero entra a cualquier otra fila del menú
    let mut row_child = menu_box.first_child();
    while let Some(c) = row_child {
        if c != *options_btn.upcast_ref::<gtk4::Widget>() {
            let sp_c = sub_popover.clone();
            let motion = EventControllerMotion::new();
            motion.connect_enter(move |_, _, _| {
                if sp_c.is_visible() {
                    sp_c.popdown();
                }
            });
            c.add_controller(motion);
        }
        row_child = c.next_sibling();
    }

    // Rabillo estrictamente centrado en el menú contextual (DockPopoverTailAnchor::ExactCenter)
    let tail_anchor_cell = Rc::new(Cell::new(crate::DockPopoverTailAnchor::ExactCenter));
    let popover_surface = crate::create_popover_surface(
        &menu_box,
        Some(anchor_btn.upcast_ref()),
        Some(tail_anchor_cell.clone()),
    );
    popover.set_child(Some(&popover_surface));
    popover.set_parent(anchor_btn);
    crate::apply_dock_popover_body_input_region(&popover);

    let btn_show = anchor_btn.clone();
    let surf_show = popover_surface.clone();
    popover.connect_show(move |_| {
        crate::DOCK_CONTEXT_MENU_OPEN.set(true);
        crate::hide_active_hover_tooltip();
        btn_show.add_css_class("dock-menu-open");
        let surf_idle = surf_show.clone();
        glib::idle_add_local_once(move || {
            crate::queue_dock_icon_backgrounds(surf_idle.upcast_ref());
            surf_idle.queue_draw();
        });
    });
    let btn_closed = anchor_btn.clone();
    popover.connect_closed(move |_| {
        crate::DOCK_CONTEXT_MENU_OPEN.set(false);
        btn_closed.remove_css_class("dock-menu-open");
        crate::notify_dock_context_menu_closed();
    });
    let p_unroot = popover.clone();
    anchor_btn.connect_unrealize(move |_| {
        p_unroot.unparent();
    });

    (popover, tail_anchor_cell)
}

/// Superficie Liquid Glass sin cola para el submenú lateral «Opciones ›».
fn create_submenu_surface(menu_box: &GtkBox) -> Overlay {
    let overlay = Overlay::new();
    overlay.add_css_class("popover-surface");
    overlay.set_vexpand(false);
    overlay.set_valign(Align::Start);
    menu_box.add_css_class("popover-menu-content");
    menu_box.set_vexpand(false);

    let bg = DrawingArea::new();
    bg.add_css_class("popover-surface");
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(false);
    bg.set_draw_func(|_area, cr, width, height| {
        if width <= 4 || height <= 4 {
            return;
        }
        let g = 18.0_f64;
        let bw = (f64::from(width) - g * 2.0).max(24.0);
        let bh = (f64::from(height) - g * 2.0).max(24.0);
        let radius = 16.0_f64.min(bw * 0.5).min(bh * 0.5);
        let is_dark = libadwaita::StyleManager::default().is_dark();
        let glass_scale = malus_de_common::config::current_liquid_glass_scale();

        let _ = cr.save();
        for (dy, alpha_mul, expand) in [(4.0, 0.08, 2.0), (1.8, 0.13, 0.8)] {
            let _ = cr.save();
            cr.translate(0.0, dy);
            crate::build_tahoe_bubble_path(
                cr,
                g - expand * 0.5,
                g - expand * 0.5,
                bw + expand,
                bh + expand,
                radius + expand * 0.3,
                None,
            );
            cr.set_source_rgba(0.0, 0.0, 0.0, if is_dark { alpha_mul * 1.4 } else { alpha_mul });
            let _ = cr.fill();
            let _ = cr.restore();
        }
        crate::build_tahoe_bubble_path(cr, g, g, bw, bh, radius, None);
        let fill_grad = gtk4::cairo::LinearGradient::new(0.0, g, 0.0, g + bh);
        if is_dark {
            let top_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.76, glass_scale, 0.28, 0.94);
            let bot_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.82, glass_scale, 0.34, 0.96);
            fill_grad.add_color_stop_rgba(0.0, 0.19, 0.20, 0.24, top_a);
            fill_grad.add_color_stop_rgba(1.0, 0.13, 0.14, 0.17, bot_a);
        } else {
            let top_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.80, glass_scale, 0.30, 0.95);
            let bot_a =
                malus_de_common::config::scaled_liquid_glass_alpha(0.74, glass_scale, 0.26, 0.93);
            fill_grad.add_color_stop_rgba(0.0, 0.97, 0.96, 0.98, top_a);
            fill_grad.add_color_stop_rgba(1.0, 0.92, 0.91, 0.94, bot_a);
        }
        let _ = cr.set_source(&fill_grad);
        let _ = cr.fill();

        crate::build_tahoe_bubble_path(
            cr,
            g + 0.5,
            g + 0.5,
            bw - 1.0,
            bh - 1.0,
            (radius - 0.5).max(1.0),
            None,
        );
        cr.set_line_width(1.0);
        if is_dark {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.18);
        } else {
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.65);
        }
        let _ = cr.stroke();
        let _ = cr.restore();
    });

    overlay.set_child(Some(&bg));
    overlay.add_overlay(menu_box);
    overlay.set_measure_overlay(menu_box, true);
    overlay.set_clip_overlay(menu_box, false);

    menu_box.set_halign(Align::Fill);
    menu_box.set_valign(Align::Start);
    menu_box.set_margin_start(22);
    menu_box.set_margin_end(22);
    menu_box.set_margin_top(22);
    menu_box.set_margin_bottom(22);

    overlay
}

/// Crea un icono de carpeta/pila anclada en el Dock con burbuja navegable y menú contextual centrado.
pub(crate) fn create_folder_dock_item(
    folder_cfg: &DockFolderConfig,
    icon_size: i32,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) -> GtkBox {
    let item_container = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .css_classes(["dock-item-box", "dock-folder-item-box"])
        .spacing(0)
        .valign(Align::End)
        .build();
    item_container.set_overflow(gtk4::Overflow::Visible);
    item_container.set_widget_name(&format!("dock-folder:{}", folder_cfg.path));

    let btn = Button::builder()
        .css_classes(["dock-item-btn", "dock-folder-btn"])
        .focusable(false)
        .valign(Align::End)
        .build();
    btn.set_overflow(gtk4::Overflow::Visible);

    let my_folder_id = STACK_ANIM_ID.fetch_add(1, AtomicOrdering::Relaxed);
    let (icon_overlay, closed_widgets, open_chevron) =
        create_folder_icon_overlay(folder_cfg, icon_size);
    btn.set_child(Some(&icon_overlay));

    let set_icon_open: Rc<dyn Fn(bool)> = {
        let closed_c = closed_widgets;
        let open_c = open_chevron;
        Rc::new(move |is_open: bool| {
            for w in &closed_c {
                w.set_visible(!is_open);
                w.set_opacity(if is_open { 0.0 } else { 1.0 });
            }
            open_c.set_visible(is_open);
            open_c.set_opacity(if is_open { 1.0 } else { 0.0 });
        })
    };

    let display_name = folder_cfg.display_name();
    let tooltip = crate::attach_dock_hover_tooltip(&btn, &display_name);

    // 1. Burbuja interactiva de contenido de carpeta (clic izquierdo) con árbol de directorios arriba
    // `autohide(false)` evita que GTK4 cierre de golpe antes de la animación inversa; el cierre al
    // hacer clic fuera lo coordina el compositor vía `DismissDockFolderPopup`.
    let stack_popover = Popover::builder()
        .css_classes(["malus-popover-menu", "dock-folder-stack-popover"])
        .has_arrow(false)
        .autohide(false)
        .position(gtk4::PositionType::Top)
        .build();
    crate::apply_popover_dock_placement(&stack_popover, crate::DOCK_CURRENT_POSITION.get());

    let bubble_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(4)
        .build();
    let stack_tail_cell = Rc::new(Cell::new(crate::DockPopoverTailAnchor::ExactCenter));
    let stack_surface = crate::create_folder_stack_surface(
        &bubble_box,
        Some(btn.upcast_ref()),
        Some(stack_tail_cell.clone()),
    );
    stack_popover.set_child(Some(&stack_surface));
    stack_popover.set_parent(&btn);
    crate::apply_dock_popover_body_input_region(&stack_popover);

    // La animación de escala/traslación de apertura y cierre la ejecuta en un solo pase GPU el
    // compositor (`drm.rs`) sobre el popup Wayland + blur + sombra simultáneamente, garantizando
    // sincronización exacta sin desfase entre el cristal y el fondo difuminado.
    let close_gen = Rc::new(Cell::new(0u64));
    let is_closing = Rc::new(Cell::new(false));
    let press_started_while_open = Rc::new(Cell::new(false));
    let closed_by_dismiss_at: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

    let close_stack_animated: Rc<dyn Fn()> = {
        let pop_c = stack_popover.clone();
        let set_open_c = set_icon_open.clone();
        let gen_c = close_gen.clone();
        let closing_c = is_closing.clone();
        let dismissed_at_c = closed_by_dismiss_at.clone();
        Rc::new(move || {
            if !pop_c.is_visible() || closing_c.get() {
                return;
            }
            dismissed_at_c.set(Some(Instant::now()));
            closing_c.set(true);
            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);
            set_open_c(false);
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::DockFolderPopupClosing {
                    duration_ms: STACK_ANIM_MS as u32,
                },
            );

            let gen_done = gen_c.clone();
            let closing_done = closing_c.clone();
            let pop_done = pop_c.clone();
            glib::timeout_add_local_once(Duration::from_millis(STACK_ANIM_MS), move || {
                if gen_done.get() != my_gen {
                    return;
                }
                closing_done.set(false);
                if pop_done.is_visible() {
                    pop_done.popdown();
                }
            });
        })
    };

    // Escape dentro de la burbuja reproduce la animación de cierre
    {
        let key_ctrl = EventControllerKey::new();
        let close_esc = close_stack_animated.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                close_esc();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        stack_popover.add_controller(key_ctrl);
    }

    let current_dir = Rc::new(RefCell::new(PathBuf::from(&folder_cfg.path)));
    let root_dir = PathBuf::from(&folder_cfg.path);
    let cfg_for_nav = folder_cfg.clone();

    let render_dir_slot: Rc<RefCell<Option<Rc<dyn Fn(PathBuf)>>>> = Rc::new(RefCell::new(None));
    {
        let slot_c = render_dir_slot.clone();
        let bubble_c = bubble_box.clone();
        let close_c = close_stack_animated.clone();
        let surf_c = stack_surface.clone();
        let root_c = root_dir.clone();
        let curr_c = current_dir.clone();
        let cfg_c = cfg_for_nav.clone();
        let render_fn: Rc<dyn Fn(PathBuf)> = Rc::new(move |next_dir: PathBuf| {
            *curr_c.borrow_mut() = next_dir.clone();
            let nav_cb = slot_c
                .borrow()
                .as_ref()
                .cloned()
                .unwrap_or_else(|| Rc::new(|_| {}));
            populate_stack_bubble_content(
                &bubble_c,
                close_c.clone(),
                &root_c,
                &next_dir,
                &cfg_c,
                nav_cb,
            );
            surf_c.queue_draw();
        });
        *render_dir_slot.borrow_mut() = Some(render_fn);
    }

    {
        let set_open_show = set_icon_open.clone();
        let surf_show = stack_surface.clone();
        let btn_show = btn.clone();
        let gen_show = close_gen.clone();
        let closing_show = is_closing.clone();
        let close_reg = close_stack_animated.clone();
        stack_popover.connect_show(move |_| {
            gen_show.set(gen_show.get().wrapping_add(1));
            closing_show.set(false);
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            crate::hide_active_hover_tooltip();
            btn_show.add_css_class("dock-menu-open");
            set_open_show(true);
            ACTIVE_OPEN_FOLDER.with(|cell| {
                *cell.borrow_mut() = Some((my_folder_id, close_reg.clone()));
            });
            let _ = malus_de_common::ipc::send_ipc_message(
                &malus_de_common::ipc::IpcMessage::DockFolderPopupState { open: true },
            );
            let surf_idle = surf_show.clone();
            glib::idle_add_local_once(move || {
                crate::queue_dock_icon_backgrounds(surf_idle.upcast_ref());
                surf_idle.queue_draw();
            });
        });
    }
    {
        let set_open_close = set_icon_open.clone();
        let btn_close = btn.clone();
        let gen_close = close_gen.clone();
        let closing_reset = is_closing.clone();
        stack_popover.connect_closed(move |_| {
            gen_close.set(gen_close.get().wrapping_add(1));
            closing_reset.set(false);
            btn_close.remove_css_class("dock-menu-open");
            set_open_close(false);
            let was_active = ACTIVE_OPEN_FOLDER.with(|cell| {
                let is_mine = cell
                    .borrow()
                    .as_ref()
                    .is_some_and(|(id, _)| *id == my_folder_id);
                if is_mine {
                    *cell.borrow_mut() = None;
                }
                is_mine
            });
            if was_active {
                let _ = malus_de_common::ipc::send_ipc_message(
                    &malus_de_common::ipc::IpcMessage::DockFolderPopupState { open: false },
                );
                crate::DOCK_CONTEXT_MENU_OPEN.set(false);
                crate::notify_dock_context_menu_closed();
            }
        });
    }
    {
        let p_unroot = stack_popover.clone();
        btn.connect_unrealize(move |_| {
            ACTIVE_OPEN_FOLDER.with(|cell| {
                if cell
                    .borrow()
                    .as_ref()
                    .is_some_and(|(id, _)| *id == my_folder_id)
                {
                    *cell.borrow_mut() = None;
                }
            });
            p_unroot.unparent();
        });
    }

    // 2. Menú contextual (clic derecho) con el rabillo centrado
    let (ctx_popover, ctx_tail_cell) =
        build_folder_context_menu(&btn, folder_cfg, dock_config, on_refresh);

    // Clic izquierdo: registrar en press si ya estaba abierta para cerrar de inmediato y jamás
    // reabrir al soltar un clic largo sobre el botón ⌄.
    {
        let press_guard = GestureClick::new();
        press_guard.set_button(1);
        press_guard.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let stack_p = stack_popover.clone();
        let closing_p = is_closing.clone();
        let press_open_flag = press_started_while_open.clone();
        let close_now = close_stack_animated.clone();
        press_guard.connect_pressed(move |_, _, _, _| {
            let was_open = stack_p.is_visible() || closing_p.get();
            press_open_flag.set(was_open);
            if stack_p.is_visible() {
                close_now();
            }
        });
        btn.add_controller(press_guard);
    }

    // Clic izquierdo: alternar apertura y cierre animado de la burbuja de carpeta
    {
        let stack_p = stack_popover.clone();
        let ctx_p = ctx_popover.clone();
        let tip_c = tooltip.clone();
        let btn_c = btn.clone();
        let tail_c = stack_tail_cell.clone();
        let root_open = root_dir.clone();
        let slot_open = render_dir_slot.clone();
        let close_toggle = close_stack_animated.clone();
        let press_open_flag = press_started_while_open.clone();
        let dismissed_at_chk = closed_by_dismiss_at.clone();
        btn.connect_clicked(move |_| {
            tip_c.popdown();
            if ctx_p.is_visible() {
                ctx_p.popdown();
            }
            if stack_p.is_visible() {
                press_open_flag.set(false);
                close_toggle();
                return;
            }
            if press_open_flag.replace(false) {
                return;
            }
            if dismissed_at_chk
                .get()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
            {
                dismissed_at_chk.set(None);
                return;
            }
            dismissed_at_chk.set(None);
            // Cerrar cualquier otra carpeta abierta antes de abrir esta
            close_open_folder_stack_animated();
            if let Some(render) = slot_open.borrow().as_ref() {
                render(root_open.clone());
            }
            crate::hide_active_hover_tooltip();
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = crate::DOCK_CURRENT_POSITION.get();
            let extra_px = crate::dock_button_zoom_extra_px(&btn_c, pos);
            crate::apply_dock_popover_placement(
                &stack_p,
                &tail_c,
                pos,
                crate::DockPopoverEdgeAlign::Center,
                extra_px,
                &btn_c,
            );
            tail_c.set(crate::DockPopoverTailAnchor::ExactCenter);
            stack_p.popup();
        });
    }

    // Clic derecho: abrir menú contextual con rabillo al centro
    let open_ctx_menu: Rc<dyn Fn()> = {
        let ctx_p = ctx_popover.clone();
        let stack_p = stack_popover.clone();
        let tip_c = tooltip.clone();
        let btn_c = btn.clone();
        let tail_c = ctx_tail_cell.clone();
        Rc::new(move || {
            tip_c.popdown();
            if stack_p.is_visible() {
                stack_p.popdown();
            } else {
                close_open_folder_stack_animated();
            }
            crate::hide_active_hover_tooltip();
            crate::DOCK_CONTEXT_MENU_OPEN.set(true);
            let pos = crate::DOCK_CURRENT_POSITION.get();
            let extra_px = crate::dock_button_zoom_extra_px(&btn_c, pos);
            crate::apply_dock_popover_placement(
                &ctx_p,
                &tail_c,
                pos,
                crate::DockPopoverEdgeAlign::Center,
                extra_px,
                &btn_c,
            );
            tail_c.set(crate::DockPopoverTailAnchor::ExactCenter);
            ctx_p.popup();
        })
    };
    crate::register_dock_context_menu_opener(&btn, open_ctx_menu.clone());

    let right_click = GestureClick::new();
    right_click.set_button(3);
    let open_ctx_rc = open_ctx_menu;
    right_click.connect_pressed(move |_, _, _, _| {
        open_ctx_rc();
    });
    btn.add_controller(right_click);

    item_container.append(&btn);

    let spacer = Label::builder()
        .label("●")
        .css_classes(["dock-indicator"])
        .opacity(0.0)
        .valign(Align::End)
        .build();
    item_container.append(&spacer);

    crate::apply_dock_item_geometry(&item_container, crate::DOCK_CURRENT_POSITION.get());
    item_container
}

pub(crate) fn render_dock_folders(
    folders_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    while let Some(child) = folders_box.first_child() {
        folders_box.remove(&child);
    }
    let (folders, icon_size) = {
        let cfg = dock_config.borrow();
        (cfg.folders.clone(), cfg.icon_size as i32)
    };
    for folder_cfg in &folders {
        let item = create_folder_dock_item(folder_cfg, icon_size, dock_config, on_refresh);
        folders_box.append(&item);
    }
    folders_box.set_visible(!folders.is_empty());
}

struct FolderDragState {
    widget: gtk4::Widget,
    folder_path: String,
    current_idx: usize,
    total_folders: usize,
    start_x: f64,
    start_y: f64,
    active: bool,
    will_remove: bool,
    order_changed: bool,
}

/// Permite reordenar carpetas dentro del Dock arrastrándolas, o quitarlas arrastrándolas fuera.
pub(crate) fn setup_dock_folders_drag_controller(
    folders_box: &GtkBox,
    dock_config: &Rc<RefCell<DockConfig>>,
    on_refresh: &Rc<dyn Fn()>,
) {
    let drag = GestureDrag::new();
    drag.set_button(1);
    let drag_state: Rc<RefCell<Option<FolderDragState>>> = Rc::new(RefCell::new(None));

    {
        let fb = folders_box.clone();
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state.clone();
        drag.connect_drag_begin(move |_, start_x, start_y| {
            let mut idx = 0usize;
            let mut child = fb.first_child();
            let folders_len = cfg_rc.borrow().folders.len();
            while let Some(w) = child {
                if let Some(bounds) = w.compute_bounds(&fb) {
                    let hit = start_x >= f64::from(bounds.x())
                        && start_x <= f64::from(bounds.x() + bounds.width())
                        && start_y >= f64::from(bounds.y())
                        && start_y <= f64::from(bounds.y() + bounds.height());
                    if hit {
                        if let Some(folder_cfg) = cfg_rc.borrow().folders.get(idx) {
                            *st_rc.borrow_mut() = Some(FolderDragState {
                                widget: w,
                                folder_path: folder_cfg.path.clone(),
                                current_idx: idx,
                                total_folders: folders_len,
                                start_x,
                                start_y,
                                active: false,
                                will_remove: false,
                                order_changed: false,
                            });
                        }
                        break;
                    }
                }
                idx += 1;
                child = w.next_sibling();
            }
        });
    }

    {
        let fb = folders_box.clone();
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state.clone();
        drag.connect_drag_update(move |_, offset_x, offset_y| {
            let mut guard = st_rc.borrow_mut();
            let Some(st) = guard.as_mut() else {
                return;
            };
            let is_horizontal = fb.orientation() == Orientation::Horizontal;
            let dist = (offset_x * offset_x + offset_y * offset_y).sqrt();
            if !st.active && dist < 10.0 {
                return;
            }
            if !st.active {
                st.active = true;
                crate::hide_active_hover_tooltip();
                st.widget.add_css_class("dock-item-dragging");
            }
            let cross = if is_horizontal {
                offset_y.abs()
            } else {
                offset_x.abs()
            };
            st.will_remove = cross > 88.0;
            if st.will_remove {
                st.widget.add_css_class("dock-item-removing");
                return;
            }
            st.widget.remove_css_class("dock-item-removing");
            let pointer_main = if is_horizontal {
                st.start_x + offset_x
            } else {
                st.start_y + offset_y
            };
            let target_idx = crate::compute_pinned_insert_index(
                &fb,
                Some(&st.widget),
                st.total_folders,
                pointer_main,
            )
            .min(st.total_folders.saturating_sub(1));
            if target_idx != st.current_idx {
                let mut cfg = cfg_rc.borrow_mut();
                if cfg.move_folder(st.current_idx, target_idx) {
                    crate::reorder_box_child_to_index(&fb, &st.widget, target_idx);
                    st.current_idx = target_idx;
                    st.order_changed = true;
                }
            }
        });
    }

    {
        let cfg_rc = dock_config.clone();
        let st_rc = drag_state;
        let rf = on_refresh.clone();
        drag.connect_drag_end(move |_, _, _| {
            let Some(st) = st_rc.borrow_mut().take() else {
                return;
            };
            st.widget.remove_css_class("dock-item-dragging");
            st.widget.remove_css_class("dock-item-removing");
            if !st.active {
                return;
            }
            if st.will_remove {
                let mut cfg = cfg_rc.borrow_mut();
                if cfg.unpin_folder(&st.folder_path) {
                    let _ = cfg.save();
                    info!("📁 Carpeta eliminada del Dock por arrastre: {}", st.folder_path);
                    drop(cfg);
                    rf();
                }
            } else if st.order_changed {
                let _ = cfg_rc.borrow().save();
                rf();
            }
        });
    }

    folders_box.add_controller(drag);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_directory_tree_segments_from_root_to_nested_subfolders() {
        let root = Path::new("/home/cristian/Descargas");
        let root_segs = build_directory_tree_segments(root, root);
        assert_eq!(
            root_segs,
            vec![("Descargas".to_string(), PathBuf::from("/home/cristian/Descargas"))]
        );

        let nested = Path::new("/home/cristian/Descargas/Proyectos/malus-de");
        let nested_segs = build_directory_tree_segments(root, nested);
        assert_eq!(
            nested_segs,
            vec![
                ("Descargas".to_string(), PathBuf::from("/home/cristian/Descargas")),
                (
                    "Proyectos".to_string(),
                    PathBuf::from("/home/cristian/Descargas/Proyectos")
                ),
                (
                    "malus-de".to_string(),
                    PathBuf::from("/home/cristian/Descargas/Proyectos/malus-de")
                ),
            ]
        );
    }

    #[test]
    fn sorts_folder_entries_across_all_macos_modes() {
        let mk = |name: &str, is_dir: bool, ext: &str, added: u64, modified: u64| FolderEntry {
            name: name.to_string(),
            path: PathBuf::from(format!("/tmp/{name}")),
            is_dir,
            modified,
            created: modified,
            added,
            ext_lower: ext.to_string(),
        };
        let mut entries = vec![
            mk("zeta.png", false, "png", 10, 100),
            mk("Alfa", true, "", 50, 20),
            mk("beta.dmg", false, "dmg", 30, 200),
        ];

        sort_folder_entries(&mut entries, DockFolderSortBy::Name);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::DateAdded);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::DateModified);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["beta.dmg", "zeta.png", "Alfa"]
        );

        sort_folder_entries(&mut entries, DockFolderSortBy::Kind);
        assert_eq!(
            entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            vec!["Alfa", "beta.dmg", "zeta.png"]
        );
    }

    #[test]
    fn automatic_view_uses_fan_for_small_root_and_grid_otherwise() {
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 5, true),
            DockFolderViewAs::Fan
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 11, true),
            DockFolderViewAs::Grid
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::Automatic, 3, false),
            DockFolderViewAs::Grid
        );
        assert_eq!(
            resolve_effective_view(DockFolderViewAs::List, 3, true),
            DockFolderViewAs::List
        );
    }

    #[test]
    fn extracts_branches_folder_path_from_uri_and_plain_path() {
        let tmp = std::env::temp_dir().join("malus_dock_folder_uri_test dir");
        let _ = fs::create_dir_all(&tmp);
        let uri = format!(
            "malus-de-branches file://{}",
            tmp.to_string_lossy().replace(' ', "%20")
        );
        assert_eq!(extract_branches_folder_path(&uri), Some(tmp.clone()));
        let plain = format!("malus-de-branches \"{}\"", tmp.to_string_lossy());
        assert_eq!(extract_branches_folder_path(&plain), Some(tmp.clone()));
        let _ = fs::remove_dir_all(&tmp);
    }
}

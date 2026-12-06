use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, DropDown, Entry, EventControllerKey, GestureClick,
    Label, Orientation, Overlay, Separator, Stack,
};
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchRenameMode {
    ReplaceText,
    AddText,
    Format,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextPlacement {
    AfterName,
    BeforeName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameFormatKind {
    NameAndIndex,
    NameAndCounter,
    NameAndDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRenameOptions {
    pub mode: BatchRenameMode,
    pub find_text: String,
    pub replace_text: String,
    pub add_text: String,
    pub add_placement: TextPlacement,
    pub format_kind: NameFormatKind,
    pub format_placement: TextPlacement,
    pub custom_format: String,
    pub start_number: i64,
}

impl Default for BatchRenameOptions {
    fn default() -> Self {
        Self {
            mode: BatchRenameMode::Format,
            find_text: String::new(),
            replace_text: String::new(),
            add_text: String::new(),
            add_placement: TextPlacement::AfterName,
            format_kind: NameFormatKind::NameAndIndex,
            format_placement: TextPlacement::AfterName,
            custom_format: String::new(),
            start_number: 1,
        }
    }
}

/// Separa el nombre base y la extensión (incluyendo el punto) preservando carpetas y archivos ocultos.
pub fn split_stem_and_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    let search_from = if name.starts_with('.') { 1 } else { 0 };
    if let Some(rel_dot) = name[search_from..].rfind('.') {
        let dot_idx = search_from + rel_dot;
        if dot_idx > search_from && dot_idx + 1 < name.len() {
            return (&name[..dot_idx], &name[dot_idx..]);
        }
    }
    (name, "")
}

/// Genera una marca de fecha/hora compatible con nombres de archivo (`YYYY-MM-DD HH.MM.SS`).
pub fn format_current_date_stamp() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%d %H.%M.%S").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "2026-01-01 00.00.00".to_string())
}

/// Calcula el nombre resultante para un elemento según las opciones activas.
pub fn compute_target_name(
    item_name: &str,
    is_dir: bool,
    index_offset: usize,
    opts: &BatchRenameOptions,
    date_stamp: &str,
) -> String {
    let (stem, ext) = split_stem_and_ext(item_name, is_dir);
    match opts.mode {
        BatchRenameMode::ReplaceText => {
            if opts.find_text.is_empty() {
                item_name.to_string()
            } else {
                let replaced = stem.replace(&opts.find_text, &opts.replace_text);
                format!("{replaced}{ext}")
            }
        }
        BatchRenameMode::AddText => {
            if opts.add_text.is_empty() {
                item_name.to_string()
            } else {
                match opts.add_placement {
                    TextPlacement::BeforeName => format!("{}{stem}{ext}", opts.add_text),
                    TextPlacement::AfterName => format!("{stem}{}{ext}", opts.add_text),
                }
            }
        }
        BatchRenameMode::Format => {
            let num = opts.start_number.saturating_add(index_offset as i64);
            let token = match opts.format_kind {
                NameFormatKind::NameAndIndex => num.to_string(),
                NameFormatKind::NameAndCounter => {
                    if num < 0 {
                        format!("-{:05}", num.unsigned_abs())
                    } else {
                        format!("{num:05}")
                    }
                }
                NameFormatKind::NameAndDate => date_stamp.to_string(),
            };
            let base = opts.custom_format.as_str();
            let sep = if matches!(opts.format_kind, NameFormatKind::NameAndDate) && !base.is_empty()
            {
                " "
            } else {
                ""
            };
            match opts.format_placement {
                TextPlacement::AfterName => format!("{base}{sep}{token}{ext}"),
                TextPlacement::BeforeName => format!("{token}{sep}{base}{ext}"),
            }
        }
    }
}

fn is_valid_filename(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\0')
}

/// Planifica y valida todos los renombrados antes de tocar el disco.
/// Devuelve los pares `(origen, destino)` que efectivamente cambian de nombre.
pub fn plan_batch_rename(
    items: &[(PathBuf, bool)],
    opts: &BatchRenameOptions,
    date_stamp: &str,
) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let mut all_targets: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(items.len());
    let mut seen_targets: HashSet<PathBuf> = HashSet::with_capacity(items.len());
    let source_set: HashSet<PathBuf> = items.iter().map(|(p, _)| p.clone()).collect();

    for (idx, (src, is_dir)) in items.iter().enumerate() {
        let Some(parent) = src.parent() else {
            continue;
        };
        let Some(orig_name) = src.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        let new_name = compute_target_name(&orig_name, *is_dir, idx, opts, date_stamp);
        if !is_valid_filename(&new_name) {
            return Err(tf(
                "branches.batch_rename.err_invalid_name",
                &[("name", new_name.as_str())],
            ));
        }
        let dst = parent.join(&new_name);
        if !seen_targets.insert(dst.clone()) {
            return Err(tf(
                "branches.batch_rename.err_duplicate_target",
                &[("name", new_name.as_str())],
            ));
        }
        all_targets.push((src.clone(), dst));
    }

    let mut changes = Vec::new();
    for (src, dst) in all_targets {
        if src == dst {
            continue;
        }
        let collides_external =
            !source_set.contains(&dst) && (dst.exists() || dst.symlink_metadata().is_ok());
        if collides_external {
            let name = dst
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| dst.to_string_lossy().to_string());
            return Err(tf(
                "branches.batch_rename.err_conflict_exists",
                &[("name", name.as_str())],
            ));
        }
        changes.push((src, dst));
    }

    Ok(changes)
}

/// Ejecuta un renombrado por lotes en dos fases (origen -> temporal -> destino) para soportar
/// nombres solapados (`a -> b`, `b -> c`) y revertir limpiamente ante cualquier error.
pub fn execute_batch_rename(pairs: &[(PathBuf, PathBuf)]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if pairs.is_empty() {
        return Ok(Vec::new());
    }

    let pid = std::process::id();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Fase 1: mover cada origen a un nombre temporal único en su misma carpeta
    let mut staged: Vec<(PathBuf, PathBuf, PathBuf, bool)> = Vec::with_capacity(pairs.len());
    for (idx, (src, dst)) in pairs.iter().enumerate() {
        let Some(parent) = src.parent() else {
            continue;
        };
        let is_dir = src.is_dir();
        let mut attempt = 0u32;
        let tmp = loop {
            let candidate =
                parent.join(format!(".branches_batch_tmp_{pid}_{nonce}_{idx}_{attempt}"));
            if !candidate.exists() && candidate.symlink_metadata().is_err() {
                break candidate;
            }
            attempt = attempt.saturating_add(1);
        };
        if let Err(err) = fs::rename(src, &tmp) {
            for (orig, staged_tmp, _, _) in staged.into_iter().rev() {
                let _ = fs::rename(&staged_tmp, &orig);
            }
            return Err(tf(
                "branches.batch_rename.err_rename_failed",
                &[("error", &err.to_string())],
            ));
        }
        staged.push((src.clone(), tmp, dst.clone(), is_dir));
    }

    // Fase 2: mover cada temporal a su destino final y actualizar metadatos en SQLite
    let mut completed: Vec<(PathBuf, PathBuf, bool)> = Vec::with_capacity(staged.len());
    for (idx, (orig, tmp, dst, is_dir)) in staged.iter().enumerate() {
        if let Err(err) = fs::rename(tmp, dst) {
            // Revertir lo ya movido a destino y devolver todos los temporales a su origen
            for (done_orig, done_dst, _) in completed.into_iter().rev() {
                let _ = fs::rename(&done_dst, &done_orig);
            }
            for (rem_orig, rem_tmp, _, _) in staged[idx..].iter().rev() {
                let _ = fs::rename(rem_tmp, rem_orig);
            }
            return Err(tf(
                "branches.batch_rename.err_rename_failed",
                &[("error", &err.to_string())],
            ));
        }
        completed.push((orig.clone(), dst.clone(), *is_dir));
    }

    if let Ok(mut conn) = crate::db::open_db() {
        for (orig, dst, is_dir) in &completed {
            let _ = crate::db::rename_item_metadata(&mut conn, orig, dst, *is_dir);
        }
    }

    Ok(completed
        .into_iter()
        .map(|(orig, dst, _)| (orig, dst))
        .collect())
}

#[allow(deprecated)]
fn draw_batch_modal_surface(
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

fn make_macos_squircle_button(label: &str, primary: bool) -> (Overlay, Button) {
    let btn = Button::builder()
        .label(label)
        .has_frame(false)
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .css_classes([if primary {
            "branches-alert-ok-btn"
        } else {
            "branches-modal-secondary-btn"
        }])
        .build();

    let bg = DrawingArea::new();
    bg.set_can_target(false);
    bg.set_hexpand(true);
    bg.set_vexpand(true);
    let btn_weak = btn.downgrade();
    bg.set_draw_func(move |_, cr, w, h| {
        let width = w as f64;
        let height = h as f64;
        if width <= 2.0 || height <= 2.0 {
            return;
        }
        let flags = btn_weak
            .upgrade()
            .map(|b| b.state_flags())
            .unwrap_or(gtk4::StateFlags::empty());
        let hovered = flags.contains(gtk4::StateFlags::PRELIGHT);
        let active = flags.contains(gtk4::StateFlags::ACTIVE);
        let insensitive = flags.contains(gtk4::StateFlags::INSENSITIVE);
        let dark = libadwaita::StyleManager::default().is_dark();

        let _ = cr.save();
        cr.translate(0.5, 0.5);
        let btn_r = 8.5_f64.min((height - 1.0) * 0.45).max(4.0);
        crate::app_window::squircle_path(cr, width - 1.0, height - 1.0, btn_r);
        if primary {
            if insensitive {
                if dark {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
                } else {
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.055);
                }
                let _ = cr.fill();
            } else {
                let (r, g, b) = malus_de_common::config::load_accent_color();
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
            }
        } else {
            if dark {
                if active {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.22);
                } else if hovered {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.16);
                } else {
                    cr.set_source_rgba(1.0, 1.0, 1.0, 0.10);
                }
            } else if active {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.16);
            } else if hovered {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.11);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.075);
            }
            let _ = cr.fill_preserve();
            if dark {
                cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
            } else {
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.08);
            }
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
    });

    {
        let bg_state = bg.clone();
        btn.connect_state_flags_changed(move |_, _| {
            bg_state.queue_draw();
        });
    }

    let wrap = Overlay::builder()
        .halign(Align::Center)
        .valign(Align::Center)
        .hexpand(false)
        .vexpand(false)
        .build();
    wrap.set_child(Some(&bg));
    wrap.add_overlay(&btn);
    wrap.set_measure_overlay(&btn, true);
    (wrap, btn)
}

/// Presenta el cuadro de diálogo modal Tahoe para renombrar múltiples elementos seleccionados.
pub fn show_batch_rename_modal<F>(
    parent: &gtk4::Window,
    items: Vec<(PathBuf, bool)>,
    on_completed: F,
) where
    F: Fn(Vec<(PathBuf, PathBuf)>) + 'static,
{
    if items.len() < 2 {
        return;
    }

    let root_overlay = parent
        .child()
        .and_then(|c| c.downcast::<Overlay>().ok());

    let date_stamp = format_current_date_stamp();
    let initial_base = items
        .first()
        .and_then(|(p, is_dir)| {
            let name = p.file_name()?.to_string_lossy().to_string();
            let (stem, _) = split_stem_and_ext(&name, *is_dir);
            Some(stem.to_string())
        })
        .unwrap_or_default();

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
    surface.set_draw_func(draw_batch_modal_surface);
    card_overlay.set_child(Some(&surface));

    let root_box = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(0)
        .width_request(606)
        .css_classes(["branches-batch-modal-root"])
        .build();

    // Cabecera superior: "Renombrar elementos de Branches:" + divisor horizontal sutil
    let header_lbl = Label::builder()
        .label(t("branches.batch_rename.title"))
        .halign(Align::Start)
        .xalign(0.0)
        .margin_top(12)
        .margin_bottom(9)
        .margin_start(18)
        .margin_end(18)
        .css_classes(["branches-batch-title"])
        .build();
    root_box.append(&header_lbl);

    let top_sep = Separator::new(Orientation::Horizontal);
    top_sep.add_css_class("branches-batch-sep");
    root_box.append(&top_sep);

    let body = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(10)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(18)
        .margin_end(18)
        .build();

    // Fila superior: Selector de modo + controles en línea para "Reemplazar texto" y "Agregar texto"
    let top_row = GtkBox::new(Orientation::Horizontal, 8);
    let mode_dd = DropDown::from_strings(&[
        t("branches.batch_rename.mode_replace"),
        t("branches.batch_rename.mode_add"),
        t("branches.batch_rename.mode_format"),
    ]);
    mode_dd.set_halign(Align::Start);
    mode_dd.set_valign(Align::Center);
    mode_dd.set_width_request(142);
    mode_dd.set_selected(2); // Formato por defecto
    mode_dd.add_css_class("branches-batch-dropdown");
    top_row.append(&mode_dd);

    let inline_stack = Stack::builder()
        .hexpand(true)
        .vhomogeneous(false)
        .hhomogeneous(false)
        .visible(false)
        .build();

    // --- Modo 0: Reemplazar texto (misma fila horizontal, ancho ~606 px) ---
    let replace_row = GtkBox::new(Orientation::Horizontal, 8);
    let find_box = GtkBox::new(Orientation::Horizontal, 6);
    find_box.set_hexpand(true);
    let find_lbl = Label::builder()
        .label(t("branches.batch_rename.find_label"))
        .halign(Align::End)
        .css_classes(["branches-batch-field-label"])
        .build();
    let find_entry = Entry::builder()
        .hexpand(true)
        .width_chars(10)
        .max_width_chars(14)
        .css_classes(["branches-batch-entry"])
        .build();
    find_box.append(&find_lbl);
    find_box.append(&find_entry);

    let repl_box = GtkBox::new(Orientation::Horizontal, 6);
    repl_box.set_hexpand(true);
    let repl_lbl = Label::builder()
        .label(t("branches.batch_rename.replace_label"))
        .halign(Align::End)
        .css_classes(["branches-batch-field-label"])
        .build();
    let replace_entry = Entry::builder()
        .hexpand(true)
        .width_chars(10)
        .max_width_chars(14)
        .css_classes(["branches-batch-entry"])
        .build();
    repl_box.append(&repl_lbl);
    repl_box.append(&replace_entry);

    replace_row.append(&find_box);
    replace_row.append(&repl_box);
    inline_stack.add_named(&replace_row, Some("replace"));

    // --- Modo 1: Agregar texto (misma fila horizontal, compacto ~506 px como en la referencia) ---
    let add_row = GtkBox::new(Orientation::Horizontal, 8);
    let add_entry = Entry::builder()
        .hexpand(true)
        .width_chars(14)
        .max_width_chars(20)
        .css_classes(["branches-batch-entry"])
        .build();
    let add_where_dd = DropDown::from_strings(&[
        t("branches.batch_rename.where_after"),
        t("branches.batch_rename.where_before"),
    ]);
    add_where_dd.set_width_request(152);
    add_where_dd.set_selected(0);
    add_where_dd.add_css_class("branches-batch-dropdown");
    add_row.append(&add_entry);
    add_row.append(&add_where_dd);
    inline_stack.add_named(&add_row, Some("add"));

    top_row.append(&inline_stack);
    body.append(&top_row);

    // --- Modo 2: Formato (2 filas alineadas con SizeGroup, ancho ~606 px igual a la referencia) ---
    let left_lbl_group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    let right_lbl_group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    let left_ctrl_group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);
    let right_ctrl_group = gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal);

    let format_box = GtkBox::new(Orientation::Vertical, 10);

    let fmt_row1 = GtkBox::new(Orientation::Horizontal, 14);
    let fmt_left1 = GtkBox::new(Orientation::Horizontal, 8);
    fmt_left1.set_hexpand(true);
    let fmt_name_lbl = Label::builder()
        .label(t("branches.batch_rename.format_name_label"))
        .halign(Align::End)
        .xalign(1.0)
        .css_classes(["branches-batch-field-label"])
        .build();
    left_lbl_group.add_widget(&fmt_name_lbl);
    let format_kind_dd = DropDown::from_strings(&[
        t("branches.batch_rename.format_name_index"),
        t("branches.batch_rename.format_name_counter"),
        t("branches.batch_rename.format_name_date"),
    ]);
    format_kind_dd.set_hexpand(true);
    format_kind_dd.set_width_request(148);
    format_kind_dd.set_selected(0);
    format_kind_dd.add_css_class("branches-batch-dropdown");
    left_ctrl_group.add_widget(&format_kind_dd);
    fmt_left1.append(&fmt_name_lbl);
    fmt_left1.append(&format_kind_dd);

    let fmt_right1 = GtkBox::new(Orientation::Horizontal, 8);
    fmt_right1.set_hexpand(true);
    let where_lbl = Label::builder()
        .label(t("branches.batch_rename.where_label"))
        .halign(Align::End)
        .xalign(1.0)
        .css_classes(["branches-batch-field-label"])
        .build();
    right_lbl_group.add_widget(&where_lbl);
    let format_where_dd = DropDown::from_strings(&[
        t("branches.batch_rename.where_after"),
        t("branches.batch_rename.where_before"),
    ]);
    format_where_dd.set_hexpand(true);
    format_where_dd.set_width_request(152);
    format_where_dd.set_selected(0);
    format_where_dd.add_css_class("branches-batch-dropdown");
    right_ctrl_group.add_widget(&format_where_dd);
    fmt_right1.append(&where_lbl);
    fmt_right1.append(&format_where_dd);

    fmt_row1.append(&fmt_left1);
    fmt_row1.append(&fmt_right1);
    format_box.append(&fmt_row1);

    let fmt_row2 = GtkBox::new(Orientation::Horizontal, 14);
    let fmt_left2 = GtkBox::new(Orientation::Horizontal, 8);
    fmt_left2.set_hexpand(true);
    let custom_lbl = Label::builder()
        .label(t("branches.batch_rename.custom_format_label"))
        .halign(Align::End)
        .xalign(1.0)
        .css_classes(["branches-batch-field-label"])
        .build();
    left_lbl_group.add_widget(&custom_lbl);
    let custom_entry = Entry::builder()
        .hexpand(true)
        .width_chars(14)
        .max_width_chars(18)
        .text(&initial_base)
        .css_classes(["branches-batch-entry"])
        .build();
    left_ctrl_group.add_widget(&custom_entry);
    fmt_left2.append(&custom_lbl);
    fmt_left2.append(&custom_entry);

    let fmt_right2 = GtkBox::new(Orientation::Horizontal, 8);
    fmt_right2.set_hexpand(true);
    let start_lbl = Label::builder()
        .label(t("branches.batch_rename.start_numbers_label"))
        .halign(Align::End)
        .xalign(1.0)
        .css_classes(["branches-batch-field-label"])
        .build();
    right_lbl_group.add_widget(&start_lbl);
    let start_entry = Entry::builder()
        .hexpand(true)
        .width_chars(10)
        .max_width_chars(14)
        .text("1")
        .css_classes(["branches-batch-entry"])
        .build();
    right_ctrl_group.add_widget(&start_entry);
    fmt_right2.append(&start_lbl);
    fmt_right2.append(&start_entry);

    fmt_row2.append(&fmt_left2);
    fmt_row2.append(&fmt_right2);
    format_box.append(&fmt_row2);

    body.append(&format_box);
    root_box.append(&body);

    let bottom_sep = Separator::new(Orientation::Horizontal);
    bottom_sep.add_css_class("branches-batch-sep");
    root_box.append(&bottom_sep);

    // Pie: "Ejemplo: ..." a la izquierda (sin ensanchar el modal) + [Cancelar] [Renombrar]
    let footer = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(10)
        .margin_top(10)
        .margin_bottom(12)
        .margin_start(18)
        .margin_end(18)
        .build();

    let preview_lbl = Label::builder()
        .halign(Align::Start)
        .xalign(0.0)
        .hexpand(true)
        .width_chars(12)
        .max_width_chars(34)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["branches-batch-preview"])
        .build();
    footer.append(&preview_lbl);

    let (cancel_wrap, cancel_btn) = make_macos_squircle_button(t("branches.dialogs.cancel"), false);
    let (rename_wrap, rename_btn) = make_macos_squircle_button(t("branches.dialogs.rename"), true);
    cancel_btn.set_width_request(82);
    rename_btn.set_width_request(86);
    footer.append(&cancel_wrap);
    footer.append(&rename_wrap);
    root_box.append(&footer);

    card_overlay.add_overlay(&root_box);
    card_overlay.set_measure_overlay(&root_box, true);

    // Lector de opciones actuales desde los controles del modal
    let read_options: Rc<dyn Fn() -> BatchRenameOptions> = {
        let mode_dd = mode_dd.clone();
        let find_entry = find_entry.clone();
        let replace_entry = replace_entry.clone();
        let add_entry = add_entry.clone();
        let add_where_dd = add_where_dd.clone();
        let format_kind_dd = format_kind_dd.clone();
        let format_where_dd = format_where_dd.clone();
        let custom_entry = custom_entry.clone();
        let start_entry = start_entry.clone();
        Rc::new(move || {
            let mode = match mode_dd.selected() {
                0 => BatchRenameMode::ReplaceText,
                1 => BatchRenameMode::AddText,
                _ => BatchRenameMode::Format,
            };
            let add_placement = if add_where_dd.selected() == 1 {
                TextPlacement::BeforeName
            } else {
                TextPlacement::AfterName
            };
            let format_kind = match format_kind_dd.selected() {
                1 => NameFormatKind::NameAndCounter,
                2 => NameFormatKind::NameAndDate,
                _ => NameFormatKind::NameAndIndex,
            };
            let format_placement = if format_where_dd.selected() == 1 {
                TextPlacement::BeforeName
            } else {
                TextPlacement::AfterName
            };
            let start_number = start_entry.text().trim().parse::<i64>().unwrap_or(1);
            BatchRenameOptions {
                mode,
                find_text: find_entry.text().to_string(),
                replace_text: replace_entry.text().to_string(),
                add_text: add_entry.text().to_string(),
                add_placement,
                format_kind,
                format_placement,
                custom_format: custom_entry.text().to_string(),
                start_number,
            }
        })
    };

    let items_rc = Rc::new(items);
    let date_stamp_rc = Rc::new(date_stamp);
    let planned_changes: Rc<RefCell<Result<Vec<(PathBuf, PathBuf)>, String>>> =
        Rc::new(RefCell::new(Ok(Vec::new())));

    let refresh_preview: Rc<dyn Fn()> = {
        let read_opts = read_options.clone();
        let items_c = items_rc.clone();
        let stamp_c = date_stamp_rc.clone();
        let preview_c = preview_lbl.clone();
        let rename_btn_c = rename_btn.clone();
        let planned_c = planned_changes.clone();
        let start_box_c = fmt_right2.clone();
        Rc::new(move || {
            let opts = read_opts();
            start_box_c.set_visible(opts.format_kind != NameFormatKind::NameAndDate);

            let sample_name = items_c
                .first()
                .and_then(|(p, is_dir)| {
                    let orig = p.file_name()?.to_string_lossy().to_string();
                    Some(compute_target_name(&orig, *is_dir, 0, &opts, &stamp_c))
                })
                .unwrap_or_default();

            let plan = plan_batch_rename(&items_c, &opts, &stamp_c);
            match &plan {
                Ok(changes) => {
                    preview_c.remove_css_class("branches-batch-preview-error");
                    preview_c.set_label(&tf(
                        "branches.batch_rename.example_prefix",
                        &[("name", sample_name.as_str())],
                    ));
                    rename_btn_c.set_sensitive(!changes.is_empty());
                }
                Err(msg) => {
                    preview_c.add_css_class("branches-batch-preview-error");
                    preview_c.set_label(msg);
                    rename_btn_c.set_sensitive(false);
                }
            }
            *planned_c.borrow_mut() = plan;
        })
    };

    {
        let inline_c = inline_stack.clone();
        let format_c = format_box.clone();
        let root_c = root_box.clone();
        let preview_c = preview_lbl.clone();
        let find_c = find_entry.clone();
        let add_c = add_entry.clone();
        let custom_c = custom_entry.clone();
        let refresh_c = refresh_preview.clone();
        mode_dd.connect_selected_notify(move |dd| {
            match dd.selected() {
                0 => {
                    format_c.set_visible(false);
                    inline_c.set_visible(true);
                    inline_c.set_visible_child_name("replace");
                    root_c.set_width_request(606);
                    preview_c.set_max_width_chars(34);
                    find_c.grab_focus();
                }
                1 => {
                    format_c.set_visible(false);
                    inline_c.set_visible(true);
                    inline_c.set_visible_child_name("add");
                    root_c.set_width_request(506);
                    preview_c.set_max_width_chars(24);
                    add_c.grab_focus();
                }
                _ => {
                    inline_c.set_visible(false);
                    format_c.set_visible(true);
                    root_c.set_width_request(606);
                    preview_c.set_max_width_chars(34);
                    custom_c.grab_focus();
                }
            }
            refresh_c();
        });
    }
    for dd in [&add_where_dd, &format_kind_dd, &format_where_dd] {
        let refresh_c = refresh_preview.clone();
        dd.connect_selected_notify(move |_| refresh_c());
    }
    for entry in [
        &find_entry,
        &replace_entry,
        &add_entry,
        &custom_entry,
        &start_entry,
    ] {
        let refresh_c = refresh_preview.clone();
        entry.connect_changed(move |_| refresh_c());
    }

    refresh_preview();

    let dismiss_slot: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let parent_win = parent.clone();
    let on_done_rc: Rc<dyn Fn(Vec<(PathBuf, PathBuf)>)> = Rc::new(on_completed);

    let trigger_rename: Rc<dyn Fn()> = {
        let planned_c = planned_changes.clone();
        let dismiss_c = dismiss_slot.clone();
        let parent_c = parent_win.clone();
        let on_done_c = on_done_rc.clone();
        Rc::new(move || {
            let plan = planned_c.borrow().clone();
            let Ok(pairs) = plan else {
                return;
            };
            if pairs.is_empty() {
                return;
            }
            if let Some(cb) = dismiss_c.borrow().as_ref() {
                cb();
            }
            match execute_batch_rename(&pairs) {
                Ok(executed) => {
                    if !executed.is_empty() {
                        on_done_c(executed);
                    }
                }
                Err(err) => {
                    let is_perm = crate::fs_backend::is_permission_error_message(&err);
                    let title = if is_perm {
                        t("branches.errors.operation_permission_title")
                    } else {
                        t("branches.errors.operation_failed_title")
                    };
                    crate::app_window::show_branches_alert_modal(
                        Some(&parent_c),
                        title,
                        &err,
                        is_perm,
                    );
                }
            }
        })
    };

    for entry in [
        &find_entry,
        &replace_entry,
        &add_entry,
        &custom_entry,
        &start_entry,
    ] {
        let run_c = trigger_rename.clone();
        entry.connect_activate(move |_| run_c());
    }
    {
        let run_c = trigger_rename.clone();
        rename_btn.connect_clicked(move |_| run_c());
    }

    if let Some(root_overlay) = root_overlay {
        let backdrop = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .halign(Align::Fill)
            .valign(Align::Fill)
            .hexpand(true)
            .vexpand(true)
            .can_focus(true)
            .css_classes(["branches-alert-backdrop"])
            .build();

        let absorb_click = GestureClick::new();
        absorb_click.set_button(0);
        let backdrop_pick = backdrop.clone();
        let card_pick = card_overlay.clone();
        absorb_click.connect_pressed(move |g, _, x, y| {
            if let Some(picked) = backdrop_pick.pick(x, y, gtk4::PickFlags::DEFAULT) {
                let card_w: &gtk4::Widget = card_pick.upcast_ref();
                if picked == *card_w || picked.is_ancestor(card_w) {
                    return;
                }
            }
            g.set_state(gtk4::EventSequenceState::Claimed);
        });
        backdrop.add_controller(absorb_click);

        card_overlay.set_vexpand(true);
        backdrop.append(&card_overlay);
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
        *dismiss_slot.borrow_mut() = Some(dismiss.clone());

        {
            let dismiss_c = dismiss.clone();
            cancel_btn.connect_clicked(move |_| dismiss_c());
        }

        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let dismiss_k = dismiss.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                dismiss_k();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        backdrop.add_controller(key_ctrl);

        let custom_focus = custom_entry.clone();
        glib::idle_add_local_once(move || {
            custom_focus.grab_focus();
            custom_focus.select_region(0, -1);
        });
    } else {
        let fallback_win = gtk4::Window::builder()
            .transient_for(parent)
            .destroy_with_parent(true)
            .modal(true)
            .decorated(false)
            .resizable(false)
            .css_classes(["branches-alert-fallback-window"])
            .build();
        fallback_win.set_child(Some(&card_overlay));
        let win_c = fallback_win.clone();
        let dismiss: Rc<dyn Fn()> = Rc::new(move || win_c.close());
        *dismiss_slot.borrow_mut() = Some(dismiss.clone());
        {
            let dismiss_c = dismiss.clone();
            cancel_btn.connect_clicked(move |_| dismiss_c());
        }
        fallback_win.present();
        custom_entry.grab_focus();
        custom_entry.select_region(0, -1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_target_name_supports_replace_add_and_format_modes() {
        let mut opts = BatchRenameOptions {
            mode: BatchRenameMode::ReplaceText,
            find_text: "Captura".to_string(),
            replace_text: "Foto".to_string(),
            ..Default::default()
        };
        assert_eq!(
            compute_target_name("Captura 1.png", false, 0, &opts, "2026-12-02 08.52.00"),
            "Foto 1.png"
        );

        opts.mode = BatchRenameMode::AddText;
        opts.add_text = "_final".to_string();
        opts.add_placement = TextPlacement::AfterName;
        assert_eq!(
            compute_target_name("doc.pdf", false, 0, &opts, "2026-12-02 08.52.00"),
            "doc_final.pdf"
        );
        opts.add_placement = TextPlacement::BeforeName;
        opts.add_text = "2026_".to_string();
        assert_eq!(
            compute_target_name("v1.2", true, 0, &opts, "2026-12-02 08.52.00"),
            "2026_v1.2"
        );

        opts.mode = BatchRenameMode::Format;
        opts.format_kind = NameFormatKind::NameAndIndex;
        opts.format_placement = TextPlacement::AfterName;
        opts.custom_format = "fonder-on-dock".to_string();
        opts.start_number = 4;
        assert_eq!(
            compute_target_name("orig.png", false, 0, &opts, "2026-12-02 08.52.00"),
            "fonder-on-dock4.png"
        );

        opts.format_kind = NameFormatKind::NameAndCounter;
        opts.start_number = 1;
        assert_eq!(
            compute_target_name("orig.png", false, 2, &opts, "2026-12-02 08.52.00"),
            "fonder-on-dock00003.png"
        );

        opts.format_kind = NameFormatKind::NameAndDate;
        opts.format_placement = TextPlacement::BeforeName;
        assert_eq!(
            compute_target_name("orig.png", false, 0, &opts, "2026-12-02 08.52.00"),
            "2026-12-02 08.52.00 fonder-on-dock.png"
        );
    }

    #[test]
    fn execute_batch_rename_handles_overlapping_targets_and_detects_conflicts() {
        let dir = std::env::temp_dir().join(format!(
            "malus_branches_batch_rename_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("img1.png");
        let p2 = dir.join("img2.png");
        let p3 = dir.join("other.png");
        fs::write(&p1, "one").unwrap();
        fs::write(&p2, "two").unwrap();
        fs::write(&p3, "external").unwrap();

        // Solapamiento: img1 -> img2, img2 -> img3
        let opts = BatchRenameOptions {
            mode: BatchRenameMode::Format,
            format_kind: NameFormatKind::NameAndIndex,
            format_placement: TextPlacement::AfterName,
            custom_format: "img".to_string(),
            start_number: 2,
            ..Default::default()
        };
        let plan = plan_batch_rename(
            &[(p1.clone(), false), (p2.clone(), false)],
            &opts,
            "2026-12-02",
        )
        .expect("Debe permitir nombres solapados dentro del lote");
        let executed = execute_batch_rename(&plan).expect("Renombrado en dos fases debe funcionar");
        assert_eq!(executed.len(), 2);
        assert_eq!(fs::read_to_string(dir.join("img2.png")).unwrap(), "one");
        assert_eq!(fs::read_to_string(dir.join("img3.png")).unwrap(), "two");

        // Conflicto contra archivo externo (other.png)
        let conflict_opts = BatchRenameOptions {
            mode: BatchRenameMode::ReplaceText,
            find_text: "img2".to_string(),
            replace_text: "other".to_string(),
            ..Default::default()
        };
        let conflict = plan_batch_rename(
            &[(dir.join("img2.png"), false), (dir.join("img3.png"), false)],
            &conflict_opts,
            "2026-12-02",
        );
        assert!(conflict.is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}

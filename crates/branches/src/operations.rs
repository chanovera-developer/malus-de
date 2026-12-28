use gio::prelude::*;
use gtk4::gdk::prelude::DisplayExt;
use malus_de_common::i18n::{t, tf};
use std::cell::RefCell;
use std::ffi::CString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardAction {
    Copy,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardPayload {
    pub action: ClipboardAction,
    pub paths: Vec<PathBuf>,
}

thread_local! {
    static FILE_CLIPBOARD: RefCell<Option<ClipboardPayload>> = const { RefCell::new(None) };
}

pub fn encode_gnome_copied_files(action: &ClipboardAction, paths: &[PathBuf]) -> String {
    let op = match action {
        ClipboardAction::Copy => "copy",
        ClipboardAction::Cut => "cut",
    };
    let mut lines = Vec::with_capacity(paths.len() + 1);
    lines.push(op.to_string());
    for p in paths {
        lines.push(gio::File::for_path(p).uri().to_string());
    }
    lines.join("\n")
}

pub fn parse_gnome_copied_files(text: &str) -> Option<ClipboardPayload> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let op = lines.next()?;
    let action = match op {
        "copy" => ClipboardAction::Copy,
        "cut" => ClipboardAction::Cut,
        _ => return None,
    };
    let paths: Vec<PathBuf> = lines
        .filter_map(|uri| {
            if uri.starts_with('#') {
                return None;
            }
            if uri.contains("://") {
                gio::File::for_uri(uri).path()
            } else {
                Some(PathBuf::from(uri))
            }
        })
        .collect();
    if paths.is_empty() {
        None
    } else {
        Some(ClipboardPayload { action, paths })
    }
}

pub fn parse_uri_list(text: &str) -> Option<ClipboardPayload> {
    let paths: Vec<PathBuf> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            if line.contains("://") {
                gio::File::for_uri(line).path()
            } else if line.starts_with('/') {
                Some(PathBuf::from(line))
            } else {
                None
            }
        })
        .collect();
    if paths.is_empty() {
        None
    } else {
        Some(ClipboardPayload {
            action: ClipboardAction::Copy,
            paths,
        })
    }
}

pub fn set_clipboard(action: ClipboardAction, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let gnome_payload = encode_gnome_copied_files(&action, &paths);
    let uri_list: String = paths
        .iter()
        .map(|p| format!("{}\r\n", gio::File::for_path(p).uri()))
        .collect();

    FILE_CLIPBOARD.with(|slot| {
        *slot.borrow_mut() = Some(ClipboardPayload { action, paths });
    });

    if let Some(display) = gtk4::gdk::Display::default() {
        let provider = gtk4::gdk::ContentProvider::new_union(&[
            gtk4::gdk::ContentProvider::for_bytes(
                "x-special/gnome-copied-files",
                &glib::Bytes::from_owned(gnome_payload),
            ),
            gtk4::gdk::ContentProvider::for_bytes(
                "text/uri-list",
                &glib::Bytes::from_owned(uri_list),
            ),
        ]);
        let _ = display.clipboard().set_content(Some(&provider));
    }
}

pub fn get_clipboard_payload() -> Option<ClipboardPayload> {
    FILE_CLIPBOARD.with(|slot| slot.borrow().clone())
}

pub fn clear_clipboard() {
    let had_local = FILE_CLIPBOARD.with(|slot| slot.borrow_mut().take().is_some());
    if had_local {
        if let Some(display) = gtk4::gdk::Display::default() {
            let formats = display.clipboard().formats();
            if formats.contain_mime_type("x-special/gnome-copied-files") {
                let _ = display
                    .clipboard()
                    .set_content(None::<&gtk4::gdk::ContentProvider>);
            }
        }
    }
}

pub fn has_clipboard_files() -> bool {
    if let Some(display) = gtk4::gdk::Display::default() {
        let formats = display.clipboard().formats();
        if formats.contain_mime_type("x-special/gnome-copied-files")
            || formats.contain_mime_type("text/uri-list")
        {
            return true;
        }
        return false;
    }
    get_clipboard_payload().is_some()
}

pub fn read_clipboard_payload_async<F: FnOnce(Option<ClipboardPayload>) + 'static>(on_payload: F) {
    let Some(display) = gtk4::gdk::Display::default() else {
        on_payload(get_clipboard_payload());
        return;
    };

    let clipboard = display.clipboard();
    let formats = clipboard.formats();
    let has_gnome = formats.contain_mime_type("x-special/gnome-copied-files");
    let has_uri = formats.contain_mime_type("text/uri-list");
    if !has_gnome && !has_uri {
        on_payload(None);
        return;
    }

    if clipboard.is_local() {
        on_payload(get_clipboard_payload());
        return;
    }

    glib::MainContext::default().spawn_local(async move {
        let payload = if let Ok((stream, mime)) = clipboard
            .read_future(
                &["x-special/gnome-copied-files", "text/uri-list"],
                glib::Priority::DEFAULT,
            )
            .await
        {
            let mut raw = Vec::new();
            loop {
                let buf = vec![0u8; 65536];
                match stream.read_future(buf, glib::Priority::DEFAULT).await {
                    Ok((chunk, n)) if n > 0 => {
                        raw.extend_from_slice(&chunk[..n]);
                        if raw.len() >= 4 * 1024 * 1024 {
                            break;
                        }
                    }
                    _ => break,
                }
            }
            let text = String::from_utf8_lossy(&raw);
            if mime.as_str() == "x-special/gnome-copied-files" {
                parse_gnome_copied_files(&text)
            } else {
                parse_uri_list(&text)
            }
        } else {
            None
        };
        on_payload(payload);
    });
}

#[allow(dead_code)]
pub fn paste_from_clipboard_async<F: Fn(bool) + 'static>(dest_dir: PathBuf, on_done: F) {
    read_clipboard_payload_async(move |payload| {
        if let Some(payload) = payload {
            let is_cut = payload.action == ClipboardAction::Cut;
            let pasted = paste_payload_into(&payload, &dest_dir).unwrap_or_default();
            if is_cut && !pasted.is_empty() {
                clear_clipboard();
            }
            on_done(!pasted.is_empty());
        } else {
            on_done(false);
        }
    });
}

pub fn is_path_cut(path: &Path) -> bool {
    FILE_CLIPBOARD.with(|slot| {
        slot.borrow().as_ref().is_some_and(|p| {
            p.action == ClipboardAction::Cut && p.paths.iter().any(|cut_p| cut_p == path)
        })
    })
}

/// Codifica una ruta según la especificación FreeDesktop Trash (RFC 3986 conservando `/`).
fn percent_encode_trash_path(path: &Path) -> String {
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn format_local_trash_deletion_date() -> String {
    glib::DateTime::now_local()
        .ok()
        .and_then(|dt| dt.format("%Y-%m-%dT%H:%M:%S").ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "1970-01-01T00:00:00".to_string())
}

fn can_modify_parent_dir(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(c_parent) = CString::new(parent.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe { libc::access(c_parent.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
}

fn copy_entry_preserving_links(src: &Path, dst: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    let ft = meta.file_type();
    if ft.is_symlink() {
        let target = fs::read_link(src)?;
        std::os::unix::fs::symlink(target, dst)?;
        return Ok(());
    }
    if ft.is_dir() {
        fs::create_dir_all(dst)?;
        let _ = fs::set_permissions(dst, meta.permissions());
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_entry_preserving_links(&child_src, &child_dst)?;
        }
        return Ok(());
    }
    fs::copy(src, dst)?;
    let _ = fs::set_permissions(dst, meta.permissions());
    Ok(())
}

fn remove_entry_best_effort(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Mueve un archivo, enlace simbólico o carpeta completa incluso entre puntos de montaje o
/// subvolúmenes Btrfs distintos (p. ej. `/var/www/html` ↔ `/home`), usando `rename` cuando es
/// posible y copia recursiva + borrado con reversión segura en caso de `EXDEV`.
pub fn move_entry_cross_fs(src: &Path, dst: &Path) -> Result<(), String> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    if !can_modify_parent_dir(src) {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
    }
    copy_entry_preserving_links(src, dst).map_err(|e| {
        let _ = remove_entry_best_effort(dst);
        e.to_string()
    })?;
    if let Err(err) = remove_entry_best_effort(src) {
        let _ = remove_entry_best_effort(dst);
        return Err(err.to_string());
    }
    Ok(())
}

/// Mueve un elemento a la papelera de usuario (`trash_base`) creando su `.trashinfo` estándar
/// de FreeDesktop. Sirve como respaldo automático cuando `gio::File::trash()` falla por estar el
/// archivo en otro subvolumen/partición sin `/.Trash-$UID` escribible (p. ej. `/var/www/html/...`).
pub fn trash_item_in(path: &Path, trash_base: &Path) -> Result<PathBuf, String> {
    if fs::symlink_metadata(path).is_err() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound).to_string());
    }
    if !can_modify_parent_dir(path) {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
    }

    let files_dir = trash_base.join("files");
    let info_dir = trash_base.join("info");
    fs::create_dir_all(&files_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&info_dir).map_err(|e| e.to_string())?;

    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let base_name = abs_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| t("branches.jobs.err_invalid_original_path").to_string())?;

    let encoded_path = percent_encode_trash_path(&abs_path);
    let deletion_date = format_local_trash_deletion_date();
    let info_content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encoded_path, deletion_date
    );

    let mut chosen_name = None;
    let mut chosen_info_path = None;
    for suffix in 1u32..100_000 {
        let candidate = if suffix == 1 {
            base_name.clone()
        } else {
            format!("{}.{}", base_name, suffix)
        };
        let dest_files = files_dir.join(&candidate);
        let dest_info = info_dir.join(format!("{}.trashinfo", candidate));
        if fs::symlink_metadata(&dest_files).is_ok() {
            continue;
        }
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest_info)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(info_content.as_bytes()) {
                    let _ = fs::remove_file(&dest_info);
                    return Err(e.to_string());
                }
                chosen_name = Some(candidate);
                chosen_info_path = Some(dest_info);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }

    let (name, info_path) = match (chosen_name, chosen_info_path) {
        (Some(n), Some(p)) => (n, p),
        _ => return Err("No se pudo reservar un nombre único en la papelera".to_string()),
    };

    let dest_files = files_dir.join(&name);
    if let Err(err) = move_entry_cross_fs(&abs_path, &dest_files) {
        let _ = fs::remove_file(&info_path);
        return Err(err);
    }

    Ok(dest_files)
}

/// Enviar elemento a la Papelera mediante GIO (FreeDesktop Trash) con respaldo automático hacia
/// la papelera del usuario (`~/.local/share/Trash`) cuando el archivo reside en otro subvolumen
/// o punto de montaje sin `/.Trash-$UID` accesible (p. ej. `/var/www/html/...`).
/// Devuelve `Ok(Some(dest_path))` cuando se usó el respaldo con ruta conocida, o `Ok(None)` cuando GIO lo movió.
pub fn trash_item_with_dest(path: &Path) -> Result<Option<PathBuf>, String> {
    let file = gio::File::for_path(path);
    match file.trash(gio::Cancellable::NONE) {
        Ok(()) => Ok(None),
        Err(gio_err) => {
            if is_in_trash_dir(path) {
                return Err(tf(
                    "branches.jobs.err_trash",
                    &[("error", &gio_err.to_string())],
                ));
            }
            trash_item_in(path, &trash_base_dir())
                .map(Some)
                .map_err(|fallback_err| {
                    tf(
                        "branches.jobs.err_trash",
                        &[("error", &format!("{} ({})", gio_err, fallback_err))],
                    )
                })
        }
    }
}

/// Enviar elemento a la Papelera mediante GIO (cumple especificación FreeDesktop Trash,
/// con respaldo entre puntos de montaje hacia `~/.local/share/Trash`).
pub fn trash_item(path: &Path) -> Result<(), String> {
    trash_item_with_dest(path).map(|_| ())
}

/// Directorio base FreeDesktop de la Papelera (`$XDG_DATA_HOME/Trash` o `~/.local/share/Trash`).
pub fn trash_base_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("Trash");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join(".local/share/Trash")
}

pub fn trash_files_dir() -> PathBuf {
    trash_base_dir().join("files")
}

pub fn is_in_trash_dir(path: &Path) -> bool {
    let files_dir = trash_files_dir();
    path == files_dir || path.starts_with(&files_dir) || path.ends_with("Trash/files")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashInfo {
    pub original_path: PathBuf,
    pub deletion_date: Option<String>,
}

fn percent_decode_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_trash_info_in(trash_base: &Path, trash_item_path: &Path) -> Option<TrashInfo> {
    let name = trash_item_path.file_name()?.to_string_lossy();
    let info_path = trash_base.join("info").join(format!("{}.trashinfo", name));
    let content = fs::read_to_string(&info_path).ok()?;
    let mut in_section = false;
    let mut path_val: Option<String> = None;
    let mut date_val: Option<String> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "[Trash Info]" {
            in_section = true;
            continue;
        }
        if trimmed.starts_with('[') {
            in_section = false;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Path=") {
            path_val = Some(percent_decode_path(rest));
        } else if let Some(rest) = trimmed.strip_prefix("DeletionDate=") {
            date_val = Some(rest.to_string());
        }
    }

    let decoded = path_val?;
    let p = PathBuf::from(&decoded);
    let original_path = if p.is_absolute() {
        p
    } else if let Some(data_home) = trash_base.parent() {
        data_home.join(p)
    } else {
        p
    };

    Some(TrashInfo {
        original_path,
        deletion_date: date_val,
    })
}

pub fn restore_from_trash_in(trash_base: &Path, trash_item_path: &Path) -> Result<PathBuf, String> {
    let info = parse_trash_info_in(trash_base, trash_item_path)
        .ok_or_else(|| t("branches.jobs.err_trashinfo_missing").to_string())?;
    let mut target = info.original_path;
    let parent = target
        .parent()
        .ok_or_else(|| t("branches.jobs.err_invalid_original_path").to_string())?;
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|e| {
            tf(
                "branches.jobs.err_create_dest_dir",
                &[("error", &e.to_string())],
            )
        })?;
    }
    if target.exists() || target.symlink_metadata().is_ok() {
        target = unique_destination_for_copy(&target, parent)?;
    }

    let src_file = gio::File::for_path(trash_item_path);
    let dst_file = gio::File::for_path(&target);
    src_file
        .move_(
            &dst_file,
            gio::FileCopyFlags::NONE,
            gio::Cancellable::NONE,
            None,
        )
        .map_err(|e| e.to_string())
        .or_else(|_| move_entry_cross_fs(trash_item_path, &target))
        .map_err(|e| tf("branches.jobs.err_restore_trash", &[("error", &e)]))?;

    if let Some(name) = trash_item_path.file_name().map(|n| n.to_string_lossy()) {
        let info_path = trash_base.join("info").join(format!("{}.trashinfo", name));
        let _ = fs::remove_file(info_path);
    }

    Ok(target)
}

pub fn restore_from_trash(trash_item_path: &Path) -> Result<PathBuf, String> {
    restore_from_trash_in(&trash_base_dir(), trash_item_path)
}

pub fn empty_trash_in(trash_base: &Path) -> Result<usize, String> {
    let files_dir = trash_base.join("files");
    let info_dir = trash_base.join("info");
    let mut count = 0usize;

    if files_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&files_dir) {
            for entry in entries.flatten() {
                delete_permanent(&entry.path())?;
                count += 1;
            }
        }
    }
    if info_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&info_dir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(count)
}

pub fn empty_trash() -> Result<usize, String> {
    empty_trash_in(&trash_base_dir())
}

/// Eliminar permanentemente (sin pasar por la papelera, limpiando también `.trashinfo` si existe)
pub fn delete_permanent(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        tf(
            "branches.jobs.err_inspect_delete",
            &[("error", &e.to_string())],
        )
    })?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path).map_err(|e| {
            tf(
                "branches.jobs.err_delete_folder",
                &[("error", &e.to_string())],
            )
        })?;
    } else {
        fs::remove_file(path).map_err(|e| {
            tf(
                "branches.jobs.err_delete_file",
                &[("error", &e.to_string())],
            )
        })?;
    }
    if is_in_trash_dir(path) {
        if let Some(name) = path.file_name().map(|n| n.to_string_lossy()) {
            let info_path = trash_base_dir()
                .join("info")
                .join(format!("{}.trashinfo", name));
            let _ = fs::remove_file(info_path);
        }
    }
    Ok(())
}

/// Calcula una ruta destino única al duplicar o resolver "Mantener ambos" ("nombre copia.ext", "nombre copia 2.ext").
pub fn unique_destination_for_copy(src: &Path, dest_folder: &Path) -> Result<PathBuf, String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| t("branches.jobs.err_invalid_filename").to_string())?;
    let is_dir = src
        .symlink_metadata()
        .map(|m| m.is_dir())
        .unwrap_or_else(|_| src.is_dir());

    let (stem, ext) = if is_dir {
        (file_name.to_string_lossy().to_string(), String::new())
    } else {
        (
            src.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| file_name.to_string_lossy().to_string()),
            src.extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default(),
        )
    };

    let copy_word = t("branches.jobs.copy_suffix");
    let mut counter = 2usize;
    let mut dest = dest_folder.join(format!("{} {}{}", stem, copy_word, ext));
    while dest.exists() || dest.symlink_metadata().is_ok() {
        dest = dest_folder.join(format!("{} {} {}{}", stem, copy_word, counter, ext));
        counter += 1;
    }
    Ok(dest)
}

/// Calcula la siguiente ruta de duplicado para un elemento existente en su misma carpeta.
pub fn next_duplicate_path(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .ok_or_else(|| t("branches.jobs.err_no_parent_dir").to_string())?;
    unique_destination_for_copy(path, parent)
}

#[allow(dead_code)]
/// Duplicar archivo o carpeta al estilo macOS Finder ("nombre copia.ext", "nombre copia 2.ext")
pub fn duplicate_item(path: &Path) -> Result<PathBuf, String> {
    let candidate = next_duplicate_path(path)?;

    if path.is_dir() {
        copy_dir_recursive(path, &candidate)?;
    } else {
        fs::copy(path, &candidate).map_err(|e| {
            tf(
                "branches.jobs.err_duplicate_file",
                &[("error", &e.to_string())],
            )
        })?;
    }

    Ok(candidate)
}

/// Calcula una ruta destino única al copiar o mover sin sobrescribir archivos/carpetas existentes.
fn unique_destination_in_folder(src: &Path, dest_folder: &Path) -> Result<PathBuf, String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| t("branches.jobs.err_invalid_filename").to_string())?;

    let dest = dest_folder.join(file_name);
    if !dest.exists() && dest.symlink_metadata().is_err() {
        return Ok(dest);
    }
    unique_destination_for_copy(src, dest_folder)
}

/// Copiar archivo o carpeta a una carpeta destino
pub fn copy_into(src: &Path, dest_folder: &Path) -> Result<PathBuf, String> {
    if src == dest_folder || (src.is_dir() && dest_folder.starts_with(src)) {
        return Err(t("branches.jobs.err_copy_into_self").to_string());
    }
    let dest = unique_destination_in_folder(src, dest_folder)?;

    if src.is_dir() {
        copy_dir_recursive(src, &dest)?;
    } else {
        fs::copy(src, &dest)
            .map_err(|e| tf("branches.jobs.err_copy", &[("error", &e.to_string())]))?;
    }

    Ok(dest)
}

/// Mover archivo o carpeta a una carpeta destino (con respaldo entre sistemas de archivos y metadatos SQLite)
pub fn move_into(src: &Path, dest_folder: &Path) -> Result<PathBuf, String> {
    if src == dest_folder
        || src.parent() == Some(dest_folder)
        || (src.is_dir() && dest_folder.starts_with(src))
    {
        return Err(t("branches.jobs.err_cannot_move_here").to_string());
    }
    let dest = unique_destination_in_folder(src, dest_folder)?;
    let is_dir = src
        .symlink_metadata()
        .map(|m| m.is_dir())
        .unwrap_or_else(|_| src.is_dir());

    let src_file = gio::File::for_path(src);
    let dest_file = gio::File::for_path(&dest);
    src_file
        .move_(
            &dest_file,
            gio::FileCopyFlags::NONE,
            gio::Cancellable::NONE,
            None,
        )
        .or_else(|_| fs::rename(src, &dest))
        .map_err(|e| tf("branches.jobs.err_move", &[("error", &e.to_string())]))?;

    if let Ok(mut conn) = crate::db::open_db() {
        let _ = crate::db::rename_item_metadata(&mut conn, src, &dest, is_dir);
    }

    Ok(dest)
}

/// Ejecuta Pegar (`Copy` o `Cut`) de un `ClipboardPayload` sobre `dest_folder`, devolviendo las rutas resultantes.
pub fn paste_payload_into(
    payload: &ClipboardPayload,
    dest_folder: &Path,
) -> Result<Vec<PathBuf>, String> {
    if !dest_folder.is_dir() {
        return Err(t("branches.jobs.err_invalid_dest_folder").to_string());
    }

    let mut pasted = Vec::new();
    for src in &payload.paths {
        if !src.exists() && src.symlink_metadata().is_err() {
            continue;
        }
        if src == dest_folder || (src.is_dir() && dest_folder.starts_with(src)) {
            continue;
        }
        match payload.action {
            ClipboardAction::Copy => {
                if let Ok(dst) = copy_into(src, dest_folder) {
                    pasted.push(dst);
                }
            }
            ClipboardAction::Cut => {
                if src.parent() == Some(dest_folder) {
                    continue;
                }
                if let Ok(dst) = move_into(src, dest_folder) {
                    pasted.push(dst);
                }
            }
        }
    }

    Ok(pasted)
}

/// Calcula el índice de carácter final a preseleccionar al renombrar (omite la extensión en archivos).
pub fn rename_selection_end(name: &str, is_dir: bool) -> i32 {
    if !is_dir {
        if let Some((stem, _ext)) = name.rsplit_once('.') {
            if !stem.is_empty() {
                return stem.chars().count() as i32;
            }
        }
    }
    name.chars().count() as i32
}

/// Valida y resuelve la ruta destino para renombrar un archivo o carpeta.
/// Devuelve `Ok(None)` si el nombre no cambió.
pub fn validate_rename_target(
    old_path: &Path,
    raw_new_name: &str,
) -> Result<Option<PathBuf>, String> {
    let trimmed = raw_new_name.trim();
    if trimmed.is_empty() {
        return Err(t("branches.dialogs.err_rename_empty").to_string());
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\0') {
        return Err(t("branches.dialogs.err_rename_invalid_chars").to_string());
    }

    let parent = old_path
        .parent()
        .ok_or_else(|| t("branches.jobs.err_no_parent_dir").to_string())?;
    let current_name = old_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if trimmed == current_name {
        return Ok(None);
    }

    let dest = parent.join(trimmed);
    if dest.symlink_metadata().is_ok() {
        return Err(tf("branches.dialogs.err_rename_exists", &[("name", trimmed)]));
    }

    Ok(Some(dest))
}

/// Renombra un archivo, carpeta o icono y migra sus metadatos en SQLite (posición espacial, vistas y etiquetas).
pub fn rename_item(old_path: &Path, raw_new_name: &str) -> Result<PathBuf, String> {
    let Some(dest) = validate_rename_target(old_path, raw_new_name)? else {
        return Ok(old_path.to_path_buf());
    };

    let is_dir = old_path
        .symlink_metadata()
        .map(|m| m.is_dir())
        .unwrap_or_else(|_| old_path.is_dir());

    fs::rename(old_path, &dest).map_err(|e| {
        tf(
            "branches.dialogs.err_rename_failed",
            &[("error", &e.to_string())],
        )
    })?;

    if let Ok(mut conn) = crate::db::open_db() {
        let _ = crate::db::rename_item_metadata(&mut conn, old_path, &dest, is_dir);
    }

    Ok(dest)
}

/// Calcula una ruta única en `folder` sin sobrescribir archivos, carpetas o enlaces existentes.
pub fn unique_target_path(folder: &Path, stem: &str, ext: Option<&str>) -> PathBuf {
    let format_name = |suffix: Option<usize>| -> String {
        let numbered = match suffix {
            Some(n) => format!("{} {}", stem, n),
            None => stem.to_string(),
        };
        match ext {
            Some(e) if !e.is_empty() => format!("{}.{}", numbered, e),
            _ => numbered,
        }
    };

    let mut candidate = folder.join(format_name(None));
    let mut counter = 2usize;
    while candidate.exists() || candidate.symlink_metadata().is_ok() {
        candidate = folder.join(format_name(Some(counter)));
        counter += 1;
    }
    candidate
}

/// Crea una carpeta nueva con nombre único dentro de `folder`.
pub fn create_new_folder(folder: &Path, base_name: &str) -> Result<PathBuf, String> {
    let target = unique_target_path(folder, base_name, None);
    fs::create_dir(&target).map_err(|e| {
        tf(
            "branches.jobs.err_create_folder",
            &[("error", &e.to_string())],
        )
    })?;
    Ok(target)
}

/// Crea un documento de texto plano vacío (`.txt`) con nombre único dentro de `folder`.
#[cfg(test)]
pub fn create_new_text_document(folder: &Path, base_stem: &str) -> Result<PathBuf, String> {
    let target = unique_target_path(folder, base_stem, Some("txt"));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(|e| {
            tf(
                "branches.jobs.err_create_text_doc",
                &[("error", &e.to_string())],
            )
        })?;
    Ok(target)
}

/// Mueve un conjunto de rutas hacia `dest_dir` (o hacia la Papelera si `dest_dir` termina en `Trash/files`),
/// protegiendo contra mover un elemento sobre su propio padre o dentro de sí mismo.
pub fn move_paths_into_folder(paths: &[PathBuf], dest_dir: &Path) -> bool {
    let is_trash_dest = dest_dir.ends_with("Trash/files");
    if !is_trash_dest && !dest_dir.is_dir() {
        return false;
    }

    let mut moved_any = false;
    let mut moved_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for src in paths {
        if is_trash_dest {
            if src.parent() != Some(dest_dir) && trash_item(src).is_ok() {
                moved_any = true;
            }
            continue;
        }

        if src == dest_dir
            || src.parent() == Some(dest_dir)
            || (src.is_dir() && dest_dir.starts_with(src))
        {
            continue;
        }

        let Some(fname) = src.file_name() else {
            continue;
        };
        let target = dest_dir.join(fname);
        if target.exists() || target.symlink_metadata().is_ok() {
            continue;
        }

        let is_dir = src
            .symlink_metadata()
            .map(|m| m.is_dir())
            .unwrap_or_else(|_| src.is_dir());
        let ok = if malus_de_common::apps::is_application_desktop_file(src) {
            std::os::unix::fs::symlink(src, &target).is_ok()
        } else {
            let src_file = gio::File::for_path(src);
            let dest_file = gio::File::for_path(&target);
            src_file
                .move_(
                    &dest_file,
                    gio::FileCopyFlags::NONE,
                    gio::Cancellable::NONE,
                    None,
                )
                .is_ok()
                || fs::rename(src, &target).is_ok()
        };

        if ok {
            if let Ok(mut conn) = crate::db::open_db() {
                let _ = crate::db::rename_item_metadata(&mut conn, src, &target, is_dir);
            }
            moved_pairs.push((src.clone(), target));
            moved_any = true;
        }
    }

    // Si los elementos arrastrados provienen de una vista espacial (con anclas relativas),
    // conservar su disposición espacial relativa dentro de la carpeta destino.
    if !is_trash_dest && !moved_pairs.is_empty() {
        let anchored: Vec<(String, (f64, f64))> = moved_pairs
            .iter()
            .filter_map(|(src, dst)| {
                let name = dst.file_name()?.to_string_lossy().into_owned();
                let grab = malus_de_common::read_drag_anchor(src)?;
                Some((name, grab))
            })
            .collect();
        if anchored.len() > 1 {
            // La posición de cada icono respecto al cursor era (-grab.0, -grab.1).
            // Normalizamos respecto a la esquina superior izquierda del conjunto (min_x, min_y) + margen (24, 24).
            let min_rel_x = anchored
                .iter()
                .map(|(_, (gx, _))| -*gx)
                .fold(f64::INFINITY, f64::min);
            let min_rel_y = anchored
                .iter()
                .map(|(_, (_, gy))| -*gy)
                .fold(f64::INFINITY, f64::min);
            if let Ok(conn) = crate::db::open_db() {
                let dest_mode = crate::db::get_layout_mode(&conn, dest_dir);
                if dest_mode == crate::db::LayoutMode::Auto {
                    let _ = crate::db::set_layout_mode(
                        &conn,
                        dest_dir,
                        crate::db::LayoutMode::Freeform,
                    );
                }
                for (name, (gx, gy)) in anchored {
                    let px = (24.0 + (-gx - min_rel_x)).round().max(24.0) as i32;
                    let py = (24.0 + (-gy - min_rel_y)).round().max(24.0) as i32;
                    let _ = crate::db::save_position(&conn, dest_dir, &name, px, py);
                }
            }
        }
    }

    moved_any
}

/// Si llevar `src` a `dest_dir` obliga a copiarlo, por estar en otro disco (u otro subvolumen).
pub fn is_on_other_disk(src: &Path, dest_dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(src), fs::metadata(dest_dir)) {
        (Ok(src), Ok(dest)) => src.dev() != dest.dev(),
        _ => false,
    }
}

/// Archivos soltados que vienen de otro disco: los traslada la ventana de Branches de `widget`, en
/// segundo plano y con la ventana de progreso. `false` si no hace falta, y entonces se mueven al momento.
pub fn move_between_disks(widget: &impl IsA<gtk4::Widget>, paths: &[PathBuf], dest_dir: &Path) -> bool {
    if dest_dir.ends_with("Trash/files") || !paths.iter().any(|src| is_on_other_disk(src, dest_dir)) {
        return false;
    }
    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let target = (dest_dir.to_string_lossy().into_owned(), paths).to_variant();
    gtk4::prelude::WidgetExt::activate_action(widget, "win.move_paths_to", Some(&target)).is_ok()
}

/// Mueve archivos soltados vía GTK `DropTarget` hacia `dest_dir`.
pub fn drop_files_into_folder(widget: &impl IsA<gtk4::Widget>, files: &[gio::File], dest_dir: &Path) -> bool {
    let paths: Vec<PathBuf> = files.iter().filter_map(|f| f.path()).collect();
    move_between_disks(widget, &paths, dest_dir) || move_paths_into_folder(&paths, dest_dir)
}

/// Copia recursiva de directorios
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| {
        tf(
            "branches.jobs.err_create_dest_dir",
            &[("error", &e.to_string())],
        )
    })?;
    let entries = fs::read_dir(src)
        .map_err(|e| tf("branches.jobs.err_read_dir", &[("error", &e.to_string())]))?;

    for entry in entries.flatten() {
        let entry_path = entry.path();
        let target_path = dst.join(entry.file_name());
        if entry_path.is_dir() {
            copy_dir_recursive(&entry_path, &target_path)?;
        } else {
            fs::copy(&entry_path, &target_path).map_err(|e| {
                tf(
                    "branches.jobs.err_copy_file_path",
                    &[
                        ("path", &entry_path.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                )
            })?;
        }
    }
    Ok(())
}

/// Directorio base de almacenamiento en la nube del usuario.
/// Reutiliza una carpeta de nube existente en `$HOME` o crea/usa `$HOME/Malus Cloud`.
pub fn cloud_storage_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    for candidate in [
        "Malus Cloud",
        "Nextcloud",
        "Dropbox",
        "OneDrive",
        "Google Drive",
        "iCloud Drive",
        "Cloud",
    ] {
        let p = home.join(candidate);
        if p.is_dir() {
            return p;
        }
    }
    home.join("Malus Cloud")
}

fn user_desktop_and_documents_dirs() -> Vec<PathBuf> {
    let home = std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"));
    let mut out = Vec::new();
    let desktop = glib::user_special_dir(glib::UserDirectory::Desktop).unwrap_or_else(|| {
        if home.join("Escritorio").is_dir() {
            home.join("Escritorio")
        } else {
            home.join("Desktop")
        }
    });
    let documents = glib::user_special_dir(glib::UserDirectory::Documents).unwrap_or_else(|| {
        if home.join("Documentos").is_dir() {
            home.join("Documentos")
        } else {
            home.join("Documents")
        }
    });
    out.push(desktop);
    out.push(documents);
    out
}

/// Sincroniza (crea o retira enlaces simbólicos seguros) de Escritorio y Documentos dentro
/// de la carpeta de almacenamiento en la nube cuando cambia `sync_desktop_and_documents`.
pub fn sync_desktop_and_documents_links(enabled: bool) {
    let cloud = cloud_storage_dir();
    let synced_dirs = user_desktop_and_documents_dirs();
    if enabled {
        if fs::create_dir_all(&cloud).is_err() {
            return;
        }
        for dir in synced_dirs {
            if !dir.is_dir() {
                continue;
            }
            let Some(name) = dir.file_name() else {
                continue;
            };
            let link_path = cloud.join(name);
            if link_path.symlink_metadata().is_err() {
                let _ = std::os::unix::fs::symlink(&dir, &link_path);
            }
        }
    } else if cloud.is_dir() {
        for dir in synced_dirs {
            let Some(name) = dir.file_name() else {
                continue;
            };
            let link_path = cloud.join(name);
            if let Ok(meta) = link_path.symlink_metadata() {
                if meta.file_type().is_symlink() {
                    if let Ok(target) = fs::read_link(&link_path) {
                        if target == dir {
                            let _ = fs::remove_file(&link_path);
                        }
                    }
                }
            }
        }
    }
}

/// Indica si una ruta pertenece al almacenamiento en la nube o a Escritorio/Documentos
/// cuando la sincronización en la nube está habilitada.
pub fn is_cloud_managed_path(
    path: &Path,
    cfg: &malus_de_common::config::BranchesConfig,
) -> bool {
    let cloud = cloud_storage_dir();
    if path == cloud || path.starts_with(&cloud) {
        return true;
    }
    if cfg.sync_desktop_and_documents {
        for dir in user_desktop_and_documents_dirs() {
            if path == dir || path.starts_with(&dir) {
                return true;
            }
        }
    }
    false
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parsea una fecha ISO-8601 `YYYY-MM-DDTHH:MM:SS` de FreeDesktop `.trashinfo` a segundos UNIX.
pub fn parse_trash_deletion_unix_secs(raw: &str) -> Option<i64> {
    let trimmed = raw.trim();
    let (date_part, time_part) = trimmed.split_once('T')?;
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let time_clean = time_part.split(['.', 'Z', '+', '-']).next()?;
    let mut t = time_clean.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let min: i64 = t.next()?.parse().ok()?;
    let sec: i64 = t.next().unwrap_or("0").parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=60).contains(&sec) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec)
}

/// Elimina permanentemente elementos de una papelera FreeDesktop con más de `max_age_days` días.
pub fn purge_expired_trash_items_in(
    trash_base: &Path,
    now_unix_secs: i64,
    max_age_days: u64,
) -> usize {
    let files_dir = trash_base.join("files");
    let info_dir = trash_base.join("info");
    let Ok(entries) = fs::read_dir(&files_dir) else {
        return 0;
    };
    let max_age_secs = (max_age_days as i64).saturating_mul(86_400);
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let item_path = entry.path();
        let Some(info) = parse_trash_info_in(trash_base, &item_path) else {
            continue;
        };
        let Some(del_str) = info.deletion_date.as_deref() else {
            continue;
        };
        let Some(del_ts) = parse_trash_deletion_unix_secs(del_str) else {
            continue;
        };
        if now_unix_secs.saturating_sub(del_ts) >= max_age_secs {
            let ok = if item_path
                .symlink_metadata()
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                fs::remove_dir_all(&item_path).is_ok()
            } else {
                fs::remove_file(&item_path).is_ok()
            };
            if ok {
                if let Some(name) = item_path.file_name() {
                    let info_file = info_dir.join(format!("{}.trashinfo", name.to_string_lossy()));
                    let _ = fs::remove_file(info_file);
                }
                removed += 1;
            }
        }
    }
    removed
}

/// Purga elementos expirados en la papelera del usuario (`remove_trash_after_30_days`).
pub fn purge_expired_trash_items(max_age_days: u64) -> usize {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if now_secs <= 0 {
        return 0;
    }
    purge_expired_trash_items_in(&trash_base_dir(), now_secs, max_age_days)
}

fn split_filename_extension(name: &str) -> Option<(&str, &str)> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() || ext.len() > 12 {
        return None;
    }
    if !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some((stem, ext))
}

/// Devuelve el nombre visible de un elemento respetando `show_all_filename_extensions`.
pub fn display_item_name(name: &str, is_dir: bool, show_all_extensions: bool) -> String {
    if is_dir || show_all_extensions {
        return name.to_string();
    }
    if let Some((stem, _ext)) = split_filename_extension(name) {
        stem.to_string()
    } else {
        name.to_string()
    }
}

/// Detecta si un renombrado cambia o elimina la extensión de un archivo.
/// Devuelve `Some((ext_anterior, nueva_ext_opcional))` cuando hay cambio de extensión.
pub fn detect_extension_change(
    old_name: &str,
    new_name: &str,
    is_dir: bool,
) -> Option<(String, Option<String>)> {
    if is_dir {
        return None;
    }
    let (_, old_ext) = split_filename_extension(old_name)?;
    let new_ext = split_filename_extension(new_name.trim()).map(|(_, e)| e);
    match new_ext {
        Some(ne) if ne.eq_ignore_ascii_case(old_ext) => None,
        Some(ne) => Some((old_ext.to_string(), Some(ne.to_string()))),
        None => Some((old_ext.to_string(), None)),
    }
}

/// Sugiere una compleción de nombre de archivo basada en nombres hermanos del mismo directorio
/// (cuando `suggest_file_names` está habilitado).
pub fn suggest_filename_completion(
    folder: &Path,
    current_text: &str,
    exclude_name: &str,
) -> Option<String> {
    let query = current_text.trim();
    if query.chars().count() < 2 {
        return None;
    }
    let query_lower = query.to_lowercase();
    let Ok(entries) = fs::read_dir(folder) else {
        return None;
    };
    let mut sibling_names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && n != exclude_name)
        .collect();
    sibling_names.sort_by_key(|a| a.to_lowercase());

    let existing_lower: std::collections::HashSet<String> =
        sibling_names.iter().map(|s| s.to_lowercase()).collect();
    for sib in &sibling_names {
        let sib_lower = sib.to_lowercase();
        if sib_lower.starts_with(&query_lower) && sib_lower != query_lower {
            let (stem, ext) = split_filename_extension(sib)
                .map(|(s, e)| (s.to_string(), Some(e.to_string())))
                .unwrap_or_else(|| (sib.clone(), None));
            let base_root = stem.trim_end_matches(|c: char| {
                c.is_ascii_digit() || c == ' ' || c == '_' || c == '-'
            });
            if !base_root.is_empty() && base_root.len() >= query.len() {
                for idx in 2..=99 {
                    let candidate = match &ext {
                        Some(e) => format!("{base_root} {idx}.{e}"),
                        None => format!("{base_root} {idx}"),
                    };
                    if !existing_lower.contains(&candidate.to_lowercase()) {
                        return Some(candidate);
                    }
                }
            }
            return Some(sib.clone());
        }
    }
    None
}

/// Resuelve el archivo o carpeta original al que apunta un enlace simbólico / alias.
pub fn resolve_original_target(path: &Path) -> Result<PathBuf, String> {
    let target = fs::canonicalize(path)
        .map_err(|_| t("branches.finder_extra.show_original_broken_detail").to_string())?;
    if !target.exists() {
        return Err(t("branches.finder_extra.show_original_broken_detail").to_string());
    }
    Ok(target)
}

/// Genera un documento PDF multipágina válido (PDF 1.4 con imágenes `/DCTDecode`) a partir de
/// una o más imágenes seleccionadas, en 100 % Rust sin dependencias C adicionales.
pub fn create_pdf_from_images(image_paths: &[PathBuf]) -> Result<PathBuf, String> {
    if image_paths.is_empty() {
        return Err("No hay imágenes seleccionadas".to_string());
    }
    let first = &image_paths[0];
    let parent = first
        .parent()
        .ok_or_else(|| t("branches.jobs.err_no_parent_dir").to_string())?;
    let base_stem = first
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Documento".to_string());

    let mut out_path = parent.join(format!("{base_stem}.pdf"));
    let mut counter = 2usize;
    while out_path.exists() {
        out_path = parent.join(format!("{base_stem} {counter}.pdf"));
        counter += 1;
    }

    let mut pages: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    for img_path in image_paths {
        let Ok(pb) = gdk_pixbuf::Pixbuf::from_file(img_path) else {
            continue;
        };
        let pb = pb.apply_embedded_orientation().unwrap_or(pb);
        let w = pb.width().max(1) as u32;
        let h = pb.height().max(1) as u32;
        if let Ok(jpeg_bytes) = pb.save_to_bufferv("jpeg", &[("quality", "92")]) {
            pages.push((w, h, jpeg_bytes));
        }
    }
    if pages.is_empty() {
        return Err("No se pudieron leer las imágenes seleccionadas".to_string());
    }

    // Estructura PDF 1.4:
    // 1 = Catalog, 2 = Pages, por cada página i: (3 + 3*i) = Page, (4 + 3*i) = Content, (5 + 3*i) = Image XObject
    let mut pdf = Vec::<u8>::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = vec![0]; // objeto 0 libre

    let write_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, obj_id: usize, body: &[u8]| {
        offs.push(buf.len());
        buf.extend_from_slice(format!("{obj_id} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };

    // Obj 1: Catalog
    write_obj(
        &mut pdf,
        &mut offsets,
        1,
        b"<< /Type /Catalog /Pages 2 0 R >>",
    );

    // Obj 2: Pages
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 3 + i * 3))
        .collect();
    let pages_dict = format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        kids.join(" "),
        pages.len()
    );
    write_obj(&mut pdf, &mut offsets, 2, pages_dict.as_bytes());

    for (i, (w, h, jpeg)) in pages.iter().enumerate() {
        let page_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let img_id = 5 + i * 3;
        // Escalar a puntos PDF manteniendo relación de aspecto (máx 612×792 pt o tamaño real si menor)
        let wf = *w as f64;
        let hf = *h as f64;
        let max_pt = 792.0;
        let scale = if wf.max(hf) > max_pt {
            max_pt / wf.max(hf)
        } else {
            1.0
        };
        let pw = (wf * scale).max(1.0);
        let ph = (hf * scale).max(1.0);

        let page_body = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>"
        );
        write_obj(&mut pdf, &mut offsets, page_id, page_body.as_bytes());

        let content_stream = format!("q\n{pw:.2} 0 0 {ph:.2} 0 0 cm\n/Im0 Do\nQ\n");
        let content_body = format!(
            "<< /Length {} >>\nstream\n{}endstream",
            content_stream.len(),
            content_stream
        );
        write_obj(&mut pdf, &mut offsets, content_id, content_body.as_bytes());

        let mut img_body = Vec::with_capacity(jpeg.len() + 180);
        img_body.extend_from_slice(
            format!(
                "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                jpeg.len()
            )
            .as_bytes(),
        );
        img_body.extend_from_slice(jpeg);
        img_body.extend_from_slice(b"\nendstream");
        write_obj(&mut pdf, &mut offsets, img_id, &img_body);
    }

    let xref_offset = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            offsets.len()
        )
        .as_bytes(),
    );

    fs::write(&out_path, pdf).map_err(|e| format!("Error al escribir PDF: {e}"))?;
    Ok(out_path)
}

/// Convierte una imagen al formato solicitado (`png`, `jpeg`, `bmp`) con escalado opcional.
pub fn convert_image_file(
    src: &Path,
    target_format: &str,
    max_dim: Option<i32>,
) -> Result<PathBuf, String> {
    let pb = gdk_pixbuf::Pixbuf::from_file(src)
        .map_err(|e| format!("No se pudo abrir la imagen: {e}"))?;
    let mut pb = pb.apply_embedded_orientation().unwrap_or(pb);

    if let Some(limit) = max_dim {
        let w = pb.width();
        let h = pb.height();
        let longest = w.max(h);
        if longest > limit && limit > 0 {
            let scale = limit as f64 / longest as f64;
            let nw = ((w as f64 * scale).round() as i32).max(1);
            let nh = ((h as f64 * scale).round() as i32).max(1);
            if let Some(scaled) = pb.scale_simple(nw, nh, gdk_pixbuf::InterpType::Bilinear) {
                pb = scaled;
            }
        }
    }

    let (ext, gdk_type, opts): (&str, &str, &[(&str, &str)]) = match target_format {
        "jpeg" | "jpg" => ("jpg", "jpeg", &[("quality", "92")]),
        "bmp" => ("bmp", "bmp", &[]),
        _ => ("png", "png", &[]),
    };

    let parent = src
        .parent()
        .ok_or_else(|| t("branches.jobs.err_no_parent_dir").to_string())?;
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "imagen".to_string());

    let mut out = parent.join(format!("{stem}.{ext}"));
    if out == src || out.exists() {
        let mut idx = 2usize;
        loop {
            let cand = parent.join(format!("{stem} {idx}.{ext}"));
            if !cand.exists() {
                out = cand;
                break;
            }
            idx += 1;
        }
    }

    pb.savev(&out, gdk_type, opts)
        .map_err(|e| format!("Error al convertir imagen: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        create_new_folder, create_new_text_document, empty_trash_in, encode_gnome_copied_files,
        move_paths_into_folder, parse_gnome_copied_files, parse_trash_info_in, parse_uri_list,
        paste_payload_into, rename_item, rename_selection_end, restore_from_trash_in,
        validate_rename_target, ClipboardAction, ClipboardPayload,
    };
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn rename_selection_end_keeps_extension_unselected_for_files() {
        assert_eq!(rename_selection_end("documento.pdf", false), 9);
        assert_eq!(rename_selection_end(".gitignore", false), 10);
        assert_eq!(rename_selection_end("Mi Carpeta.v1", true), 13);
        assert_eq!(rename_selection_end("Makefile", false), 8);
    }

    #[test]
    fn filename_extension_display_and_change_detection_work() {
        assert_eq!(
            super::display_item_name("Informe.pdf", false, true),
            "Informe.pdf"
        );
        assert_eq!(
            super::display_item_name("Informe.pdf", false, false),
            "Informe"
        );
        assert_eq!(
            super::display_item_name("Carpeta.d", true, false),
            "Carpeta.d"
        );
        assert_eq!(
            super::display_item_name(".bashrc", false, false),
            ".bashrc"
        );
        assert_eq!(
            super::detect_extension_change("foto.png", "foto.jpg", false),
            Some(("png".to_string(), Some("jpg".to_string())))
        );
        assert_eq!(
            super::detect_extension_change("foto.png", "foto", false),
            Some(("png".to_string(), None))
        );
        assert_eq!(
            super::detect_extension_change("foto.PNG", "nueva.png", false),
            None
        );
        assert_eq!(
            super::detect_extension_change("Carpeta.app", "Carpeta", true),
            None
        );
    }

    #[test]
    fn purge_expired_trash_items_removes_only_items_older_than_30_days() {
        let base = std::env::temp_dir().join(format!(
            "malus-branches-trash-expire-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let files = base.join("files");
        let info = base.join("info");
        fs::create_dir_all(&files).unwrap();
        fs::create_dir_all(&info).unwrap();

        fs::write(files.join("old.txt"), b"old").unwrap();
        fs::write(
            info.join("old.txt.trashinfo"),
            "[Trash Info]\nPath=/tmp/old.txt\nDeletionDate=2026-01-01T10:00:00\n",
        )
        .unwrap();

        fs::write(files.join("recent.txt"), b"new").unwrap();
        fs::write(
            info.join("recent.txt.trashinfo"),
            "[Trash Info]\nPath=/tmp/recent.txt\nDeletionDate=2026-03-01T10:00:00\n",
        )
        .unwrap();

        let now = super::parse_trash_deletion_unix_secs("2026-03-10T10:00:00").unwrap();
        let removed = super::purge_expired_trash_items_in(&base, now, 30);
        assert_eq!(removed, 1);
        assert!(!files.join("old.txt").exists());
        assert!(!info.join("old.txt.trashinfo").exists());
        assert!(files.join("recent.txt").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn suggest_filename_completion_proposes_next_sequential_sibling() {
        let dir = std::env::temp_dir().join(format!(
            "malus-branches-suggest-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Reporte 1.pdf"), b"1").unwrap();
        fs::write(dir.join("Reporte 2.pdf"), b"2").unwrap();

        let suggestion = super::suggest_filename_completion(&dir, "Rep", "actual.pdf");
        assert_eq!(suggestion.as_deref(), Some("Reporte 3.pdf"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_pdf_convert_image_and_resolve_original_work() {
        let dir = std::env::temp_dir().join(format!(
            "malus-branches-quick-actions-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let img_path = dir.join("sample.png");
        let pb = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 64, 48).unwrap();
        pb.fill(0x336699ff);
        pb.savev(&img_path, "png", &[]).unwrap();

        let pdf_path = super::create_pdf_from_images(&[img_path.clone()]).unwrap();
        let pdf_bytes = fs::read(&pdf_path).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
        assert!(pdf_bytes.windows(5).any(|w| w == b"%%EOF"));

        let jpg_path = super::convert_image_file(&img_path, "jpeg", Some(32)).unwrap();
        assert_eq!(jpg_path.extension().and_then(|e| e.to_str()), Some("jpg"));
        let conv_pb = gdk_pixbuf::Pixbuf::from_file(&jpg_path).unwrap();
        assert_eq!(conv_pb.width(), 32);
        assert_eq!(conv_pb.height(), 24);

        let link_path = dir.join("sample_alias.png");
        std::os::unix::fs::symlink(&img_path, &link_path).unwrap();
        let resolved = super::resolve_original_target(&link_path).unwrap();
        assert_eq!(resolved, fs::canonicalize(&img_path).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_and_rename_item_handles_folders_and_conflicts() {
        let dir = std::env::temp_dir().join("malus_branches_rename_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Original")).unwrap();
        fs::write(dir.join("Existente.txt"), "hola").unwrap();

        assert!(validate_rename_target(&dir.join("Original"), "   ").is_err());
        assert!(validate_rename_target(&dir.join("Original"), "a/b").is_err());
        assert!(validate_rename_target(&dir.join("Original"), "Existente.txt").is_err());
        assert_eq!(
            validate_rename_target(&dir.join("Original"), "Original").unwrap(),
            None
        );

        let renamed = rename_item(&dir.join("Original"), "  Renombrada  ").unwrap();
        assert_eq!(renamed, dir.join("Renombrada"));
        assert!(!dir.join("Original").exists());
        assert!(renamed.is_dir());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn create_new_folder_and_text_document_generate_unique_names() {
        let dir = std::env::temp_dir().join("malus_branches_create_new_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let f1 = create_new_folder(&dir, "Nueva carpeta").unwrap();
        let f2 = create_new_folder(&dir, "Nueva carpeta").unwrap();
        assert_eq!(f1, dir.join("Nueva carpeta"));
        assert_eq!(f2, dir.join("Nueva carpeta 2"));
        assert!(f1.is_dir() && f2.is_dir());

        let d1 = create_new_text_document(&dir, "Nuevo documento").unwrap();
        let d2 = create_new_text_document(&dir, "Nuevo documento").unwrap();
        assert_eq!(d1, dir.join("Nuevo documento.txt"));
        assert_eq!(d2, dir.join("Nuevo documento 2.txt"));
        assert!(d1.is_file() && d2.is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_disk_is_told_from_the_same_one() {
        let here = std::env::temp_dir();
        assert!(!super::is_on_other_disk(&here, &here));
        assert!(super::is_on_other_disk(std::path::Path::new("/proc/self/stat"), &here));
        assert!(!super::is_on_other_disk(std::path::Path::new("/no-existe"), &here));
    }

    #[test]
    fn move_paths_into_folder_moves_files_and_guards_descendants() {
        let dir = std::env::temp_dir().join("malus_branches_move_drop_test");
        let _ = fs::remove_dir_all(&dir);
        let src_dir = dir.join("origen");
        let dest_dir = dir.join("destino");
        let nested = src_dir.join("sub");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();
        let file = src_dir.join("nota.txt");
        fs::write(&file, "abc").unwrap();

        // No debe mover carpeta dentro de su propia subcarpeta ni archivo al mismo padre
        assert!(!move_paths_into_folder(&[src_dir.clone()], &nested));
        assert!(!move_paths_into_folder(&[file.clone()], &src_dir));

        // Mover archivo hacia destino debe funcionar
        assert!(move_paths_into_folder(&[file.clone()], &dest_dir));
        assert!(!file.exists());
        assert!(dest_dir.join("nota.txt").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gnome_clipboard_roundtrip_and_uri_list_parsing() {
        let paths = vec![
            PathBuf::from("/tmp/Mi Carpeta/archivo con espacios.txt"),
            PathBuf::from("/tmp/otra"),
        ];
        let encoded_cut = encode_gnome_copied_files(&ClipboardAction::Cut, &paths);
        let parsed_cut = parse_gnome_copied_files(&encoded_cut).unwrap();
        assert_eq!(parsed_cut.action, ClipboardAction::Cut);
        assert_eq!(parsed_cut.paths, paths);

        let uri_list =
            "file:///tmp/Mi%20Carpeta/archivo%20con%20espacios.txt\r\nfile:///tmp/otra\r\n";
        let parsed_uri = parse_uri_list(uri_list).unwrap();
        assert_eq!(parsed_uri.action, ClipboardAction::Copy);
        assert_eq!(parsed_uri.paths, paths);
    }

    #[test]
    fn paste_payload_copy_and_cut_handle_conflicts_and_self_descendants() {
        let dir = std::env::temp_dir().join("malus_branches_clipboard_paste_test");
        let _ = fs::remove_dir_all(&dir);
        let src_dir = dir.join("origen");
        let dest_dir = dir.join("destino");
        let sub_dir = src_dir.join("sub.v1");
        fs::create_dir_all(&sub_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();

        let src_file = src_dir.join("informe.txt");
        fs::write(&src_file, "contenido").unwrap();
        fs::write(sub_dir.join("interno.txt"), "dentro").unwrap();

        // Copiar archivo a la misma carpeta genera sufijo copia localizado
        let copied_same = paste_payload_into(
            &ClipboardPayload {
                action: ClipboardAction::Copy,
                paths: vec![src_file.clone()],
            },
            &src_dir,
        )
        .unwrap();
        let copy_suffix = malus_de_common::i18n::t("branches.jobs.copy_suffix");
        let expected_copy = src_dir.join(format!("informe {copy_suffix}.txt"));
        assert_eq!(copied_same, vec![expected_copy.clone()]);
        assert!(src_dir.join("informe.txt").is_file());
        assert!(expected_copy.is_file());
        assert_eq!(
            malus_de_common::i18n::t_for(
                malus_de_common::i18n::Language::Es,
                "branches.jobs.copy_suffix"
            ),
            "copia"
        );
        assert_eq!(
            malus_de_common::i18n::t_for(
                malus_de_common::i18n::Language::En,
                "branches.jobs.copy_suffix"
            ),
            "copy"
        );

        // Copiar carpeta sobre subcarpeta hija no entra en recursión infinita
        let self_copy = paste_payload_into(
            &ClipboardPayload {
                action: ClipboardAction::Copy,
                paths: vec![src_dir.clone()],
            },
            &sub_dir,
        )
        .unwrap();
        assert!(self_copy.is_empty());

        // Cortar dentro del mismo directorio padre es no-op
        let same_cut = paste_payload_into(
            &ClipboardPayload {
                action: ClipboardAction::Cut,
                paths: vec![src_file.clone()],
            },
            &src_dir,
        )
        .unwrap();
        assert!(same_cut.is_empty());
        assert!(src_file.is_file());

        // Cortar archivo y carpeta hacia destino los mueve y preserva contenido
        let moved = paste_payload_into(
            &ClipboardPayload {
                action: ClipboardAction::Cut,
                paths: vec![src_file.clone(), sub_dir.clone()],
            },
            &dest_dir,
        )
        .unwrap();
        assert_eq!(
            moved,
            vec![dest_dir.join("informe.txt"), dest_dir.join("sub.v1")]
        );
        assert!(!src_file.exists());
        assert!(!sub_dir.exists());
        assert!(dest_dir.join("informe.txt").is_file());
        assert!(dest_dir.join("sub.v1/interno.txt").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn trash_info_restore_and_empty_work_correctly() {
        let root = std::env::temp_dir().join("malus_branches_trash_test");
        let _ = fs::remove_dir_all(&root);
        let trash_base = root.join("Trash");
        let files_dir = trash_base.join("files");
        let info_dir = trash_base.join("info");
        let orig_dir = root.join("docs con espacio");
        fs::create_dir_all(&files_dir).unwrap();
        fs::create_dir_all(&info_dir).unwrap();
        fs::create_dir_all(&orig_dir).unwrap();

        let trashed_file = files_dir.join("informe final.txt");
        fs::write(&trashed_file, b"recuperable").unwrap();

        let orig_target = orig_dir.join("informe final.txt");
        let encoded_orig = orig_target.to_string_lossy().replace(' ', "%20");
        let info_content = format!(
            "[Trash Info]\nPath={}\nDeletionDate=2026-11-19T08:00:00\n",
            encoded_orig
        );
        fs::write(info_dir.join("informe final.txt.trashinfo"), info_content).unwrap();

        let parsed = parse_trash_info_in(&trash_base, &trashed_file).unwrap();
        assert_eq!(parsed.original_path, orig_target);
        assert_eq!(parsed.deletion_date.as_deref(), Some("2026-11-19T08:00:00"));

        let restored = restore_from_trash_in(&trash_base, &trashed_file).unwrap();
        assert_eq!(restored, orig_target);
        assert!(!trashed_file.exists());
        assert!(orig_target.is_file());
        assert!(!info_dir.join("informe final.txt.trashinfo").exists());

        // Probar vaciado de papelera
        fs::write(files_dir.join("otro.txt"), b"basura").unwrap();
        fs::write(
            info_dir.join("otro.txt.trashinfo"),
            "[Trash Info]\nPath=/tmp/otro.txt\n",
        )
        .unwrap();
        let emptied = empty_trash_in(&trash_base).unwrap();
        assert_eq!(emptied, 1);
        assert!(!files_dir.join("otro.txt").exists());
        assert!(!info_dir.join("otro.txt.trashinfo").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_fs_trash_fallback_handles_files_dirs_symlinks_collisions_and_restore() {
        let root = std::env::temp_dir().join("malus_branches_cross_fs_trash_test");
        let _ = fs::remove_dir_all(&root);
        let trash_base = root.join("Trash");
        let work_dir = root.join("var_www_html/sitio web #1");
        fs::create_dir_all(&work_dir).unwrap();

        // 1. Archivo normal con espacios y caracteres especiales
        let f1 = work_dir.join("índice principal %.php");
        fs::write(&f1, b"<?php echo 'ok';").unwrap();
        let trashed1 =
            super::trash_item_in(&f1, &trash_base).expect("debe enviar archivo a papelera");
        assert!(!f1.exists());
        assert!(trashed1.is_file());
        let parsed1 = parse_trash_info_in(&trash_base, &trashed1).expect("trashinfo válido");
        assert_eq!(parsed1.original_path, f1);
        assert!(parsed1.deletion_date.is_some());

        // 2. Colisión de nombre en papelera
        fs::write(&f1, b"v2").unwrap();
        let trashed2 = super::trash_item_in(&f1, &trash_base).expect("debe resolver colisión");
        assert_ne!(trashed1, trashed2);
        assert!(trashed2.is_file());

        // 3. Carpeta con subarchivo y enlace simbólico + restauración completa
        let sub = work_dir.join("carpeta proyecto");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("app.js"), b"console.log(1)").unwrap();
        std::os::unix::fs::symlink("app.js", sub.join("latest.js")).unwrap();

        let trashed_dir = super::trash_item_in(&sub, &trash_base).expect("debe enviar carpeta");
        assert!(!sub.exists());
        assert!(trashed_dir.join("app.js").is_file());
        assert!(fs::symlink_metadata(trashed_dir.join("latest.js"))
            .unwrap()
            .file_type()
            .is_symlink());

        let restored_dir = restore_from_trash_in(&trash_base, &trashed_dir).expect("restaurar");
        assert_eq!(restored_dir, sub);
        assert!(sub.join("app.js").is_file());
        assert!(fs::symlink_metadata(sub.join("latest.js"))
            .unwrap()
            .file_type()
            .is_symlink());

        let _ = fs::remove_dir_all(&root);
    }
}

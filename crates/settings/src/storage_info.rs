//! Botones ⓘ de Ajustes > General > Almacenamiento y sus modales, adaptados de los de macOS:
//! Aplicaciones, Basurero, Correo electrónico, Desarrollador, Documentos, Fotos, Nube y el
//! sistema. La recopilación corre en un hilo aparte; borrar algo siempre pide confirmación y
//! solo toca rutas dentro de la carpeta personal (o desinstala un Flatpak).

use malus_de_ui::{badge, button, surface};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use gtk4::{
    Align, ApplicationWindow, Box as GtkBox, Button, Image, Label, ListBox, ListBoxRow,
    Orientation, ScrolledWindow, SelectionMode, Stack,
};
use malus_de_common::i18n::{t, tf};

use crate::general_pane::{format_bytes_human, make_pending_badge};
use crate::mac_dialogs::{show_mac_alert, show_mac_confirm};
use crate::wifi_pane::{WIFI_BADGE_SQUIRCLE_RADIUS, WIFI_CARD_SQUIRCLE_RADIUS};

type Rgb = (f64, f64, f64);
const GRAY: (Rgb, Rgb) = ((0.612, 0.620, 0.647), (0.486, 0.494, 0.522));
const ORANGE: (Rgb, Rgb) = ((0.99, 0.58, 0.13), (0.94, 0.46, 0.04));
const BLUE: (Rgb, Rgb) = ((0.259, 0.565, 0.976), (0.235, 0.518, 0.949));
const INDIGO: (Rgb, Rgb) = ((0.40, 0.45, 0.95), (0.30, 0.34, 0.86));
const SKY: (Rgb, Rgb) = ((0.36, 0.72, 0.98), (0.20, 0.58, 0.95));

/// Archivos a partir de este tamaño salen en «Archivos grandes».
const LARGE_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Profundidad máxima al buscar compilaciones y dependencias de proyectos.
const PROJECT_SCAN_DEPTH: usize = 6;
/// Alto de las tablas y del explorador de los modales.
const TABLE_HEIGHT: i32 = 270;

// ============================================================================
// Categorías
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Category {
    Apps,
    Trash,
    Mail,
    Developer,
    Documents,
    Photos,
    Cloud,
    System,
}

impl Category {
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Category::Apps => "system-software-install-symbolic",
            Category::Trash => "user-trash-symbolic",
            Category::Mail => "mail-unread-symbolic",
            Category::Developer => "utilities-terminal-symbolic",
            Category::Documents => "folder-documents-symbolic",
            Category::Photos => "folder-pictures-symbolic",
            Category::Cloud => "weather-overcast-symbolic",
            Category::System => "computer-symbolic",
        }
    }

    pub(crate) fn colors(self) -> (Rgb, Rgb) {
        match self {
            Category::Apps | Category::Trash | Category::System => GRAY,
            Category::Mail => BLUE,
            Category::Developer => INDIGO,
            Category::Documents => BLUE,
            Category::Photos => ORANGE,
            Category::Cloud => SKY,
        }
    }

    pub(crate) fn title(self) -> &'static str {
        t(match self {
            Category::Apps => "settings_general.storage_legend_apps",
            Category::Trash => "settings_general.storage_cat_trash",
            Category::Mail => "settings_general.storage_cat_mail",
            Category::Developer => "settings_general.storage_cat_developer",
            Category::Documents => "settings_general.storage_cat_docs",
            Category::Photos => "settings_general.storage_cat_photos",
            Category::Cloud => "settings_general.storage_cat_cloud",
            Category::System => "settings_general.storage_cat_os",
        })
    }
}

// ============================================================================
// Elementos
// ============================================================================

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ItemIcon {
    /// Nombre de icono del tema (o ruta absoluta, como en los `.desktop`).
    Named(String),
    /// Tipo de contenido: el icono se elige en el hilo de la interfaz.
    ContentType(String),
}

/// Cómo se libera el espacio de un elemento.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Removal {
    /// No se borra desde aquí; la clave de traducción explica por qué.
    Never(&'static str),
    /// Borrado definitivo de un archivo o carpeta de la carpeta personal.
    Delete,
    /// Mover al basurero.
    Trash,
    /// Elemento del basurero: se borra junto con su `.trashinfo`.
    TrashEntry(PathBuf),
    /// Desinstalar un Flatpak (y, si se eligen, su runtime exclusivo y sus datos).
    Flatpak { id: String, user: bool },
    /// Desinstalar un paquete del sistema (y, si se eligen, sus dependencias exclusivas).
    Package(String),
    /// Borrar un AppImage y su `.desktop` si lo tiene.
    AppImage(Option<PathBuf>),
}

#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub name: String,
    pub icon: ItemIcon,
    pub kind: String,
    /// Fecha de la columna de tiempo (último acceso o eliminación), en segundos Unix.
    pub when: Option<i64>,
    pub size: u64,
    pub path: PathBuf,
    pub is_dir: bool,
    pub removal: Removal,
    /// Nombres de los `.desktop` de la app (`firefox.desktop`): al desinstalarla se borran
    /// las copias que queden en la carpeta personal.
    pub desktop_ids: Vec<String>,
}

impl Item {
    fn removable(&self) -> bool {
        !matches!(self.removal, Removal::Never(_))
    }
}

// ============================================================================
// Utilidades de archivos
// ============================================================================

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home_dir().join(".local/share"))
}

fn xdg_dir(dir: glib::UserDirectory, fallback: &str) -> PathBuf {
    glib::user_special_dir(dir).unwrap_or_else(|| home_dir().join(fallback))
}

/// Tamaño aparente de un archivo o de una carpeta entera, sin seguir enlaces ni salir del
/// sistema de archivos de partida.
pub(crate) fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    let dev = meta.dev();
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(m) = entry.metadata() else { continue };
            if m.is_dir() {
                if m.dev() == dev {
                    stack.push(entry.path());
                }
            } else if !m.file_type().is_symlink() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

fn sum_sizes<P: AsRef<Path>>(paths: &[P]) -> u64 {
    paths.iter().map(|p| tree_size(p.as_ref())).sum()
}

fn atime(meta: &fs::Metadata) -> Option<i64> {
    Some(meta.atime()).filter(|t| *t > 0)
}

fn content_type_of(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return "inode/directory".to_string();
    }
    // Con datos vacíos GIO concluye «archivo vacío»: se le pasan los primeros bytes.
    use std::io::Read;
    let mut head = [0u8; 1024];
    let n = fs::File::open(path).and_then(|mut f| f.read(&mut head)).unwrap_or(0);
    let (ct, _) = gio::content_type_guess(Some(path), &head[..n]);
    if n == 0 || ct.as_str() == "application/x-zerosize" {
        return gio::content_type_guess(Some(path), b"\0").0.to_string();
    }
    ct.to_string()
}

fn kind_of(content_type: &str) -> String {
    gio::content_type_get_description(content_type).to_string()
}

fn file_item(path: &Path, removal: Removal) -> Option<Item> {
    let meta = fs::symlink_metadata(path).ok()?;
    let is_dir = meta.is_dir();
    let ct = content_type_of(path, is_dir);
    Some(Item {
        name: path.file_name()?.to_string_lossy().into_owned(),
        kind: kind_of(&ct),
        icon: ItemIcon::ContentType(ct),
        when: atime(&meta),
        size: if is_dir { tree_size(path) } else { meta.len() },
        path: path.to_path_buf(),
        is_dir,
        desktop_ids: Vec::new(),
        removal,
    })
}

/// Contenido de una carpeta (sin ocultos), del más grande al más pequeño.
pub(crate) fn collect_dir_entries(dir: &Path, removal: Removal) -> Vec<Item> {
    let mut items: Vec<Item> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .filter_map(|e| file_item(&e.path(), removal.clone()))
                .collect()
        })
        .unwrap_or_default();
    items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    items
}

/// Carpeta que no hay que recorrer al buscar archivos del usuario: ocultas, cachés marcadas
/// con `CACHEDIR.TAG` (como `target/` de Cargo) y `node_modules`.
fn is_skipped_dir(path: &Path, name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || path.join("CACHEDIR.TAG").is_file()
}

/// Archivos de la carpeta personal de al menos `min_bytes`, del más grande al más pequeño.
pub(crate) fn collect_large_files(root: &Path, min_bytes: u64) -> Vec<Item> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(m) = entry.metadata() else { continue };
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if m.is_dir() {
                if !is_skipped_dir(&path, &name) {
                    stack.push(path);
                }
            } else if m.is_file() && m.len() >= min_bytes && !name.starts_with('.') {
                let ct = content_type_of(&path, false);
                found.push(Item {
                    name,
                    kind: kind_of(&ct),
                    icon: ItemIcon::ContentType(ct),
                    when: atime(&m),
                    size: m.len(),
                    path,
                    is_dir: false,
                    desktop_ids: Vec::new(),
                    removal: Removal::Trash,
                });
            }
        }
    }
    found.sort_by(|a, b| b.size.cmp(&a.size));
    found.truncate(300);
    found
}

/// Hace escribibles (para el dueño) las carpetas de `path`: Go deja su caché de módulos en
/// solo lectura y sin esto no se puede borrar.
fn make_owner_writable(path: &Path) {
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if let Ok(meta) = fs::symlink_metadata(&dir) {
            if meta.is_dir() {
                let mut perm = meta.permissions();
                perm.set_mode(perm.mode() | 0o700);
                let _ = fs::set_permissions(&dir, perm);
                if let Ok(entries) = fs::read_dir(&dir) {
                    stack.extend(
                        entries
                            .flatten()
                            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                            .map(|e| e.path()),
                    );
                }
            }
        }
    }
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            make_owner_writable(path);
            fs::remove_dir_all(path)
        }
        other => other,
    }
}

/// Solo se borra dentro de la carpeta personal y nunca la carpeta personal misma.
fn inside_home(path: &Path) -> bool {
    let home = home_dir();
    home != Path::new("/") && path.starts_with(&home) && path != home
}

fn perform_removal(item: &Item) -> Result<(), String> {
    let guard = |p: &Path| {
        if inside_home(p) {
            Ok(())
        } else {
            Err(t("settings_general.storage_info_outside_home").to_string())
        }
    };
    match &item.removal {
        Removal::Never(reason) => Err(t(reason).to_string()),
        Removal::Package(_) => {
            let plan = removal_plan(item);
            if let Some(why) = plan.blocked {
                return Err(why);
            }
            execute_plan(item, &plan.entries)
        }
        Removal::Delete => {
            guard(&item.path)?;
            remove_any(&item.path).map_err(|e| e.to_string())
        }
        Removal::Trash => gio::File::for_path(&item.path)
            .trash(gio::Cancellable::NONE)
            .map_err(|e| e.to_string()),
        Removal::TrashEntry(info) => {
            guard(&item.path)?;
            remove_any(&item.path).map_err(|e| e.to_string())?;
            let _ = fs::remove_file(info);
            Ok(())
        }
        Removal::AppImage(desktop) => {
            guard(&item.path)?;
            fs::remove_file(&item.path).map_err(|e| e.to_string())?;
            if let Some(d) = desktop.as_deref().filter(|d| inside_home(d)) {
                let _ = fs::remove_file(d);
            }
            remove_user_launchers(item);
            Ok(())
        }
        Removal::Flatpak { id, user } => {
            let out = Command::new("flatpak")
                .args(["uninstall", "-y", "--noninteractive"])
                .arg(if *user { "--user" } else { "--system" })
                .arg(id)
                .output()
                .map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            }
        }
    }
}

// ============================================================================
// Aplicaciones
// ============================================================================

/// Ejecutable de una línea `Exec=` (sin `env VAR=…` ni `%U`), buscado en el `PATH`.
fn resolve_exec(exec: &str) -> Option<PathBuf> {
    let mut words = exec.split_whitespace().map(|w| w.trim_matches('"'));
    let mut first = words.next()?;
    if first == "env" {
        first = words.find(|w| !w.contains('=') && !w.starts_with('-'))?;
    }
    let p = Path::new(first);
    if p.is_absolute() {
        return p.exists().then(|| p.to_path_buf());
    }
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|d| d.join(first)).find(|c| c.is_file())
    })
}

fn appimage_in_exec(exec: &str) -> Option<PathBuf> {
    exec.split_whitespace()
        .map(|w| w.trim_matches('"'))
        .find(|w| w.to_lowercase().ends_with(".appimage"))
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

fn run_ok(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).env("LC_ALL", "C").output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Paquete dueño de cada archivo y lo que ocupa instalado (rpm, dpkg o pacman).
fn package_owners(files: &[PathBuf]) -> Vec<Option<(String, u64)>> {
    if files.is_empty() {
        return Vec::new();
    }
    let paths: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    let any = |v: &[Option<(String, u64)>]| v.iter().any(Option::is_some);

    // rpm: una línea por archivo, en orden.
    let mut args = vec!["-qf", "--qf", "@@\t%{NAME}\t%{SIZE}\n"];
    args.extend(refs.iter().copied());
    if let Some(out) = run_ok("rpm", &args) {
        let rows: Vec<Option<(String, u64)>> = out
            .lines()
            .map(|l| {
                let f: Vec<&str> = l.strip_prefix("@@\t")?.split('\t').collect();
                Some((f.first()?.to_string(), f.get(1)?.trim().parse().ok()?))
            })
            .collect();
        if rows.len() == files.len() && any(&rows) {
            return rows;
        }
    }

    // dpkg: «paquete[:arq][, otro]: /ruta», luego Installed-Size en KiB.
    if let Some(out) = run_ok("dpkg", &[&["-S"][..], &refs[..]].concat()) {
        let owner: HashMap<&str, String> = out
            .lines()
            .filter(|l| !l.starts_with("diversion"))
            .filter_map(|l| {
                let (pkgs, path) = l.split_once(": ")?;
                let pkg = pkgs.split(',').next()?.trim().split(':').next()?.to_string();
                Some((path.trim(), pkg))
            })
            .collect();
        if !owner.is_empty() {
            let mut names: Vec<&str> = owner.values().map(String::as_str).collect();
            names.sort_unstable();
            names.dedup();
            let sizes: HashMap<String, u64> = run_ok(
                "dpkg-query",
                &[&["-W", "-f=${Package}\t${Installed-Size}\n"][..], &names[..]].concat(),
            )
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (n, s) = l.split_once('\t')?;
                Some((n.to_string(), s.trim().parse::<u64>().ok()? * 1024))
            })
            .collect();
            let rows: Vec<_> = paths
                .iter()
                .map(|p| {
                    let pkg = owner.get(p.as_str())?;
                    Some((pkg.clone(), *sizes.get(pkg).unwrap_or(&0)))
                })
                .collect();
            if any(&rows) {
                return rows;
            }
        }
    }

    // pacman: «/ruta is owned by paquete versión», luego «Installed Size».
    if let Some(out) = run_ok("pacman", &[&["-Qo"][..], &refs[..]].concat()) {
        let owner: HashMap<String, String> = out
            .lines()
            .filter_map(|l| {
                let (path, rest) = l.split_once(" is owned by ")?;
                Some((path.to_string(), rest.split_whitespace().next()?.to_string()))
            })
            .collect();
        if !owner.is_empty() {
            let mut names: Vec<&str> = owner.values().map(String::as_str).collect();
            names.sort_unstable();
            names.dedup();
            let sizes = parse_pacman_sizes(
                &run_ok("pacman", &[&["-Qi"][..], &names[..]].concat()).unwrap_or_default(),
            );
            return paths
                .iter()
                .map(|p| {
                    let pkg = owner.get(p)?;
                    Some((pkg.clone(), *sizes.get(pkg).unwrap_or(&0)))
                })
                .collect();
        }
    }
    vec![None; files.len()]
}

/// `pacman -Qi` (en inglés): tamaño instalado de cada paquete.
pub(crate) fn parse_pacman_sizes(raw: &str) -> HashMap<String, u64> {
    let mut sizes = HashMap::new();
    let mut name = None;
    for line in raw.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        match k.trim() {
            "Name" => name = Some(v.trim().to_string()),
            "Installed Size" => {
                if let (Some(n), Some(bytes)) = (name.take(), parse_human_size(v.trim())) {
                    sizes.insert(n, bytes);
                }
            }
            _ => {}
        }
    }
    sizes
}

/// «12.34 MiB» → bytes.
pub(crate) fn parse_human_size(raw: &str) -> Option<u64> {
    let mut parts = raw.split_whitespace();
    let value: f64 = parts.next()?.replace(',', ".").parse().ok()?;
    let mult = match parts.next().unwrap_or("B") {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((value * mult) as u64)
}

/// Carpeta instalada de un Flatpak a partir de su `.desktop` exportado (el id es el nombre
/// del archivo o, para los `.desktop` extra, su prefijo).
fn flatpak_app_dir(desktop: &Path, user: bool) -> Option<(String, PathBuf)> {
    let base = if user {
        data_home().join("flatpak/app")
    } else {
        PathBuf::from("/var/lib/flatpak/app")
    };
    let mut id = desktop.file_stem()?.to_string_lossy().into_owned();
    loop {
        let dir = base.join(&id);
        if dir.is_dir() {
            return Some((id, dir));
        }
        let (head, _) = id.rsplit_once('.')?;
        id = head.to_string();
    }
}

/// Aplicaciones instaladas con lo que ocupan: paquetes del sistema, Flatpak y AppImage.
pub(crate) fn collect_apps() -> Vec<Item> {
    let mut apps = malus_de_common::apps::index_applications();
    apps.sort_by(|a, b| a.desktop_file.cmp(&b.desktop_file));
    apps.dedup_by(|a, b| a.desktop_file == b.desktop_file);
    let home = home_dir();

    enum Source {
        Package,
        Flatpak(String, PathBuf, bool),
        AppImage(PathBuf),
        Local,
    }
    let sources: Vec<Source> = apps
        .iter()
        .map(|a| {
            let desktop = a.desktop_file.to_string_lossy();
            if desktop.contains("/flatpak/exports/") {
                let user = a.desktop_file.starts_with(&home);
                match flatpak_app_dir(&a.desktop_file, user) {
                    Some((id, dir)) => Source::Flatpak(id, dir, user),
                    None => Source::Local,
                }
            } else if let Some(img) = appimage_in_exec(&a.exec) {
                Source::AppImage(img)
            } else if a.desktop_file.starts_with(&home) {
                Source::Local
            } else {
                Source::Package
            }
        })
        .collect();

    let pkg_idx: Vec<usize> =
        (0..apps.len()).filter(|&i| matches!(sources[i], Source::Package)).collect();
    let pkg_files: Vec<PathBuf> = pkg_idx.iter().map(|&i| apps[i].desktop_file.clone()).collect();
    let owners: HashMap<usize, (String, u64)> = pkg_idx
        .iter()
        .zip(package_owners(&pkg_files))
        .filter_map(|(&i, o)| o.map(|o| (i, o)))
        .collect();

    let mut seen: HashSet<String> = HashSet::new();
    let mut ids_by_key: HashMap<String, Vec<String>> = HashMap::new();
    let mut keys: Vec<String> = Vec::new();
    let mut items = Vec::new();
    for (i, app) in apps.iter().enumerate() {
        let exec = resolve_exec(&app.exec);
        let exec_meta = exec.as_deref().and_then(|e| fs::metadata(e).ok());
        let is_malus = exec
            .as_deref()
            .and_then(Path::file_name)
            .is_some_and(|n| n.to_string_lossy().starts_with("malus-de"));
        let (key, kind, size, when, path, removal) = match &sources[i] {
            Source::Package => {
                let Some((pkg, size)) = owners.get(&i) else { continue };
                (
                    format!("pkg:{pkg}"),
                    t("settings_general.storage_info_kind_package").to_string(),
                    *size,
                    exec_meta.as_ref().and_then(atime),
                    exec.clone().unwrap_or_else(|| app.desktop_file.clone()),
                    if is_malus || is_protected_package(pkg) {
                        Removal::Never("settings_general.storage_info_never_malus")
                    } else {
                        Removal::Package(pkg.clone())
                    },
                )
            }
            Source::Flatpak(id, dir, user) => {
                let data = home.join(".var/app").join(id);
                let when = fs::metadata(&data).ok().and_then(|m| m.modified().ok()).and_then(|m| {
                    m.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs() as i64)
                });
                (
                    format!("flatpak:{id}"),
                    "Flatpak".to_string(),
                    tree_size(dir),
                    when,
                    dir.clone(),
                    Removal::Flatpak { id: id.clone(), user: *user },
                )
            }
            Source::AppImage(img) => {
                let meta = fs::metadata(img).ok();
                let desktop = app.desktop_file.starts_with(&home).then(|| app.desktop_file.clone());
                (
                    format!("appimage:{}", img.display()),
                    "AppImage".to_string(),
                    meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    meta.as_ref().and_then(atime),
                    img.clone(),
                    if img.starts_with(&home) {
                        Removal::AppImage(desktop)
                    } else {
                        Removal::Never("settings_general.storage_info_never_outside_home")
                    },
                )
            }
            Source::Local => {
                let Some(e) = exec.clone() else { continue };
                (
                    format!("local:{}", e.display()),
                    t("settings_general.storage_info_kind_local").to_string(),
                    exec_meta.as_ref().map(|m| m.len()).unwrap_or(0),
                    exec_meta.as_ref().and_then(atime),
                    e,
                    Removal::Never(if is_malus {
                        "settings_general.storage_info_never_malus"
                    } else {
                        "settings_general.storage_info_never_local"
                    }),
                )
            }
        };
        if let Some(id) = app.desktop_file.file_name() {
            let ids = ids_by_key.entry(key.clone()).or_default();
            let id = id.to_string_lossy().into_owned();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        // Varias entradas del mismo paquete o Flatpak cuentan una vez.
        if !seen.insert(key.clone()) {
            continue;
        }
        keys.push(key);
        items.push(Item {
            name: app.name.clone(),
            icon: ItemIcon::Named(if app.icon.is_empty() {
                "application-x-executable".to_string()
            } else {
                app.icon.clone()
            }),
            kind,
            when,
            size,
            path,
            is_dir: false,
            desktop_ids: Vec::new(),
            removal,
        });
    }
    for (item, key) in items.iter_mut().zip(&keys) {
        item.desktop_ids = ids_by_key.remove(key).unwrap_or_default();
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

/// Línea `Exec=` de un `.desktop` (la de `[Desktop Entry]`, que va primero).
fn desktop_exec(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    raw.lines().find_map(|l| l.strip_prefix("Exec=")).map(|e| e.trim().to_string())
}

/// Tras desinstalar una app, borra las copias de sus `.desktop` en la carpeta personal
/// (`~/.local/share/applications` y `~/.config/autostart`). El gestor de paquetes o Flatpak
/// solo quitan los suyos, y una copia de usuario dejaría la app en la lista de apps.
/// Solo se borra la copia cuyo programa ya no existe o que lanzaba el Flatpak desinstalado.
fn remove_user_launchers(item: &Item) {
    let flatpak_id = match &item.removal {
        Removal::Flatpak { id, .. } => Some(id.as_str()),
        _ => None,
    };
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home_dir().join(".config"));
    let dirs = [data_home().join("applications"), config_home.join("autostart")];
    for path in orphan_launchers(&dirs, &item.desktop_ids, flatpak_id) {
        if !inside_home(&path) {
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => tracing::info!("Lanzador huérfano borrado: {}", path.display()),
            Err(e) => tracing::warn!("No se pudo borrar {}: {e}", path.display()),
        }
    }
}

/// Copias de `ids` en `dirs` cuyo programa ya no existe o que lanzan el Flatpak `flatpak_id`.
fn orphan_launchers(dirs: &[PathBuf], ids: &[String], flatpak_id: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for id in ids {
        for dir in dirs {
            let path = dir.join(id);
            if !path.is_file() {
                continue;
            }
            let Some(exec) = desktop_exec(&path) else { continue };
            let orphan = resolve_exec(&exec).is_none()
                || flatpak_id.is_some_and(|fid| exec.split_whitespace().any(|w| w == fid));
            if orphan {
                out.push(path);
            }
        }
    }
    out
}

// ============================================================================
// Basurero
// ============================================================================

fn trash_root() -> PathBuf {
    data_home().join("Trash")
}

/// `Path=` y `DeletionDate=` de un `.trashinfo`.
pub(crate) fn parse_trashinfo(raw: &str) -> (Option<String>, Option<String>) {
    let mut path = None;
    let mut date = None;
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix("Path=") {
            path = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("DeletionDate=") {
            date = Some(v.trim().to_string());
        }
    }
    (path, date)
}

pub(crate) fn collect_trash() -> Vec<Item> {
    let root = trash_root();
    let Ok(entries) = fs::read_dir(root.join("files")) else {
        return Vec::new();
    };
    let mut items: Vec<Item> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let file_name = e.file_name().to_string_lossy().into_owned();
            let info = root.join("info").join(format!("{file_name}.trashinfo"));
            let (orig, date) = fs::read_to_string(&info).map(|r| parse_trashinfo(&r)).unwrap_or_default();
            let name = orig
                .and_then(|p| glib::Uri::unescape_string(&p, None).map(|s| s.to_string()))
                .and_then(|p| Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| file_name.clone());
            let when = date
                .and_then(|d| glib::DateTime::from_iso8601(&d, Some(&glib::TimeZone::local())).ok())
                .map(|d| d.to_unix())
                .or_else(|| fs::metadata(&info).ok().map(|m| m.mtime()));
            let mut item = file_item(&path, Removal::TrashEntry(info))?;
            item.name = name;
            item.when = when;
            Some(item)
        })
        .collect();
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

fn empty_trash() -> Result<(), String> {
    let root = trash_root();
    let mut first_err = None;
    for sub in ["files", "info", "expunged"] {
        let Ok(entries) = fs::read_dir(root.join(sub)) else { continue };
        for e in entries.flatten() {
            if let Err(err) = remove_any(&e.path()) {
                first_err.get_or_insert_with(|| err.to_string());
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

// ============================================================================
// Correo
// ============================================================================

#[derive(Clone, Debug)]
pub(crate) struct MailClient {
    pub name: &'static str,
    pub size: u64,
    pub desktop_id: Option<String>,
}

type MailSpec = (&'static str, &'static [&'static str], &'static [&'static str]);
const MAIL_CLIENTS: &[MailSpec] = &[
    (
        "Thunderbird",
        &[
            ".thunderbird",
            ".var/app/org.mozilla.Thunderbird/.thunderbird",
            ".var/app/net.thunderbird.Thunderbird/.thunderbird",
            "snap/thunderbird/common/.thunderbird",
        ],
        &[
            "org.mozilla.Thunderbird.desktop",
            "net.thunderbird.Thunderbird.desktop",
            "thunderbird.desktop",
            "thunderbird_thunderbird.desktop",
        ],
    ),
    (
        "Evolution",
        &[
            ".local/share/evolution",
            ".cache/evolution",
            ".var/app/org.gnome.Evolution/data/evolution",
            ".var/app/org.gnome.Evolution/cache/evolution",
        ],
        &["org.gnome.Evolution.desktop"],
    ),
    (
        "Geary",
        &[".local/share/geary", ".var/app/org.gnome.Geary/data/geary"],
        &["org.gnome.Geary.desktop"],
    ),
    ("KMail", &[".local/share/local-mail", ".local/share/akonadi"], &["org.kde.kmail2.desktop"]),
    (
        "Mailspring",
        &[".config/Mailspring", ".var/app/com.getmailspring.Mailspring/config/Mailspring"],
        &["Mailspring.desktop", "com.getmailspring.Mailspring.desktop"],
    ),
    ("Claws Mail", &[".claws-mail"], &["claws-mail.desktop"]),
];

/// Apps de correo con datos guardados en este equipo.
pub(crate) fn collect_mail() -> Vec<MailClient> {
    let home = home_dir();
    MAIL_CLIENTS
        .iter()
        .filter_map(|(name, dirs, ids)| {
            let size = sum_sizes(&dirs.iter().map(|d| home.join(d)).collect::<Vec<_>>());
            (size > 0).then(|| MailClient {
                name: *name,
                size,
                desktop_id: ids
                    .iter()
                    .find(|id| gio::DesktopAppInfo::new(id).is_some())
                    .map(|s| s.to_string()),
            })
        })
        .collect()
}

pub(crate) fn mail_total() -> u64 {
    collect_mail().iter().map(|c| c.size).sum()
}

// ============================================================================
// Desarrollador
// ============================================================================

/// (clave del nombre, ruta relativa a la carpeta personal, ¿se puede borrar?).
const DEV_CACHES: &[(&str, &str, bool)] = &[
    ("settings_general.storage_info_dev_cargo_registry", ".cargo/registry", true),
    ("settings_general.storage_info_dev_cargo_git", ".cargo/git", true),
    ("settings_general.storage_info_dev_rustup", ".rustup/toolchains", false),
    ("settings_general.storage_info_dev_npm", ".npm", true),
    ("settings_general.storage_info_dev_yarn", ".cache/yarn", true),
    ("settings_general.storage_info_dev_pnpm", ".local/share/pnpm/store", true),
    ("settings_general.storage_info_dev_pip", ".cache/pip", true),
    ("settings_general.storage_info_dev_uv", ".cache/uv", true),
    ("settings_general.storage_info_dev_go_build", ".cache/go-build", true),
    ("settings_general.storage_info_dev_go_mod", "go/pkg/mod", true),
    ("settings_general.storage_info_dev_gradle", ".gradle/caches", true),
    ("settings_general.storage_info_dev_maven", ".m2/repository", true),
    ("settings_general.storage_info_dev_pub", ".pub-cache", true),
    ("settings_general.storage_info_dev_ccache", ".cache/ccache", true),
    ("settings_general.storage_info_dev_ccache", ".ccache", true),
    ("settings_general.storage_info_dev_jetbrains", ".cache/JetBrains", true),
    ("settings_general.storage_info_dev_huggingface", ".cache/huggingface", true),
    ("settings_general.storage_info_dev_containers", ".local/share/containers", false),
];

/// Compilaciones de Rust (`target/` con `CACHEDIR.TAG`) y `node_modules` de los proyectos.
pub(crate) fn scan_project_builds(root: &Path) -> Vec<(PathBuf, bool)> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if name == "target" && path.join("CACHEDIR.TAG").is_file() {
                found.push((path, true));
            } else if name == "node_modules" {
                found.push((path, false));
            } else if depth + 1 < PROJECT_SCAN_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
    found.sort();
    found
}

pub(crate) fn collect_developer() -> Vec<Item> {
    let home = home_dir();
    let mut items = Vec::new();
    for (key, rel, deletable) in DEV_CACHES {
        let path = home.join(rel);
        if !path.is_dir() {
            continue;
        }
        let size = tree_size(&path);
        if size == 0 {
            continue;
        }
        items.push(Item {
            name: t(key).to_string(),
            icon: ItemIcon::Named("folder-symbolic".to_string()),
            kind: t(if *deletable {
                "settings_general.storage_info_kind_cache"
            } else {
                "settings_general.storage_info_kind_toolchain"
            })
            .to_string(),
            when: fs::metadata(&path).ok().as_ref().and_then(atime),
            size,
            path,
            is_dir: true,
            desktop_ids: Vec::new(),
            removal: if *deletable {
                Removal::Delete
            } else {
                Removal::Never("settings_general.storage_info_never_tool")
            },
        });
    }
    for (path, is_rust) in scan_project_builds(&home) {
        let project = path
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (name_key, kind_key) = if is_rust {
            ("settings_general.storage_info_dev_rust_build_fmt", "settings_general.storage_info_kind_build")
        } else {
            ("settings_general.storage_info_dev_node_modules_fmt", "settings_general.storage_info_kind_deps")
        };
        items.push(Item {
            name: tf(name_key, &[("project", &project)]),
            icon: ItemIcon::Named("folder-symbolic".to_string()),
            kind: t(kind_key).to_string(),
            when: fs::metadata(&path).ok().as_ref().and_then(atime),
            size: tree_size(&path),
            path,
            is_dir: true,
            desktop_ids: Vec::new(),
            removal: Removal::Delete,
        });
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

pub(crate) fn developer_total() -> u64 {
    collect_developer().iter().map(|i| i.size).sum()
}

// ============================================================================
// Documentos, fotos y apps no compatibles
// ============================================================================

pub(crate) fn documents_dirs() -> [PathBuf; 2] {
    [
        xdg_dir(glib::UserDirectory::Documents, "Documentos"),
        xdg_dir(glib::UserDirectory::Downloads, "Descargas"),
    ]
}

pub(crate) fn photos_dirs() -> [PathBuf; 2] {
    [
        xdg_dir(glib::UserDirectory::Pictures, "Imágenes"),
        xdg_dir(glib::UserDirectory::Videos, "Vídeos"),
    ]
}

/// Biblioteca de Shotwell (miniaturas y base de datos), si la hay.
fn photo_library_size() -> u64 {
    let home = home_dir();
    sum_sizes(&[
        home.join(".local/share/shotwell"),
        home.join(".cache/shotwell"),
        home.join(".var/app/org.gnome.Shotwell/data/shotwell"),
    ])
}

pub(crate) fn elf_machine(path: &Path) -> Option<u16> {
    use std::io::Read;
    let mut head = [0u8; 20];
    let n = fs::File::open(path).and_then(|mut f| f.read(&mut head)).ok()?;
    (n == 20 && &head[..4] == b"\x7fELF").then(|| u16::from_le_bytes([head[18], head[19]]))
}

fn machine_name(machine: u16) -> &'static str {
    match machine {
        0x3e => "x86_64",
        0xb7 => "aarch64",
        0x03 => "i686",
        0x28 => "armv7",
        0xf3 => "riscv64",
        0x14 | 0x15 => "PowerPC",
        _ => "?",
    }
}

/// Arquitecturas que este equipo ejecuta: la suya y su variante de 32 bits.
fn host_machines() -> &'static [u16] {
    match std::env::consts::ARCH {
        "x86_64" => &[0x3e, 0x03],
        "aarch64" => &[0xb7, 0x28],
        "x86" => &[0x03],
        "arm" => &[0x28],
        "riscv64" => &[0xf3],
        _ => &[],
    }
}

/// Programas sueltos (AppImage, binarios) compilados para otra arquitectura.
pub(crate) fn collect_incompatible() -> Vec<Item> {
    let home = home_dir();
    let host = host_machines();
    if host.is_empty() {
        return Vec::new();
    }
    let dirs = [
        home.join("Applications"),
        home.join("Aplicaciones"),
        home.join("AppImages"),
        home.join(".local/bin"),
        xdg_dir(glib::UserDirectory::Downloads, "Descargas"),
    ];
    let mut items = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let Some(machine) = elf_machine(&path) else { continue };
            if host.contains(&machine) {
                continue;
            }
            if let Some(mut item) = file_item(&path, Removal::Trash) {
                item.kind = machine_name(machine).to_string();
                item.icon = ItemIcon::Named("application-x-executable".to_string());
                items.push(item);
            }
        }
    }
    items.sort_by(|a, b| b.size.cmp(&a.size));
    items
}

// ============================================================================
// Sistema
// ============================================================================

#[derive(Clone, Debug, Default)]
pub(crate) struct SystemComponents {
    pub pretty_name: String,
    pub kernel: String,
    pub components: Vec<(String, u64)>,
}

fn installed_packages_total() -> Option<u64> {
    if let Some(out) = run_ok("rpm", &["-qa", "--qf", "%{SIZE}\n"]) {
        let total: u64 = out.lines().filter_map(|l| l.trim().parse::<u64>().ok()).sum();
        if total > 0 {
            return Some(total);
        }
    }
    if let Some(out) = run_ok("dpkg-query", &["-W", "-f=${Installed-Size}\n"]) {
        let total: u64 = out.lines().filter_map(|l| l.trim().parse::<u64>().ok()).sum();
        if total > 0 {
            return Some(total * 1024);
        }
    }
    let out = run_ok("pacman", &["-Qi"])?;
    let total: u64 = parse_pacman_sizes(&out).values().sum();
    (total > 0).then_some(total)
}

pub(crate) fn collect_system() -> SystemComponents {
    let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let pretty_name = crate::general_pane::parse_os_release_pretty_name(&os_release)
        .unwrap_or_else(|| "Linux".to_string());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_string();

    let mut components = Vec::new();
    let boot: Vec<PathBuf> = fs::read_dir("/boot")
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    let mut kernels: Vec<String> = fs::read_dir("/usr/lib/modules")
        .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    kernels.sort();
    for ver in kernels.iter().rev() {
        let mut size = tree_size(&Path::new("/usr/lib/modules").join(ver));
        size += boot
            .iter()
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(ver.as_str())))
            .filter_map(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .sum::<u64>();
        let key = if *ver == kernel {
            "settings_general.storage_info_sys_kernel_current_fmt"
        } else {
            "settings_general.storage_info_sys_kernel_fmt"
        };
        components.push((tf(key, &[("version", ver)]), size));
    }
    components.push((
        t("settings_general.storage_info_sys_firmware").to_string(),
        tree_size(Path::new("/usr/lib/firmware")),
    ));
    if let Some(total) = installed_packages_total() {
        components.push((t("settings_general.storage_info_sys_packages").to_string(), total));
    }
    let runtimes = sum_sizes(&[
        PathBuf::from("/var/lib/flatpak/runtime"),
        data_home().join("flatpak/runtime"),
    ]);
    if runtimes > 0 {
        components.push((t("settings_general.storage_info_sys_flatpak_runtimes").to_string(), runtimes));
    }
    let malus: u64 = fs::read_dir("/usr/local/bin")
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("malus-de"))
                .filter_map(|e| e.metadata().ok())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0);
    if malus > 0 {
        components.push(("Malus DE".to_string(), malus));
    }
    let journal = tree_size(Path::new("/var/log/journal"));
    if journal > 0 {
        components.push((t("settings_general.storage_info_sys_journal").to_string(), journal));
    }
    SystemComponents { pretty_name, kernel, components }
}

// ============================================================================
// Acciones de escritorio
// ============================================================================

fn file_manager_call(method: &'static str, path: &Path) {
    let uri = gio::File::for_path(path).uri().to_string();
    let fallback = path.to_path_buf();
    gio::bus_get(gio::BusType::Session, gio::Cancellable::NONE, move |res| {
        let open_parent = move || {
            let dir = if method == "ShowItems" {
                fallback.parent().map(Path::to_path_buf).unwrap_or_else(|| fallback.clone())
            } else {
                fallback.clone()
            };
            let _ = gio::AppInfo::launch_default_for_uri(
                &gio::File::for_path(&dir).uri(),
                gio::AppLaunchContext::NONE,
            );
        };
        let Ok(conn) = res else {
            open_parent();
            return;
        };
        conn.call(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1",
            method,
            Some(&(vec![uri], "").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
            move |r| {
                if r.is_err() {
                    open_parent();
                }
            },
        );
    });
}

/// Muestra el archivo seleccionado en Branches.
fn reveal(path: &Path) {
    file_manager_call("ShowItems", path);
}

/// Abre una carpeta en Branches.
fn open_folder(path: &Path) {
    file_manager_call("ShowFolders", path);
}

fn launch_desktop(id: &str) {
    if let Some(app) = gio::DesktopAppInfo::new(id) {
        let _ = app.launch(&[], gio::AppLaunchContext::NONE);
    }
}

/// Centro de software instalado, si lo hay.
fn software_center() -> Option<String> {
    [
        "org.gnome.Software.desktop",
        "org.kde.discover.desktop",
        "io.github.kolunmi.Bazaar.desktop",
        "io.elementary.appcenter.desktop",
        "pamac-manager.desktop",
    ]
    .iter()
    .find(|id| gio::DesktopAppInfo::new(id).is_some())
    .map(|s| s.to_string())
}

/// Ruta como migas: `Inicio › Descargas › archivo.zip`.
pub(crate) fn path_crumbs(path: &Path) -> String {
    let home = home_dir();
    let (head, rest) = match path.strip_prefix(&home) {
        Ok(rest) => (t("settings_general.storage_info_home").to_string(), rest),
        Err(_) => ("/".to_string(), path.strip_prefix("/").unwrap_or(path)),
    };
    std::iter::once(head)
        .chain(rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()))
        .collect::<Vec<_>>()
        .join("  ›  ")
}

fn short_date(unix: i64) -> String {
    glib::DateTime::from_unix_local(unix)
        .ok()
        .and_then(|d| d.format("%d/%m/%y, %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn icon_image(icon: &ItemIcon, size: i32) -> Image {
    let img = match icon {
        ItemIcon::Named(name) if name.starts_with('/') => Image::from_file(name),
        ItemIcon::Named(name) => Image::from_icon_name(name),
        ItemIcon::ContentType(ct) => Image::from_gicon(&gio::content_type_get_icon(ct)),
    };
    img.set_pixel_size(size);
    img
}

// ============================================================================
// Tabla ordenable
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    Name,
    Kind,
    When,
    Size,
}

impl Col {
    fn width(self) -> i32 {
        match self {
            Col::Name => 0,
            Col::Kind => 150,
            Col::When => 140,
            Col::Size => 92,
        }
    }

    /// Los nombres empiezan de la A; las fechas y los tamaños, del mayor.
    fn ascending_first(self) -> bool {
        matches!(self, Col::Name | Col::Kind)
    }

    fn compare(self, a: &Item, b: &Item) -> Ordering {
        match self {
            Col::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Col::Kind => a.kind.to_lowercase().cmp(&b.kind.to_lowercase()),
            Col::When => a.when.cmp(&b.when),
            Col::Size => a.size.cmp(&b.size),
        }
    }
}

type SelectFn = Rc<dyn Fn(Option<Item>)>;

struct Table {
    root: GtkBox,
    list: ListBox,
    placeholder: Label,
    cols: Vec<Col>,
    arrows: Vec<Label>,
    items: RefCell<Vec<Item>>,
    order: RefCell<Vec<usize>>,
    sort: Cell<(usize, bool)>,
    listeners: RefCell<Vec<SelectFn>>,
}

fn sorted_order(items: &[Item], col: usize, cols: &[Col], ascending: bool) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..items.len()).collect();
    let c = cols.get(col).copied().unwrap_or(Col::Name);
    idx.sort_by(|&a, &b| {
        let o = c.compare(&items[a], &items[b]);
        if ascending {
            o
        } else {
            o.reverse()
        }
    });
    idx
}

impl Table {
    fn new(cols: &[(Col, &str)], sort: (usize, bool)) -> Rc<Self> {
        let header = GtkBox::builder()
            .orientation(Orientation::Horizontal)
            .css_classes(["system-report-md-header"])
            .build();
        let mut arrows = Vec::new();
        let mut buttons = Vec::new();
        for (col, title) in cols {
            let inner = GtkBox::builder().orientation(Orientation::Horizontal).spacing(6).build();
            inner.append(
                &Label::builder()
                    .label(*title)
                    .xalign(if *col == Col::Size { 1.0 } else { 0.0 })
                    .hexpand(true)
                    .max_width_chars(1)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .build(),
            );
            let arrow = Label::builder().css_classes(["system-report-md-arrow"]).build();
            inner.append(&arrow);
            let btn = Button::builder()
                .child(&inner)
                .has_frame(false)
                .css_classes(["system-report-md-col"])
                .build();
            if *col == Col::Name {
                btn.set_hexpand(true);
            } else {
                btn.set_width_request(col.width());
            }
            header.append(&btn);
            arrows.push(arrow);
            buttons.push(btn);
        }

        let list = ListBox::builder()
            .selection_mode(SelectionMode::Single)
            .css_classes(["system-report-md-list"])
            .build();
        let placeholder = Label::builder()
            .label(t("settings_general.storage_calculating"))
            .css_classes(["card-section-sub"])
            .margin_top(24)
            .margin_bottom(24)
            .build();
        list.set_placeholder(Some(&placeholder));
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .min_content_height(TABLE_HEIGHT)
            .max_content_height(TABLE_HEIGHT)
            .child(&list)
            .build();
        let root = GtkBox::builder()
            .orientation(Orientation::Vertical)
            .css_classes(["storage-info-table"])
            .overflow(gtk4::Overflow::Hidden)
            .build();
        root.append(&header);
        root.append(&scroll);

        let table = Rc::new(Table {
            root,
            list: list.clone(),
            placeholder,
            cols: cols.iter().map(|(c, _)| *c).collect(),
            arrows,
            items: RefCell::new(Vec::new()),
            order: RefCell::new(Vec::new()),
            sort: Cell::new(sort),
            listeners: RefCell::new(Vec::new()),
        });
        for (i, btn) in buttons.iter().enumerate() {
            let w = Rc::downgrade(&table);
            btn.connect_clicked(move |_| {
                let Some(t) = w.upgrade() else { return };
                let (c, asc) = t.sort.get();
                let next = if c == i { !asc } else { t.cols[i].ascending_first() };
                t.sort.set((i, next));
                t.populate();
            });
        }
        let w = Rc::downgrade(&table);
        list.connect_row_selected(move |_, row| {
            let Some(t) = w.upgrade() else { return };
            let item = t.item_at(row);
            let listeners: Vec<SelectFn> = t.listeners.borrow().clone();
            for l in listeners {
                l(item.clone());
            }
        });
        table.populate();
        table
    }

    fn item_at(&self, row: Option<&ListBoxRow>) -> Option<Item> {
        let pos = usize::try_from(row?.index()).ok()?;
        let i = *self.order.borrow().get(pos)?;
        self.items.borrow().get(i).cloned()
    }

    fn connect_select(&self, f: impl Fn(Option<Item>) + 'static) {
        self.listeners.borrow_mut().push(Rc::new(f));
    }

    fn selected(&self) -> Option<Item> {
        self.item_at(self.list.selected_row().as_ref())
    }

    fn total(&self) -> u64 {
        self.items.borrow().iter().map(|i| i.size).sum()
    }

    fn set_items(&self, items: Vec<Item>) {
        *self.items.borrow_mut() = items;
        self.placeholder.set_label(t("settings_general.storage_info_empty"));
        self.populate();
    }

    fn remove_path(&self, path: &Path) {
        self.items.borrow_mut().retain(|i| i.path != path);
        self.populate();
    }

    fn row_widget(&self, item: &Item) -> GtkBox {
        let line = GtkBox::builder().orientation(Orientation::Horizontal).build();
        for col in &self.cols {
            match col {
                Col::Name => {
                    let cell = GtkBox::builder()
                        .orientation(Orientation::Horizontal)
                        .spacing(6)
                        .hexpand(true)
                        .css_classes(["system-report-md-cell"])
                        .build();
                    cell.append(&icon_image(&item.icon, 16));
                    cell.append(
                        &Label::builder()
                            .label(&item.name)
                            .tooltip_text(item.name.as_str())
                            .xalign(0.0)
                            .hexpand(true)
                            .max_width_chars(1)
                            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                            .build(),
                    );
                    line.append(&cell);
                }
                other => {
                    let text = match other {
                        Col::Kind => item.kind.clone(),
                        Col::When => item.when.map(short_date).unwrap_or_default(),
                        _ => format_bytes_human(item.size),
                    };
                    line.append(
                        &Label::builder()
                            .label(&text)
                            .xalign(if *other == Col::Size { 1.0 } else { 0.0 })
                            .width_request(other.width())
                            .max_width_chars(1)
                            .ellipsize(gtk4::pango::EllipsizeMode::End)
                            .css_classes(["system-report-md-cell"])
                            .build(),
                    );
                }
            }
        }
        line
    }

    fn populate(&self) {
        let (column, ascending) = self.sort.get();
        for (c, arrow) in self.arrows.iter().enumerate() {
            arrow.set_label(match (c == column, ascending) {
                (false, _) => "",
                (true, true) => "⌃",
                (true, false) => "⌄",
            });
        }
        let selected = self.selected().map(|i| i.path);
        self.list.remove_all();
        let next = sorted_order(&self.items.borrow(), column, &self.cols, ascending);
        *self.order.borrow_mut() = next.clone();
        {
            let items = self.items.borrow();
            for &i in &next {
                self.list.append(&self.row_widget(&items[i]));
            }
        }
        let pos = selected.and_then(|p| {
            let items = self.items.borrow();
            next.iter().position(|&i| items[i].path == p)
        });
        match pos.and_then(|p| self.list.row_at_index(p as i32)) {
            Some(row) => self.list.select_row(Some(&row)),
            None => self.list.select_row(None::<&ListBoxRow>),
        }
    }
}

// ============================================================================
// Explorador de archivos (columnas)
// ============================================================================

struct Explorer {
    scroll: ScrolledWindow,
    columns_box: GtkBox,
    columns: RefCell<Vec<(ScrolledWindow, ListBox, Rc<RefCell<Vec<Item>>>)>>,
    selected: RefCell<Option<Item>>,
    on_select: RefCell<Option<SelectFn>>,
}

impl Explorer {
    fn new(root: PathBuf) -> Rc<Self> {
        let columns_box = GtkBox::builder().orientation(Orientation::Horizontal).build();
        let scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .min_content_height(TABLE_HEIGHT + 24)
            .child(&columns_box)
            .css_classes(["storage-info-table"])
            .build();
        scroll.set_overflow(gtk4::Overflow::Hidden);
        let ex = Rc::new(Explorer {
            scroll,
            columns_box,
            columns: RefCell::new(Vec::new()),
            selected: RefCell::new(None),
            on_select: RefCell::new(None),
        });
        ex.push_column(root);
        ex
    }

    fn notify(&self, item: Option<Item>) {
        *self.selected.borrow_mut() = item.clone();
        let cb = self.on_select.borrow().clone();
        if let Some(cb) = cb {
            cb(item);
        }
    }

    fn truncate(&self, keep: usize) {
        let mut cols = self.columns.borrow_mut();
        while cols.len() > keep {
            if let Some((scroll, _, _)) = cols.pop() {
                self.columns_box.remove(&scroll);
            }
        }
    }

    fn push_column(self: &Rc<Self>, dir: PathBuf) {
        let index = self.columns.borrow().len();
        let list = ListBox::builder()
            .selection_mode(SelectionMode::Single)
            .css_classes(["system-report-md-list"])
            .build();
        let placeholder = Label::builder()
            .label(t("settings_general.storage_calculating"))
            .css_classes(["card-section-sub"])
            .margin_top(24)
            .build();
        list.set_placeholder(Some(&placeholder));
        let col_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .width_request(230)
            .min_content_height(TABLE_HEIGHT + 24)
            .child(&list)
            .css_classes(["storage-info-column"])
            .build();
        self.columns_box.append(&col_scroll);
        let items: Rc<RefCell<Vec<Item>>> = Rc::new(RefCell::new(Vec::new()));
        self.columns.borrow_mut().push((col_scroll.clone(), list.clone(), items.clone()));

        let w: Weak<Explorer> = Rc::downgrade(self);
        let items_sel = items.clone();
        list.connect_row_selected(move |_, row| {
            let Some(ex) = w.upgrade() else { return };
            let item = row
                .and_then(|r| usize::try_from(r.index()).ok())
                .and_then(|i| items_sel.borrow().get(i).cloned());
            ex.truncate(index + 1);
            if let Some(it) = item.as_ref().filter(|it| it.is_dir) {
                ex.push_column(it.path.clone());
            }
            ex.notify(item);
        });

        let (tx, rx) = async_channel::bounded::<Vec<Item>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(collect_dir_entries(&dir, Removal::Trash));
        });
        let hadj = self.scroll.hadjustment();
        glib::spawn_future_local(async move {
            let Ok(loaded) = rx.recv().await else { return };
            for it in &loaded {
                list.append(&explorer_row(it));
            }
            placeholder.set_label(t("settings_general.storage_info_empty"));
            *items.borrow_mut() = loaded;
            glib::idle_add_local_once(move || hadj.set_value(hadj.upper()));
        });
    }

    /// Quita un elemento ya borrado de su columna y las columnas que colgaban de él.
    fn remove_path(self: &Rc<Self>, path: &Path) {
        let found = self.columns.borrow().iter().enumerate().find_map(|(c, (_, list, items))| {
            let pos = items.borrow().iter().position(|i| i.path == path)?;
            Some((c, list.clone(), items.clone(), pos))
        });
        if let Some((c, list, items, pos)) = found {
            self.truncate(c + 1);
            items.borrow_mut().remove(pos);
            if let Some(row) = list.row_at_index(pos as i32) {
                list.remove(&row);
            }
            list.select_row(None::<&ListBoxRow>);
            self.notify(None);
        }
    }
}

fn explorer_row(item: &Item) -> GtkBox {
    let line = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(6)
        .css_classes(["system-report-md-cell"])
        .build();
    line.append(&icon_image(&item.icon, 16));
    line.append(
        &Label::builder()
            .label(&item.name)
            .tooltip_text(item.name.as_str())
            .xalign(0.0)
            .hexpand(true)
            .max_width_chars(1)
            .ellipsize(gtk4::pango::EllipsizeMode::Middle)
            .build(),
    );
    line.append(
        &Label::builder()
            .label(format_bytes_human(item.size))
            .css_classes(["dim-label"])
            .build(),
    );
    line.append(
        &Label::builder()
            .label(if item.is_dir { "›" } else { " " })
            .width_request(10)
            .css_classes(["dim-label"])
            .build(),
    );
    line
}

// ============================================================================
// Piezas de los modales
// ============================================================================

/// Botón ⓘ de una fila de categoría.
pub(crate) fn info_button(
    cat: Category,
    parent: &ApplicationWindow,
    on_changed: Rc<dyn Fn()>,
) -> gtk4::Overlay {
    let glyph = Label::builder()
        .label("i")
        .css_classes(["bt-info-glyph"])
        .halign(Align::Center)
        .valign(Align::Center)
        .build();
    let btn = Button::builder()
        .child(&glyph)
        .css_classes(["wifi-more-btn"])
        .has_frame(false)
        .valign(Align::Center)
        .tooltip_text(cat.title())
        .build();
    let wrap = surface::round(&btn, 20, surface::Round::Outline);
    let parent = parent.clone();
    btn.connect_clicked(move |_| show(cat, &parent, on_changed.clone()));
    wrap
}

pub(crate) fn show(cat: Category, parent: &ApplicationWindow, on_changed: Rc<dyn Fn()>) {
    match cat {
        Category::Apps | Category::Trash | Category::Developer => show_list(cat, parent, on_changed),
        Category::Documents => show_documents(parent, on_changed),
        Category::Mail => show_mail(parent),
        Category::Photos => show_photos(parent),
        Category::Cloud => show_cloud(parent),
        Category::System => show_system(parent),
    }
}

fn modal(parent: &ApplicationWindow, cat: Category, width: i32) -> (gtk4::Window, GtkBox) {
    let dlg = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(cat.title())
        .default_width(width)
        .build();
    crate::attach_modal_scrim(&dlg, parent);
    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(12)
        .margin_top(20)
        .margin_bottom(18)
        .margin_start(20)
        .margin_end(20)
        .build();
    (dlg, vbox)
}

fn titled(cat: Category, size: Option<u64>) -> String {
    match size {
        Some(s) => format!("{} – {}", cat.title(), format_bytes_human(s)),
        None => format!("{} – {}", cat.title(), t("settings_general.storage_calculating")),
    }
}

/// Icono, título («Aplicaciones – 11.38 GB») y, a la derecha, el botón de la categoría.
fn header(cat: Category, title: &Label, extra: Option<&gtk4::Widget>) -> GtkBox {
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(12).build();
    let (top, bot) = cat.colors();
    row.append(&badge::badge(36, cat.icon(), 20, WIFI_BADGE_SQUIRCLE_RADIUS, top, bot));
    title.set_hexpand(true);
    title.set_xalign(0.0);
    title.add_css_class("storage-info-title");
    row.append(title);
    if let Some(w) = extra {
        row.append(w);
    }
    row
}

fn description(text: &str) -> Label {
    Label::builder()
        .label(text)
        .css_classes(["card-section-sub"])
        .wrap(true)
        .max_width_chars(80)
        .xalign(0.0)
        .build()
}

fn path_bar() -> Label {
    Label::builder()
        .css_classes(["card-section-sub", "storage-info-path"])
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::Start)
        .build()
}

/// Pie: las acciones y «Listo», todo a la derecha.
fn footer(dlg: &gtk4::Window, left: &[&gtk4::Overlay]) -> GtkBox {
    let row = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .margin_top(4)
        .build();
    row.append(&GtkBox::builder().hexpand(true).build());
    for w in left {
        row.append(*w);
    }
    let (done_w, done_b) = button::pill(t("settings_general.done_btn"), surface::Pill::Accent);
    let d = dlg.clone();
    done_b.connect_clicked(move |_| crate::close_attached_modal(&d));
    row.append(&done_w);
    row
}

fn present(dlg: &gtk4::Window, vbox: &GtkBox, parent: &ApplicationWindow) {
    dlg.set_child(Some(vbox));
    crate::present_attached_modal(dlg, parent);
}

/// Pide confirmación, borra en un hilo y avisa del resultado.
fn confirm_removal(parent: &ApplicationWindow, item: Item, on_done: impl Fn(&Item) + 'static) {
    let title = tf("settings_general.storage_info_delete_title_fmt", &[("name", &item.name)]);
    let size = format_bytes_human(item.size);
    let body = match item.removal {
        Removal::Trash => tf("settings_general.storage_info_delete_trash_body_fmt", &[("size", &size)]),
        Removal::Flatpak { .. } => {
            tf("settings_general.storage_info_delete_app_body_fmt", &[("size", &size)])
        }
        _ => tf("settings_general.storage_info_delete_body_fmt", &[("size", &size)]),
    };
    let parent_c = parent.clone();
    let on_done = Rc::new(on_done);
    show_mac_confirm(parent, &title, &body, t("settings_general.storage_info_delete_btn"), move || {
        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
        let it = item.clone();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(perform_removal(&it));
        });
        let (parent, item, on_done) = (parent_c.clone(), item.clone(), on_done.clone());
        glib::spawn_future_local(async move {
            match rx.recv().await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(()) => on_done(&item),
                Err(msg) => show_mac_alert(&parent, t("settings_general.storage_info_delete_failed"), &msg),
            }
        });
    });
}

/// «Mostrar en Branches» y «Eliminar…», que actúan sobre lo que devuelva `selected`.
fn item_buttons(
    parent: &ApplicationWindow,
    selected: Rc<dyn Fn() -> Option<Item>>,
    on_removed: Rc<dyn Fn(&Item)>,
) -> (gtk4::Overlay, gtk4::Overlay, Rc<dyn Fn(Option<&Item>)>) {
    let (reveal_w, reveal_b) =
        button::pill(t("settings_general.storage_info_show_in_branches"), surface::Pill::Soft);
    let (delete_w, delete_b) = button::pill(t("settings_general.storage_info_delete_ellipsis"), surface::Pill::Soft);
    let s = selected.clone();
    reveal_b.connect_clicked(move |_| {
        if let Some(it) = s() {
            reveal(&it.path);
        }
    });
    let parent_c = parent.clone();
    delete_b.connect_clicked(move |_| {
        if let Some(it) = selected() {
            let done = on_removed.clone();
            if matches!(it.removal, Removal::Package(_) | Removal::Flatpak { .. }) {
                show_uninstall_dialog(&parent_c, it, move |i| done(i));
            } else {
                confirm_removal(&parent_c, it, move |i| done(i));
            }
        }
    });
    let update: Rc<dyn Fn(Option<&Item>)> = {
        let (rw, rb, dw, db) = (reveal_w.clone(), reveal_b.clone(), delete_w.clone(), delete_b.clone());
        Rc::new(move |item: Option<&Item>| {
            let can_reveal = item.is_some_and(|i| i.path.exists());
            rb.set_sensitive(can_reveal);
            rw.set_sensitive(can_reveal);
            let can_delete = item.is_some_and(Item::removable);
            db.set_sensitive(can_delete);
            dw.set_sensitive(can_delete);
            let tip = match item.map(|i| &i.removal) {
                Some(Removal::Never(reason)) => Some(t(reason)),
                _ => None,
            };
            db.set_tooltip_text(tip);
        })
    };
    update(None);
    (reveal_w, delete_w, update)
}

// ============================================================================
// Modales
// ============================================================================

/// Aplicaciones, Basurero y Desarrollador: cabecera, tabla, ruta y acciones.
fn show_list(cat: Category, parent: &ApplicationWindow, on_changed: Rc<dyn Fn()>) {
    let (dlg, vbox) = modal(parent, cat, 720);
    let title = Label::new(Some(&titled(cat, None)));

    let (desc, cols, sort): (&str, Vec<(Col, &str)>, (usize, bool)) = match cat {
        Category::Apps => (
            "settings_general.storage_info_apps_desc",
            vec![
                (Col::Name, t("settings_general.storage_info_col_name")),
                (Col::Kind, t("settings_general.storage_info_col_kind")),
                (Col::When, t("settings_general.storage_info_col_last_access")),
                (Col::Size, t("settings_general.storage_info_col_size")),
            ],
            (3, false),
        ),
        Category::Trash => (
            "settings_general.storage_info_trash_desc",
            vec![
                (Col::Name, t("settings_general.storage_info_col_name")),
                (Col::When, t("settings_general.storage_info_col_deleted")),
                (Col::Size, t("settings_general.storage_info_col_size")),
            ],
            (2, false),
        ),
        _ => (
            "settings_general.storage_info_dev_desc",
            vec![
                (Col::Name, t("settings_general.storage_info_col_name")),
                (Col::Kind, t("settings_general.storage_info_col_type")),
                (Col::Size, t("settings_general.storage_info_col_size")),
            ],
            (2, false),
        ),
    };
    let table = Table::new(&cols, sort);

    // Botón de la cabecera: «Vaciar basurero…» o «Abrir el centro de software».
    let extra: Option<gtk4::Overlay> = match cat {
        Category::Trash => {
            let (w, b) = button::pill(t("settings_general.storage_info_empty_trash"), surface::Pill::Soft);
            let (parent_c, table_c, title_c, changed) =
                (parent.clone(), table.clone(), title.clone(), on_changed.clone());
            b.connect_clicked(move |_| {
                let count = table_c.items.borrow().len();
                if count == 0 {
                    return;
                }
                let body = tf(
                    "settings_general.storage_info_empty_trash_body_fmt",
                    &[("count", &count.to_string()), ("size", &format_bytes_human(table_c.total()))],
                );
                let (table_c, title_c, changed, parent_e) =
                    (table_c.clone(), title_c.clone(), changed.clone(), parent_c.clone());
                show_mac_confirm(
                    &parent_c,
                    t("settings_general.storage_info_empty_trash_title"),
                    &body,
                    t("settings_general.storage_info_empty_trash_btn"),
                    move || {
                        let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
                        std::thread::spawn(move || {
                            let _ = tx.send_blocking(empty_trash());
                        });
                        let (table, title, changed, parent) =
                            (table_c.clone(), title_c.clone(), changed.clone(), parent_e.clone());
                        glib::spawn_future_local(async move {
                            let result = rx.recv().await.unwrap_or_else(|e| Err(e.to_string()));
                            let remaining = collect_trash();
                            let total = remaining.iter().map(|i| i.size).sum();
                            table.set_items(remaining);
                            title.set_label(&titled(Category::Trash, Some(total)));
                            changed();
                            if let Err(msg) = result {
                                show_mac_alert(&parent, t("settings_general.storage_info_delete_failed"), &msg);
                            }
                        });
                    },
                );
            });
            Some(w)
        }
        Category::Apps => software_center().map(|id| {
            let (w, b) = button::pill(t("settings_general.storage_info_open_software"), surface::Pill::Soft);
            b.connect_clicked(move |_| launch_desktop(&id));
            w
        }),
        _ => None,
    };
    vbox.append(&header(cat, &title, extra.as_ref().map(|w| w.upcast_ref::<gtk4::Widget>())));
    vbox.append(&description(t(desc)));
    vbox.append(&table.root);
    let path_lbl = path_bar();
    vbox.append(&path_lbl);

    let selected: Rc<dyn Fn() -> Option<Item>> = {
        let tb = table.clone();
        Rc::new(move || tb.selected())
    };
    let on_removed: Rc<dyn Fn(&Item)> = {
        let (tb, title_c, changed) = (table.clone(), title.clone(), on_changed.clone());
        Rc::new(move |it: &Item| {
            tb.remove_path(&it.path);
            title_c.set_label(&titled(cat, Some(tb.total())));
            changed();
        })
    };
    let (reveal_w, delete_w, update) = item_buttons(parent, selected, on_removed);
    {
        let pl = path_lbl.clone();
        table.connect_select(move |item| {
            pl.set_label(&item.as_ref().map(|i| path_crumbs(&i.path)).unwrap_or_default());
            update(item.as_ref());
        });
    }
    vbox.append(&footer(&dlg, &[&reveal_w, &delete_w]));

    let (tx, rx) = async_channel::bounded::<Vec<Item>>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(match cat {
            Category::Apps => collect_apps(),
            Category::Trash => collect_trash(),
            _ => collect_developer(),
        });
    });
    let (tb, title_c) = (table.clone(), title.clone());
    glib::spawn_future_local(async move {
        if let Ok(items) = rx.recv().await {
            let total = items.iter().map(|i| i.size).sum();
            tb.set_items(items);
            title_c.set_label(&titled(cat, Some(total)));
        }
    });
    present(&dlg, &vbox, parent);
}

/// Documentos: archivos grandes, descargas, apps no compatibles y explorador.
fn show_documents(parent: &ApplicationWindow, on_changed: Rc<dyn Fn()>) {
    let cat = Category::Documents;
    let (dlg, vbox) = modal(parent, cat, 760);
    let title = Label::new(Some(&titled(cat, None)));
    vbox.append(&header(cat, &title, None));
    vbox.append(&description(t("settings_general.storage_info_docs_desc")));

    let track = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .homogeneous(true)
        .spacing(2)
        .halign(Align::Center)
        .css_classes(["bat-segmented-track"])
        .build();
    let tab_keys = [
        "settings_general.storage_info_docs_tab_large",
        "settings_general.storage_info_docs_tab_downloads",
        "settings_general.storage_info_docs_tab_incompatible",
        "settings_general.storage_info_docs_tab_browser",
    ];
    let tabs: Vec<Button> = tab_keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let b = Button::builder().label(t(k)).has_frame(false).css_classes(["bat-seg-tab"]).build();
            if i == 0 {
                b.add_css_class("bat-seg-tab-active");
            }
            track.append(&b);
            b
        })
        .collect();
    vbox.append(&track);

    let file_cols = |when: &'static str| {
        vec![
            (Col::Name, t("settings_general.storage_info_col_name")),
            (Col::Kind, t("settings_general.storage_info_col_kind")),
            (Col::When, t(when)),
            (Col::Size, t("settings_general.storage_info_col_size")),
        ]
    };
    let large = Table::new(&file_cols("settings_general.storage_info_col_last_access"), (3, false));
    let downloads = Table::new(&file_cols("settings_general.storage_info_col_last_access"), (3, false));
    let incompatible = Table::new(
        &[
            (Col::Name, t("settings_general.storage_info_col_name")),
            (Col::Kind, t("settings_general.storage_info_col_arch")),
            (Col::Size, t("settings_general.storage_info_col_size")),
        ],
        (2, false),
    );
    let explorer = Explorer::new(home_dir());

    let stack = Stack::builder()
        .transition_type(gtk4::StackTransitionType::Crossfade)
        .vhomogeneous(true)
        .build();
    stack.add_child(&large.root);
    stack.add_child(&downloads.root);
    let incompatible_page = GtkBox::builder().orientation(Orientation::Vertical).spacing(8).build();
    incompatible_page.append(&description(t("settings_general.storage_info_incompatible_desc")));
    incompatible_page.append(&incompatible.root);
    stack.add_child(&incompatible_page);
    stack.add_child(&explorer.scroll);
    vbox.append(&stack);
    let path_lbl = path_bar();
    vbox.append(&path_lbl);

    let current = Rc::new(Cell::new(0usize));
    let tables = [large.clone(), downloads.clone(), incompatible.clone()];
    let selected: Rc<dyn Fn() -> Option<Item>> = {
        let (cur, tables, ex) = (current.clone(), tables.clone(), explorer.clone());
        Rc::new(move || match cur.get() {
            3 => ex.selected.borrow().clone(),
            i => tables[i].selected(),
        })
    };
    let on_removed: Rc<dyn Fn(&Item)> = {
        let (tables, ex, changed) = (tables.clone(), explorer.clone(), on_changed.clone());
        Rc::new(move |it: &Item| {
            for tb in &tables {
                tb.remove_path(&it.path);
            }
            ex.remove_path(&it.path);
            changed();
        })
    };
    let (reveal_w, delete_w, update) = item_buttons(parent, selected.clone(), on_removed);
    let refresh_sel: Rc<dyn Fn()> = {
        let (pl, update, selected) = (path_lbl.clone(), update.clone(), selected.clone());
        Rc::new(move || {
            let item = selected();
            pl.set_label(&item.as_ref().map(|i| path_crumbs(&i.path)).unwrap_or_default());
            update(item.as_ref());
        })
    };
    for (i, tb) in tables.iter().enumerate() {
        let (cur, r) = (current.clone(), refresh_sel.clone());
        tb.connect_select(move |_| {
            if cur.get() == i {
                r();
            }
        });
    }
    {
        let (cur, r) = (current.clone(), refresh_sel.clone());
        *explorer.on_select.borrow_mut() = Some(Rc::new(move |_| {
            if cur.get() == 3 {
                r();
            }
        }));
    }
    let pages: Vec<gtk4::Widget> = vec![
        large.root.clone().upcast(),
        downloads.root.clone().upcast(),
        incompatible_page.clone().upcast(),
        explorer.scroll.clone().upcast(),
    ];
    for (i, b) in tabs.iter().enumerate() {
        let (cur, r, stack, tabs_c, page) = (current.clone(), refresh_sel.clone(), stack.clone(), tabs.clone(), pages[i].clone());
        b.connect_clicked(move |_| {
            cur.set(i);
            for (j, tb) in tabs_c.iter().enumerate() {
                if j == i {
                    tb.add_css_class("bat-seg-tab-active");
                } else {
                    tb.remove_css_class("bat-seg-tab-active");
                }
            }
            stack.set_visible_child(&page);
            r();
        });
    }
    vbox.append(&footer(&dlg, &[&reveal_w, &delete_w]));

    // Carga en paralelo: cada pestaña se llena cuando termina la suya.
    fn load(table: &Rc<Table>, f: fn() -> Vec<Item>) {
        let (tx, rx) = async_channel::bounded::<Vec<Item>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(f());
        });
        let tb = table.clone();
        glib::spawn_future_local(async move {
            if let Ok(items) = rx.recv().await {
                tb.set_items(items);
            }
        });
    }
    load(&large, || collect_large_files(&home_dir(), LARGE_FILE_BYTES));
    load(&downloads, || collect_dir_entries(&documents_dirs()[1], Removal::Trash));
    load(&incompatible, collect_incompatible);
    let (tx, rx) = async_channel::bounded::<u64>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(sum_sizes(&documents_dirs()));
    });
    glib::spawn_future_local(async move {
        if let Ok(total) = rx.recv().await {
            title.set_label(&titled(cat, Some(total)));
        }
    });
    present(&dlg, &vbox, parent);
}

fn show_mail(parent: &ApplicationWindow) {
    let cat = Category::Mail;
    let (dlg, vbox) = modal(parent, cat, 480);
    let title = Label::new(Some(&titled(cat, None)));
    vbox.append(&header(cat, &title, None));
    let body = GtkBox::builder().orientation(Orientation::Vertical).spacing(10).build();
    body.append(&description(t("settings_general.storage_calculating")));
    vbox.append(&body);
    vbox.append(&footer(&dlg, &[]));

    let (tx, rx) = async_channel::bounded::<Vec<MailClient>>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(collect_mail());
    });
    glib::spawn_future_local(async move {
        let Ok(clients) = rx.recv().await else { return };
        while let Some(c) = body.first_child() {
            body.remove(&c);
        }
        title.set_label(&titled(cat, Some(clients.iter().map(|c| c.size).sum())));
        if clients.is_empty() {
            body.append(&description(t("settings_general.storage_info_mail_none")));
            return;
        }
        let card = GtkBox::builder().orientation(Orientation::Vertical).build();
        for (i, c) in clients.iter().enumerate() {
            if i > 0 {
                card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            }
            let row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            row.append(
                &Label::builder()
                    .label(tf(
                        "settings_general.storage_info_uses_fmt",
                        &[("app", c.name), ("size", &format_bytes_human(c.size))],
                    ))
                    .css_classes(["wifi-row-title"])
                    .wrap(true)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            if let Some(id) = c.desktop_id.clone() {
                let (w, b) = button::pill(&tf("settings_general.storage_info_open_app_fmt", &[("app", c.name)]), surface::Pill::Soft);
                b.connect_clicked(move |_| launch_desktop(&id));
                row.append(&w);
            }
            card.append(&row);
        }
        body.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
    });
    present(&dlg, &vbox, parent);
}

fn show_photos(parent: &ApplicationWindow) {
    let cat = Category::Photos;
    let (dlg, vbox) = modal(parent, cat, 480);
    let title = Label::new(Some(&titled(cat, None)));
    vbox.append(&header(cat, &title, None));
    let text = description(t("settings_general.storage_calculating"));
    vbox.append(&text);
    let [pictures, _] = photos_dirs();
    let (open_w, open_b) = button::pill(t("settings_general.storage_info_open_pictures"), surface::Pill::Soft);
    open_b.connect_clicked(move |_| open_folder(&pictures));
    vbox.append(&footer(&dlg, &[&open_w]));

    let (tx, rx) = async_channel::bounded::<(u64, u64, u64)>(1);
    std::thread::spawn(move || {
        let [p, v] = photos_dirs();
        let _ = tx.send_blocking((tree_size(&p), tree_size(&v), photo_library_size()));
    });
    glib::spawn_future_local(async move {
        let Ok((p, v, lib)) = rx.recv().await else { return };
        title.set_label(&titled(cat, Some(p + v + lib)));
        let mut msg = tf(
            "settings_general.storage_info_photos_fmt",
            &[("pictures", &format_bytes_human(p)), ("videos", &format_bytes_human(v))],
        );
        if lib > 0 {
            msg.push(' ');
            msg.push_str(&tf("settings_general.storage_info_photos_library_fmt", &[("size", &format_bytes_human(lib))]));
        }
        text.set_label(&msg);
    });
    present(&dlg, &vbox, parent);
}

/// Nube: solo la interfaz hasta que exista el servicio (ADR 0017).
fn show_cloud(parent: &ApplicationWindow) {
    let cat = Category::Cloud;
    let (dlg, vbox) = modal(parent, cat, 480);
    let title = Label::new(Some(cat.title()));
    vbox.append(&header(cat, &title, None));
    vbox.append(&description(t("settings_general.storage_info_cloud_desc")));
    let row = GtkBox::builder().orientation(Orientation::Horizontal).spacing(10).build();
    let (w, b) = button::pill(t("settings_general.storage_info_cloud_enable"), surface::Pill::Soft);
    b.set_sensitive(false);
    w.set_sensitive(false);
    row.append(&w);
    let badge = make_pending_badge();
    badge.set_valign(Align::Center);
    row.append(&badge);
    vbox.append(&row);
    vbox.append(&footer(&dlg, &[]));
    present(&dlg, &vbox, parent);
}

fn show_system(parent: &ApplicationWindow) {
    let cat = Category::System;
    let (dlg, vbox) = modal(parent, cat, 520);
    let title = Label::new(Some(&titled(cat, None)));
    vbox.append(&header(cat, &title, None));
    let sub = description("");
    vbox.append(&sub);
    let card = GtkBox::builder().orientation(Orientation::Vertical).build();
    card.append(
        &Label::builder()
            .label(t("settings_general.storage_calculating"))
            .css_classes(["card-section-sub", "wifi-pref-row"])
            .xalign(0.0)
            .build(),
    );
    vbox.append(&surface::section_card(&card, WIFI_CARD_SQUIRCLE_RADIUS));
    vbox.append(&footer(&dlg, &[]));

    let (tx, rx) = async_channel::bounded::<SystemComponents>(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(collect_system());
    });
    glib::spawn_future_local(async move {
        let Ok(info) = rx.recv().await else { return };
        title.set_label(&info.pretty_name);
        sub.set_label(&tf("settings_general.storage_info_sys_version_fmt", &[("kernel", &info.kernel)]));
        while let Some(c) = card.first_child() {
            card.remove(&c);
        }
        for (i, (name, size)) in info.components.iter().enumerate() {
            if i > 0 {
                card.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
            }
            let row = GtkBox::builder()
                .orientation(Orientation::Horizontal)
                .spacing(12)
                .css_classes(["wifi-pref-row"])
                .build();
            row.append(
                &Label::builder()
                    .label(name)
                    .css_classes(["wifi-row-title"])
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
            );
            row.append(
                &Label::builder()
                    .label(format_bytes_human(*size))
                    .css_classes(["card-section-sub"])
                    .build(),
            );
            card.append(&row);
        }
    });
    present(&dlg, &vbox, parent);
}

// ============================================================================
// Desinstalar apps con sus dependencias exclusivas
// ============================================================================

/// Qué es cada fila del plan de desinstalación.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PlanKind {
    /// La app (siempre se elimina).
    Main,
    /// Dependencia que solo usaba la app, según el gestor de paquetes.
    Dependency,
    /// Runtime o extensión de Flatpak que ninguna otra app usa (`runtime/…` y su instalación).
    Runtime { reference: String, user: bool },
    /// Datos de la app en la carpeta personal (`~/.var/app/<id>`).
    Data(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlanEntry {
    pub name: String,
    pub size: u64,
    pub kind: PlanKind,
    /// Marcada de inicio (los datos personales no).
    pub default_on: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RemovalPlan {
    pub entries: Vec<PlanEntry>,
    /// Motivo por el que no se puede desinstalar desde aquí.
    pub blocked: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PackageManager {
    Dnf,
    Apt,
    Pacman,
}

fn find_in_path(cmd: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path).map(|d| d.join(cmd)).find(|c| c.is_file())
    })
}

fn package_manager() -> Option<(PackageManager, PathBuf)> {
    [("dnf", PackageManager::Dnf), ("apt-get", PackageManager::Apt), ("pacman", PackageManager::Pacman)]
        .into_iter()
        .find_map(|(cmd, pm)| find_in_path(cmd).map(|p| (pm, p)))
}

/// Paquetes que nunca se quitan desde aquí: Malus DE y lo que sostiene el escritorio.
fn is_protected_package(name: &str) -> bool {
    name.starts_with("malus-de")
        || matches!(
            name,
            "dnf" | "dnf5" | "rpm" | "apt" | "dpkg" | "pacman" | "systemd" | "glibc" | "libc6"
                | "bash" | "coreutils" | "sudo" | "polkit" | "gtk4" | "flatpak"
        )
        || name.starts_with("kernel")
        || name.starts_with("linux-image")
}

/// Lo que dnf quitaría, por secciones: (app, dependencias sin uso, paquetes que dependen de ella).
pub(crate) fn parse_dnf_removal(raw: &str) -> (Vec<(String, u64)>, Vec<(String, u64)>, Vec<String>) {
    #[derive(PartialEq)]
    enum Sec {
        None,
        Main,
        Unused,
        Dependent,
    }
    let (mut main, mut unused, mut dependent) = (Vec::new(), Vec::new(), Vec::new());
    let mut sec = Sec::None;
    for line in raw.lines() {
        if !line.starts_with(' ') {
            let header = line.trim().to_lowercase();
            sec = if header.starts_with("removing unused dependencies") {
                Sec::Unused
            } else if header.starts_with("removing dependent packages") {
                Sec::Dependent
            } else if header == "removing:" {
                Sec::Main
            } else {
                Sec::None
            };
            continue;
        }
        let tok: Vec<&str> = line.split_whitespace().collect();
        if sec == Sec::None || tok.len() < 5 {
            continue;
        }
        let size = parse_human_size(&tok[tok.len() - 2..].join(" ")).unwrap_or(0);
        let name = tok[0].to_string();
        match sec {
            Sec::Main => main.push((name, size)),
            Sec::Unused => unused.push((name, size)),
            Sec::Dependent => dependent.push(name),
            Sec::None => {}
        }
    }
    (main, unused, dependent)
}

/// Nombres de las líneas `Remv paquete [versión]` de una simulación de apt.
pub(crate) fn parse_apt_removal(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|l| l.strip_prefix("Remv "))
        .filter_map(|r| r.split_whitespace().next())
        .map(|n| n.split(':').next().unwrap_or(n).to_string())
        .collect()
}

fn run_capture(cmd: &Path, args: &[&str]) -> (bool, String) {
    match Command::new(cmd).args(args).env("LC_ALL", "C").output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            (out.status.success(), text)
        }
        Err(e) => (false, e.to_string()),
    }
}

/// Últimas líneas útiles de una salida, para explicar un error.
fn tail_text(raw: &str) -> String {
    let lines: Vec<&str> = raw.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join("\n")
}

fn dpkg_sizes(names: &[String]) -> HashMap<String, u64> {
    if names.is_empty() {
        return HashMap::new();
    }
    let mut args = vec!["-W", "-f=${Package}\t${Installed-Size}\n"];
    args.extend(names.iter().map(String::as_str));
    run_ok("dpkg-query", &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (n, s) = l.split_once('\t')?;
            Some((n.to_string(), s.trim().parse::<u64>().ok()? * 1024))
        })
        .collect()
}

/// Rechaza nombres de paquete vacíos, con `-` inicial o bytes de control para impedir
/// inyección de opciones en `dnf`/`apt`/`pacman` (ADR 0024, B7).
fn validate_package_names(names: &[String]) -> Result<(), String> {
    if names.is_empty() {
        return Err("lista de paquetes vacía".to_string());
    }
    for name in names {
        if name.is_empty()
            || name.starts_with('-')
            || name.bytes().any(|b| b <= 0x20 || b == 0x7f)
        {
            return Err(format!("nombre de paquete no válido: {name}"));
        }
    }
    Ok(())
}

/// Paquetes que se quitarían al eliminar exactamente `names` (sin dependencias extra).
fn simulate_exact(pm: PackageManager, bin: &Path, names: &[String]) -> Result<Vec<String>, String> {
    validate_package_names(names)?;
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    match pm {
        PackageManager::Dnf => {
            let mut args = vec![
                "remove",
                "--assumeno",
                "--setopt=clean_requirements_on_remove=False",
                "--",
            ];
            args.extend(&refs);
            let (_, out) = run_capture(bin, &args);
            let (main, unused, dependent) = parse_dnf_removal(&out);
            if main.is_empty() {
                return Err(tail_text(&out));
            }
            Ok(main.into_iter().chain(unused).map(|(n, _)| n).chain(dependent).collect())
        }
        PackageManager::Apt => {
            let mut args = vec!["-s", "remove", "--"];
            args.extend(&refs);
            let (ok, out) = run_capture(bin, &args);
            let removed = parse_apt_removal(&out);
            if !ok || removed.is_empty() {
                return Err(tail_text(&out));
            }
            Ok(removed)
        }
        PackageManager::Pacman => {
            let mut args = vec!["-Rp", "--print-format", "%n", "--"];
            args.extend(&refs);
            let (ok, out) = run_capture(bin, &args);
            if !ok {
                return Err(tail_text(&out));
            }
            Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
        }
    }
}

fn package_plan(pkg: &str) -> RemovalPlan {
    let blocked = |why: String| RemovalPlan { entries: Vec::new(), blocked: Some(why) };
    if pkg.is_empty() || pkg.starts_with('-') || pkg.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return blocked(format!("nombre de paquete no válido: {pkg}"));
    }
    let Some((pm, bin)) = package_manager() else {
        return blocked(t("settings_general.storage_info_uninstall_no_manager").to_string());
    };
    let (main, deps): ((String, u64), Vec<(String, u64)>) = match pm {
        PackageManager::Dnf => {
            let (_, out) = run_capture(&bin, &["remove", "--assumeno", "--", pkg]);
            let (main, unused, dependent) = parse_dnf_removal(&out);
            if !dependent.is_empty() {
                return blocked(tf(
                    "settings_general.storage_info_uninstall_dependents_fmt",
                    &[("packages", &dependent.join(", "))],
                ));
            }
            let Some(m) = main.into_iter().find(|(n, _)| n == pkg) else {
                return blocked(tail_text(&out));
            };
            (m, unused)
        }
        PackageManager::Apt => {
            // Sin autoremove: la app y lo que depende de ella; con autoremove, además lo huérfano.
            let (ok, plain) = run_capture(&bin, &["-s", "remove", pkg]);
            let direct = parse_apt_removal(&plain);
            if !ok || direct.is_empty() {
                return blocked(tail_text(&plain));
            }
            let dependents: Vec<String> = direct.iter().filter(|n| n.as_str() != pkg).cloned().collect();
            if !dependents.is_empty() {
                return blocked(tf(
                    "settings_general.storage_info_uninstall_dependents_fmt",
                    &[("packages", &dependents.join(", "))],
                ));
            }
            let (_, auto) = run_capture(&bin, &["-s", "remove", "--auto-remove", pkg]);
            let mut names: Vec<String> = parse_apt_removal(&auto);
            names.retain(|n| n != pkg);
            let mut all = names.clone();
            all.push(pkg.to_string());
            let sizes = dpkg_sizes(&all);
            let size_of = |n: &str| *sizes.get(n).unwrap_or(&0);
            (
                (pkg.to_string(), size_of(pkg)),
                names.into_iter().map(|n| { let s = size_of(&n); (n, s) }).collect(),
            )
        }
        PackageManager::Pacman => {
            let (ok, out) = run_capture(&bin, &["-Rsp", "--print-format", "%n", pkg]);
            if !ok {
                return blocked(tf(
                    "settings_general.storage_info_uninstall_dependents_fmt",
                    &[("packages", &tail_text(&out))],
                ));
            }
            let names: Vec<String> =
                out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let sizes = parse_pacman_sizes(&run_ok("pacman", &[&["-Qi"][..], &refs[..]].concat()).unwrap_or_default());
            let size_of = |n: &str| *sizes.get(n).unwrap_or(&0);
            (
                (pkg.to_string(), size_of(pkg)),
                names.iter().filter(|n| n.as_str() != pkg).map(|n| (n.clone(), size_of(n))).collect(),
            )
        }
    };
    if let Some((n, _)) = deps.iter().find(|(n, _)| is_protected_package(n)) {
        return blocked(tf("settings_general.storage_info_uninstall_protected_fmt", &[("package", n)]));
    }
    let mut entries = vec![PlanEntry { name: main.0, size: main.1, kind: PlanKind::Main, default_on: true }];
    entries.extend(deps.into_iter().map(|(name, size)| PlanEntry {
        name,
        size,
        kind: PlanKind::Dependency,
        default_on: true,
    }));
    RemovalPlan { entries, blocked: None }
}

/// Runtime de una app Flatpak: `org.gnome.Platform/x86_64/47` → (nombre, arquitectura, rama).
pub(crate) fn split_flatpak_ref(raw: &str) -> Option<(String, String, String)> {
    let raw = raw.trim().trim_start_matches("runtime/");
    let mut it = raw.split('/');
    let (n, a, b) = (it.next()?, it.next()?, it.next()?);
    (!n.is_empty() && !a.is_empty() && !b.is_empty()).then(|| (n.to_string(), a.to_string(), b.to_string()))
}

fn flatpak_plan(id: &str, user: bool, app_dir: &Path) -> RemovalPlan {
    let mut entries =
        vec![PlanEntry { name: id.to_string(), size: tree_size(app_dir), kind: PlanKind::Main, default_on: true }];
    let scope = if user { "--user" } else { "--system" };
    let runtime = run_ok("flatpak", &["info", scope, "--show-runtime", id]).and_then(|r| split_flatpak_ref(&r));
    if let Some((name, arch, branch)) = runtime {
        let runtime_ref = format!("{name}/{arch}/{branch}");
        // ¿Lo usa alguna otra app (de cualquier instalación)?
        let shared = run_ok("flatpak", &["list", "--app", "--columns=application,runtime"])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .any(|(app, rt)| app.trim() != id && rt.trim() == runtime_ref);
        if !shared {
            for (base, in_user) in [(data_home().join("flatpak/runtime"), true), (PathBuf::from("/var/lib/flatpak/runtime"), false)] {
                // El runtime y sus extensiones propias (`.Locale`, `.Debug`) de la misma rama.
                let Ok(rd) = fs::read_dir(&base) else { continue };
                let mut names: Vec<String> = rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n == &name || n.strip_prefix(&name).is_some_and(|r| r == ".Locale" || r == ".Debug"))
                    .collect();
                names.sort();
                for n in names {
                    let dir = base.join(&n).join(&arch).join(&branch);
                    if dir.is_dir() {
                        entries.push(PlanEntry {
                            name: format!("{n}//{branch}"),
                            size: tree_size(&dir),
                            kind: PlanKind::Runtime { reference: format!("runtime/{n}/{arch}/{branch}"), user: in_user },
                            default_on: true,
                        });
                    }
                }
            }
        }
    }
    let data = home_dir().join(".var/app").join(id);
    let data_size = tree_size(&data);
    if data_size > 0 {
        entries.push(PlanEntry {
            name: t("settings_general.storage_info_uninstall_app_data").to_string(),
            size: data_size,
            kind: PlanKind::Data(data),
            default_on: false,
        });
    }
    RemovalPlan { entries, blocked: None }
}

/// Qué se eliminaría con la app (se calcula en un hilo: llama a los gestores de paquetes).
pub(crate) fn removal_plan(item: &Item) -> RemovalPlan {
    match &item.removal {
        Removal::Package(pkg) => package_plan(pkg),
        Removal::Flatpak { id, user } => flatpak_plan(id, *user, &item.path),
        _ => RemovalPlan {
            entries: vec![PlanEntry { name: item.name.clone(), size: item.size, kind: PlanKind::Main, default_on: true }],
            blocked: None,
        },
    }
}

/// pkexec: 126 es «cancelado» y 127 «no autorizado».
fn pkexec_error(code: Option<i32>, output: &str) -> String {
    match code {
        Some(126) | Some(127) => t("settings_general.storage_info_uninstall_cancelled").to_string(),
        _ => tail_text(output),
    }
}

/// Elimina lo elegido. Antes vuelve a simular la desinstalación de los paquetes elegidos y
/// la rechaza si el gestor quitaría algo distinto de lo que se mostró.
fn execute_plan(item: &Item, selected: &[PlanEntry]) -> Result<(), String> {
    let result = execute_plan_inner(item, selected);
    if result.is_ok() {
        remove_user_launchers(item);
    }
    result
}

fn execute_plan_inner(item: &Item, selected: &[PlanEntry]) -> Result<(), String> {
    match &item.removal {
        Removal::Package(_) => {
            let names: Vec<String> = selected
                .iter()
                .filter(|e| matches!(e.kind, PlanKind::Main | PlanKind::Dependency))
                .map(|e| e.name.clone())
                .collect();
            if let Some(p) = names.iter().find(|n| is_protected_package(n)) {
                return Err(tf("settings_general.storage_info_uninstall_protected_fmt", &[("package", p)]));
            }
            let (pm, bin) = package_manager()
                .ok_or_else(|| t("settings_general.storage_info_uninstall_no_manager").to_string())?;
            let mut would: Vec<String> = simulate_exact(pm, &bin, &names)?;
            let mut wanted = names.clone();
            would.sort();
            would.dedup();
            wanted.sort();
            if would != wanted {
                let extra: Vec<String> = would.into_iter().filter(|n| !wanted.contains(n)).collect();
                return Err(tf(
                    "settings_general.storage_info_uninstall_mismatch_fmt",
                    &[("packages", &extra.join(", "))],
                ));
            }
            let bin_s = bin.to_string_lossy().into_owned();
            validate_package_names(&names)?;
            let mut args: Vec<&str> = vec![bin_s.as_str()];
            match pm {
                PackageManager::Dnf => args.extend([
                    "remove",
                    "-y",
                    "--setopt=clean_requirements_on_remove=False",
                    "--",
                ]),
                PackageManager::Apt => args.extend(["remove", "-y", "--"]),
                PackageManager::Pacman => args.extend(["-R", "--noconfirm", "--"]),
            }
            args.extend(names.iter().map(String::as_str));
            let out = Command::new("pkexec").args(&args).output().map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&out.stderr));
                Err(pkexec_error(out.status.code(), &text))
            }
        }
        Removal::Flatpak { id, user } => {
            let uninstall = |reference: &str, user: bool| -> Result<(), String> {
                if reference.is_empty() || reference.starts_with('-') {
                    return Err(format!("referencia Flatpak no válida: {reference}"));
                }
                let out = Command::new("flatpak")
                    .args(["uninstall", "-y", "--noninteractive"])
                    .arg(if user { "--user" } else { "--system" })
                    .arg("--")
                    .arg(reference)
                    .output()
                    .map_err(|e| e.to_string())?;
                if out.status.success() {
                    Ok(())
                } else {
                    Err(tail_text(&String::from_utf8_lossy(&out.stderr)))
                }
            };
            uninstall(id, *user)?;
            for e in selected {
                match &e.kind {
                    PlanKind::Runtime { reference, user } => uninstall(reference, *user)?,
                    PlanKind::Data(dir) if inside_home(dir) => remove_any(dir).map_err(|e| e.to_string())?,
                    _ => {}
                }
            }
            Ok(())
        }
        _ => perform_removal(item),
    }
}

fn plan_kind_label(kind: &PlanKind) -> &'static str {
    t(match kind {
        PlanKind::Main => "settings_general.storage_info_uninstall_kind_app",
        PlanKind::Dependency => "settings_general.storage_info_uninstall_kind_dep",
        PlanKind::Runtime { .. } => "settings_general.storage_info_uninstall_kind_runtime",
        PlanKind::Data(_) => "settings_general.storage_info_uninstall_kind_data",
    })
}

/// Confirmación de desinstalar una app: calcula y lista sus dependencias exclusivas (o su
/// runtime y datos de Flatpak), cada una con su casilla, y el total que se liberará.
fn show_uninstall_dialog(parent: &ApplicationWindow, item: Item, on_done: impl Fn(&Item) + 'static) {
    let title_txt = tf("settings_general.storage_info_delete_title_fmt", &[("name", &item.name)]);
    let dlg = gtk4::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .resizable(false)
        .decorated(false)
        .title(title_txt.as_str())
        .default_width(440)
        .build();
    crate::attach_modal_scrim(&dlg, parent);
    let vbox = GtkBox::builder()
        .orientation(Orientation::Vertical)
        .spacing(14)
        .margin_top(22)
        .margin_bottom(16)
        .margin_start(18)
        .margin_end(18)
        .css_classes(["mac-alert"])
        .build();
    let head = GtkBox::builder().orientation(Orientation::Horizontal).spacing(14).build();
    let icon = icon_image(&item.icon, 48);
    icon.set_valign(Align::Start);
    head.append(&icon);
    let texts = GtkBox::builder().orientation(Orientation::Vertical).spacing(6).hexpand(true).build();
    texts.append(
        &Label::builder().label(&title_txt).css_classes(["mac-alert-title"]).xalign(0.0).wrap(true).build(),
    );
    let body = Label::builder()
        .label(t("settings_general.storage_info_uninstall_calculating"))
        .css_classes(["mac-alert-body"])
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(44)
        .build();
    texts.append(&body);
    head.append(&texts);
    vbox.append(&head);

    // La lista desplaza por sí sola: el título y los botones quedan siempre a la vista.
    let list_box = GtkBox::builder().orientation(Orientation::Vertical).build();
    let list_scroll = ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(220)
        .child(&list_box)
        .build();
    let list_frame = GtkBox::builder().orientation(Orientation::Vertical).build();
    list_frame.append(&list_scroll);
    let list_card = surface::section_card(&list_frame, WIFI_CARD_SQUIRCLE_RADIUS);
    list_card.set_visible(false);
    vbox.append(&list_card);
    let error = Label::builder()
        .css_classes(["card-section-sub"])
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(50)
        .visible(false)
        .build();
    vbox.append(&error);

    let buttons = GtkBox::builder()
        .orientation(Orientation::Horizontal)
        .spacing(8)
        .homogeneous(true)
        .halign(Align::End)
        .build();
    let (cancel_w, cancel_b) = button::pill(t("common.cancel"), surface::Pill::Soft);
    let (ok_w, ok_b) = button::pill(t("settings_general.storage_info_delete_btn"), surface::Pill::Accent);
    ok_b.set_sensitive(false);
    ok_w.set_sensitive(false);
    cancel_w.set_width_request(88);
    ok_w.set_width_request(88);
    buttons.append(&cancel_w);
    buttons.append(&ok_w);
    vbox.append(&buttons);
    {
        let d = dlg.clone();
        cancel_b.connect_clicked(move |_| crate::close_attached_modal(&d));
    }

    // Filas del plan con su casilla; el total se recalcula al marcar o desmarcar.
    let checks: Rc<RefCell<Vec<(gtk4::CheckButton, PlanEntry)>>> = Rc::new(RefCell::new(Vec::new()));
    let update_total: Rc<dyn Fn()> = {
        let (checks, body) = (checks.clone(), body.clone());
        Rc::new(move || {
            let total: u64 = checks.borrow().iter().filter(|(c, _)| c.is_active()).map(|(_, e)| e.size).sum();
            body.set_label(&tf(
                "settings_general.storage_info_delete_body_fmt",
                &[("size", &format_bytes_human(total))],
            ));
        })
    };

    let (tx, rx) = async_channel::bounded::<RemovalPlan>(1);
    let it = item.clone();
    std::thread::spawn(move || {
        let _ = tx.send_blocking(removal_plan(&it));
    });
    {
        let (body, list_box, list_card, checks, ok_b, ok_w, update_total) = (
            body.clone(),
            list_box.clone(),
            list_card.clone(),
            checks.clone(),
            ok_b.clone(),
            ok_w.clone(),
            update_total.clone(),
        );
        glib::spawn_future_local(async move {
            let Ok(plan) = rx.recv().await else { return };
            if let Some(why) = plan.blocked {
                body.set_label(&tf("settings_general.storage_info_uninstall_blocked_fmt", &[("reason", &why)]));
                return;
            }
            let has_extras = plan.entries.iter().any(|e| e.kind != PlanKind::Main);
            for (i, entry) in plan.entries.into_iter().enumerate() {
                if i > 0 {
                    list_box.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
                }
                if i == 1 {
                    // Encabezado de lo opcional.
                    list_box.append(
                        &Label::builder()
                            .label(t("settings_general.storage_info_uninstall_extras"))
                            .css_classes(["card-section-sub", "wifi-pref-row"])
                            .xalign(0.0)
                            .build(),
                    );
                }
                let row = GtkBox::builder()
                    .orientation(Orientation::Horizontal)
                    .spacing(10)
                    .css_classes(["wifi-pref-row"])
                    .build();
                let check = gtk4::CheckButton::builder()
                    .css_classes(["storage-info-check"])
                    .active(entry.default_on)
                    .sensitive(entry.kind != PlanKind::Main)
                    .valign(Align::Center)
                    .build();
                row.append(&check);
                let col = GtkBox::builder().orientation(Orientation::Vertical).spacing(1).hexpand(true).build();
                col.append(
                    &Label::builder()
                        .label(&entry.name)
                        .css_classes(["wifi-row-title"])
                        .xalign(0.0)
                        .ellipsize(gtk4::pango::EllipsizeMode::Middle)
                        .max_width_chars(1)
                        .hexpand(true)
                        .build(),
                );
                col.append(
                    &Label::builder()
                        .label(plan_kind_label(&entry.kind))
                        .css_classes(["card-section-sub"])
                        .xalign(0.0)
                        .build(),
                );
                row.append(&col);
                row.append(
                    &Label::builder()
                        .label(format_bytes_human(entry.size))
                        .css_classes(["card-section-sub"])
                        .build(),
                );
                let u = update_total.clone();
                check.connect_toggled(move |_| u());
                list_box.append(&row);
                checks.borrow_mut().push((check, entry));
            }
            if !has_extras {
                list_box.append(&GtkBox::builder().css_classes(["wifi-hairline-sep"]).build());
                list_box.append(
                    &Label::builder()
                        .label(t("settings_general.storage_info_uninstall_no_extras"))
                        .css_classes(["card-section-sub", "wifi-pref-row"])
                        .xalign(0.0)
                        .wrap(true)
                        .build(),
                );
            }
            list_card.set_visible(true);
            update_total();
            ok_b.set_sensitive(true);
            ok_w.set_sensitive(true);
        });
    }

    let on_done = Rc::new(on_done);
    {
        let (dlg_c, body, error, checks, cancel_b) =
            (dlg.clone(), body.clone(), error.clone(), checks.clone(), cancel_b.clone());
        let ok_w_c = ok_w.clone();
        ok_b.connect_clicked(move |b| {
            let selected: Vec<PlanEntry> =
                checks.borrow().iter().filter(|(c, _)| c.is_active()).map(|(_, e)| e.clone()).collect();
            for (c, _) in checks.borrow().iter() {
                c.set_sensitive(false);
            }
            b.set_sensitive(false);
            ok_w_c.set_sensitive(false);
            cancel_b.set_sensitive(false);
            error.set_visible(false);
            body.set_label(t("settings_general.storage_info_uninstall_running"));
            let (tx, rx) = async_channel::bounded::<Result<(), String>>(1);
            let it = item.clone();
            std::thread::spawn(move || {
                let _ = tx.send_blocking(execute_plan(&it, &selected));
            });
            let (dlg, body, error, checks, cancel_b, b, ok_w, item, on_done) = (
                dlg_c.clone(),
                body.clone(),
                error.clone(),
                checks.clone(),
                cancel_b.clone(),
                b.clone(),
                ok_w_c.clone(),
                item.clone(),
                on_done.clone(),
            );
            glib::spawn_future_local(async move {
                match rx.recv().await.unwrap_or_else(|e| Err(e.to_string())) {
                    Ok(()) => {
                        crate::close_attached_modal(&dlg);
                        on_done(&item);
                    }
                    Err(msg) => {
                        error.set_label(&msg);
                        error.set_visible(true);
                        let total: u64 =
                            checks.borrow().iter().filter(|(c, _)| c.is_active()).map(|(_, e)| e.size).sum();
                        body.set_label(&tf(
                            "settings_general.storage_info_delete_body_fmt",
                            &[("size", &format_bytes_human(total))],
                        ));
                        for (c, e) in checks.borrow().iter() {
                            c.set_sensitive(e.kind != PlanKind::Main);
                        }
                        b.set_sensitive(true);
                        ok_w.set_sensitive(true);
                        cancel_b.set_sensitive(true);
                    }
                }
            });
        });
    }
    dlg.set_child(Some(&vbox));
    crate::present_attached_modal(&dlg, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus-storage-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn orphan_launchers_only_picks_copies_whose_program_is_gone() {
        let base = std::env::temp_dir().join(format!("malus-launchers-{}", std::process::id()));
        let apps = base.join("applications");
        let autostart = base.join("autostart");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&autostart).unwrap();
        let write = |dir: &Path, name: &str, exec: &str| {
            fs::write(dir.join(name), format!("[Desktop Entry]\nName=X\nExec={exec}\n")).unwrap();
        };
        write(&apps, "gone.desktop", "env FOO=1 malus-no-existe-este-programa %U");
        write(&autostart, "gone.desktop", "/ruta/que/no/existe --x");
        write(&apps, "alive.desktop", "sh -c true");
        // `sh` siempre existe: solo el id del Flatpak la marca como huérfana.
        write(&apps, "org.example.App.desktop", "sh org.example.App");
        write(&apps, "unrelated.desktop", "malus-no-existe-tampoco");
        let dirs = [apps.clone(), autostart.clone()];
        let ids: Vec<String> =
            ["gone.desktop", "alive.desktop", "org.example.App.desktop"].iter().map(|s| s.to_string()).collect();

        let mut found = orphan_launchers(&dirs, &ids, None);
        found.sort();
        assert_eq!(found, vec![apps.join("gone.desktop"), autostart.join("gone.desktop")]);

        let found = orphan_launchers(&dirs, &ids, Some("org.example.App"));
        assert!(found.contains(&apps.join("org.example.App.desktop")));
        assert!(!found.contains(&apps.join("alive.desktop")));
        let _ = fs::remove_dir_all(&base);
    }

    fn item(name: &str, size: u64, when: Option<i64>) -> Item {
        Item {
            name: name.to_string(),
            icon: ItemIcon::Named(String::new()),
            kind: String::new(),
            when,
            size,
            path: PathBuf::from(name),
            is_dir: false,
            desktop_ids: Vec::new(),
            removal: Removal::Delete,
        }
    }

    #[test]
    fn tree_size_sums_nested_files_without_following_links() {
        let dir = scratch("tree");
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/one"), vec![0u8; 100]).unwrap();
        fs::write(dir.join("a/b/two"), vec![0u8; 50]).unwrap();
        std::os::unix::fs::symlink("/usr", dir.join("link")).unwrap();
        assert_eq!(tree_size(&dir), 150);
        assert_eq!(tree_size(&dir.join("a/one")), 100);
        assert_eq!(tree_size(&dir.join("missing")), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn large_files_skip_hidden_and_cache_dirs() {
        let dir = scratch("large");
        fs::create_dir_all(dir.join("Videos")).unwrap();
        fs::create_dir_all(dir.join(".cache")).unwrap();
        fs::create_dir_all(dir.join("proj/target")).unwrap();
        fs::write(dir.join("proj/target/CACHEDIR.TAG"), "Signature").unwrap();
        fs::write(dir.join("Videos/big.mkv"), vec![0u8; 2000]).unwrap();
        fs::write(dir.join("Videos/small.txt"), vec![0u8; 10]).unwrap();
        fs::write(dir.join(".cache/big"), vec![0u8; 3000]).unwrap();
        fs::write(dir.join("proj/target/big.rlib"), vec![0u8; 3000]).unwrap();
        let found = collect_large_files(&dir, 1000);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "big.mkv");
        assert_eq!(found[0].removal, Removal::Trash);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn project_builds_are_found_and_not_descended() {
        let dir = scratch("builds");
        fs::create_dir_all(dir.join("Proyectos/app/target/debug")).unwrap();
        fs::write(dir.join("Proyectos/app/target/CACHEDIR.TAG"), "Signature").unwrap();
        fs::create_dir_all(dir.join("Proyectos/web/node_modules/x/node_modules")).unwrap();
        fs::create_dir_all(dir.join("Proyectos/other/target")).unwrap(); // sin CACHEDIR.TAG
        fs::create_dir_all(dir.join(".hidden/node_modules")).unwrap();
        let found = scan_project_builds(&dir);
        assert_eq!(
            found,
            vec![
                (dir.join("Proyectos/app/target"), true),
                (dir.join("Proyectos/web/node_modules"), false),
            ]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dir_entries_are_sorted_by_size_and_skip_hidden() {
        let dir = scratch("entries");
        fs::write(dir.join("a"), vec![0u8; 10]).unwrap();
        fs::write(dir.join("b"), vec![0u8; 30]).unwrap();
        fs::write(dir.join(".c"), vec![0u8; 90]).unwrap();
        fs::create_dir_all(dir.join("d")).unwrap();
        fs::write(dir.join("d/x"), vec![0u8; 20]).unwrap();
        let names: Vec<String> = collect_dir_entries(&dir, Removal::Trash).into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["b", "d", "a"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn removal_refuses_paths_outside_home() {
        let mut it = item("/etc/hostname", 1, None);
        it.path = PathBuf::from("/etc/hostname");
        assert!(perform_removal(&it).is_err());
        it.path = home_dir();
        assert!(perform_removal(&it).is_err());
        it.removal = Removal::Never("settings_general.storage_info_never_malus");
        assert!(perform_removal(&it).is_err());
    }

    #[test]
    fn read_only_trees_are_removed() {
        let dir = scratch("readonly");
        fs::create_dir_all(dir.join("mod/pkg")).unwrap();
        fs::write(dir.join("mod/pkg/file.go"), "package x").unwrap();
        for d in [dir.join("mod/pkg"), dir.join("mod")] {
            fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        }
        remove_any(&dir.join("mod")).unwrap();
        assert!(!dir.join("mod").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trashinfo_and_sizes_are_parsed() {
        let (p, d) = parse_trashinfo("[Trash Info]\nPath=/home/u/Mi%20archivo.txt\nDeletionDate=2026-12-01T10:20:30\n");
        assert_eq!(p.as_deref(), Some("/home/u/Mi%20archivo.txt"));
        assert_eq!(d.as_deref(), Some("2026-12-01T10:20:30"));
        assert_eq!(parse_human_size("1.50 KiB"), Some(1536));
        assert_eq!(parse_human_size("2 MiB"), Some(2 * 1024 * 1024));
        assert_eq!(parse_human_size("3 parsecs"), None);
        let sizes = parse_pacman_sizes(
            "Name            : firefox\nVersion         : 1\nInstalled Size  : 240.00 MiB\n\nName            : git\nInstalled Size  : 30.5 MiB\n",
        );
        assert_eq!(sizes.get("firefox"), Some(&(240 * 1024 * 1024)));
        assert_eq!(sizes.get("git"), Some(&((30.5 * 1024.0 * 1024.0) as u64)));
    }

    #[test]
    fn sorting_by_size_and_date_puts_unknown_last_when_descending() {
        let items = vec![item("b", 10, Some(5)), item("a", 30, None), item("C", 20, Some(9))];
        let cols = [Col::Name, Col::When, Col::Size];
        assert_eq!(sorted_order(&items, 0, &cols, true), [1, 0, 2]);
        assert_eq!(sorted_order(&items, 2, &cols, false), [1, 2, 0]);
        assert_eq!(sorted_order(&items, 1, &cols, false), [2, 0, 1]);
    }

    #[test]
    fn elf_machine_reads_the_header() {
        let dir = scratch("elf");
        let mut head = vec![0u8; 20];
        head[..4].copy_from_slice(b"\x7fELF");
        head[18] = 0xb7;
        fs::write(dir.join("arm"), &head).unwrap();
        fs::write(dir.join("text"), "#!/bin/sh\necho hola\n").unwrap();
        assert_eq!(elf_machine(&dir.join("arm")), Some(0xb7));
        assert_eq!(elf_machine(&dir.join("text")), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn crumbs_start_at_home() {
        let p = home_dir().join("Descargas/x.zip");
        let crumbs = path_crumbs(&p);
        assert!(crumbs.ends_with("Descargas  ›  x.zip"), "{crumbs}");
        assert!(path_crumbs(Path::new("/usr/bin/ls")).starts_with("/  ›  usr"));
    }

    #[test]
    fn dnf_removal_sections_are_parsed() {
        let out = "Package Arch   Version   Repository      Size\nRemoving:\n code   x86_64 0:1.151.0-1 code       953.6 MiB\nRemoving unused dependencies:\n socat  x86_64 0:1.8.1.3-1.fc45 updates      1.4 MiB\nRemoving dependent packages:\n foo  x86_64 0:1-1 fedora  10.0 KiB\n\nTransaction Summary:\n Removing:           3 packages\n";
        let (main, unused, dependent) = parse_dnf_removal(out);
        assert_eq!(main, vec![("code".to_string(), (953.6 * 1024.0 * 1024.0) as u64)]);
        assert_eq!(unused, vec![("socat".to_string(), (1.4 * 1024.0 * 1024.0) as u64)]);
        assert_eq!(dependent, vec!["foo".to_string()]);
    }

    #[test]
    fn apt_simulation_and_flatpak_refs_are_parsed() {
        let out = "Reading package lists...\nRemv vlc [3.0.20-1]\nRemv libvlc5:amd64 [3.0.20-1] [vlc ]\nInst x\n";
        assert_eq!(parse_apt_removal(out), ["vlc", "libvlc5"]);
        assert_eq!(
            split_flatpak_ref("org.gnome.Platform/x86_64/47\n"),
            Some(("org.gnome.Platform".into(), "x86_64".into(), "47".into()))
        );
        assert_eq!(split_flatpak_ref("runtime/org.kde.Platform/aarch64/6.8").map(|r| r.2), Some("6.8".into()));
        assert_eq!(split_flatpak_ref("garbage"), None);
    }

    #[test]
    fn core_packages_are_protected() {
        for p in ["malus-de-session", "systemd", "kernel-core", "dnf5", "glibc"] {
            assert!(is_protected_package(p), "{p}");
        }
        assert!(!is_protected_package("code"));
    }
}



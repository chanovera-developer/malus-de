//! Limpieza automática del almacenamiento (Ajustes > General > Almacenamiento).
//!
//! Malus DE no tiene el `gsd-housekeeping` de GNOME, así que nadie vaciaba el basurero ni
//! borraba las miniaturas viejas. La barra superior llama a [`run`] al arrancar y cada pocas
//! horas; Ajustes también lo llama al activar una opción para que se note al momento.
//!
//! - **Vaciar basurero automáticamente:** borra lo que lleva más de 30 días en el basurero del
//!   usuario (`~/.local/share/Trash`). La fecha de borrado es la del archivo `.trashinfo`, que
//!   se escribe al mandar el elemento al basurero.
//! - **Optimizar el almacenamiento:** borra las miniaturas que no se han abierto en 90 días y,
//!   una vez por semana, los runtimes de Flatpak del usuario que ya no usa ninguna app. El tope
//!   del registro del sistema lo pone Ajustes (necesita root) con [`JOURNALD_DROPIN`].

use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Antigüedad a partir de la cual se vacía un elemento del basurero.
pub const TRASH_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// Miniaturas que no se han abierto en este tiempo.
pub const THUMBNAIL_MAX_AGE: Duration = Duration::from_secs(90 * 24 * 3600);
/// Cada cuánto se buscan runtimes de Flatpak sin uso.
const FLATPAK_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);
/// Cada cuánto repite la barra la limpieza.
pub const RUN_INTERVAL: Duration = Duration::from_secs(6 * 3600);

/// Configuración de journald que escribe Ajustes al activar «Optimizar el almacenamiento».
pub const JOURNALD_DROPIN: &str = "/etc/systemd/journald.conf.d/50-malus-storage.conf";
/// Tope del registro del sistema con «Optimizar el almacenamiento».
pub const JOURNAL_MAX_USE: &str = "500M";

/// Las dos opciones de `general-settings.toml` que importan aquí (el resto se ignora).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct StoragePrefs {
    pub auto_empty_trash_30d: bool,
    pub optimize_storage: bool,
}

impl StoragePrefs {
    pub fn load() -> Self {
        let Some(home) = std::env::var_os("HOME") else {
            return Self::default();
        };
        let path = PathBuf::from(home).join(".config/malus-de/general-settings.toml");
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default()
    }
}

/// Lo que liberó una pasada de limpieza.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Freed {
    pub items: u64,
    pub bytes: u64,
}

impl std::ops::AddAssign for Freed {
    fn add_assign(&mut self, other: Self) {
        self.items += other.items;
        self.bytes += other.bytes;
    }
}

fn xdg_dir(var: &str, fallback: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
}

/// Basurero del usuario (`$XDG_DATA_HOME/Trash`).
pub fn trash_dir() -> Option<PathBuf> {
    xdg_dir("XDG_DATA_HOME", ".local/share").map(|d| d.join("Trash"))
}

/// Miniaturas del usuario (`$XDG_CACHE_HOME/thumbnails`).
pub fn thumbnails_dir() -> Option<PathBuf> {
    xdg_dir("XDG_CACHE_HOME", ".cache").map(|d| d.join("thumbnails"))
}

/// Estado propio de Malus (`$XDG_STATE_HOME/malus-de`).
pub fn state_dir() -> Option<PathBuf> {
    xdg_dir("XDG_STATE_HOME", ".local/state").map(|d| d.join("malus-de"))
}

/// Tamaño en disco de un archivo o carpeta (sin seguir enlaces).
fn tree_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.flatten().map(|e| tree_size(&e.path())).sum())
        .unwrap_or(0)
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn older_than(time: SystemTime, now: SystemTime, max_age: Duration) -> bool {
    now.duration_since(time).is_ok_and(|age| age >= max_age)
}

/// Borra del basurero `trash` lo que lleva al menos `max_age` en él.
pub fn purge_trash(trash: &Path, max_age: Duration, now: SystemTime) -> Freed {
    let mut freed = Freed::default();
    let Ok(entries) = std::fs::read_dir(trash.join("info")) else {
        return freed;
    };
    for entry in entries.flatten() {
        let info = entry.path();
        if info.extension().and_then(|e| e.to_str()) != Some("trashinfo") {
            continue;
        }
        let Some(deleted_at) = entry.metadata().ok().and_then(|m| m.modified().ok()) else {
            continue;
        };
        if !older_than(deleted_at, now, max_age) {
            continue;
        }
        let Some(name) = info.file_stem() else { continue };
        let file = trash.join("files").join(name);
        let size = tree_size(&file);
        if remove_tree(&file).is_ok() && std::fs::remove_file(&info).is_ok() {
            freed.items += 1;
            freed.bytes += size;
        }
    }
    freed
}

/// Borra las miniaturas de `dir` (y sus subcarpetas) que no se han abierto en `max_age`.
pub fn purge_thumbnails(dir: &Path, max_age: Duration, now: SystemTime) -> Freed {
    let mut freed = Freed::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return freed;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if meta.is_dir() {
            freed += purge_thumbnails(&path, max_age, now);
            continue;
        }
        // La última vez que se usó: el acceso más reciente o, si es posterior, la creación.
        let last_used = match (meta.accessed(), meta.modified()) {
            (Ok(a), Ok(m)) => a.max(m),
            (Ok(t), _) | (_, Ok(t)) => t,
            _ => continue,
        };
        if older_than(last_used, now, max_age) && std::fs::remove_file(&path).is_ok() {
            freed.items += 1;
            freed.bytes += meta.len();
        }
    }
    freed
}

/// Quita los runtimes de Flatpak del usuario que ya no usa ninguna app, como mucho una vez
/// por semana. Los de todo el sistema no: pedirían la contraseña sin que nadie lo espere.
fn purge_unused_flatpaks(now: SystemTime) {
    let Some(stamp) = state_dir().map(|d| d.join("housekeeping-flatpak")) else {
        return;
    };
    let last = std::fs::metadata(&stamp).and_then(|m| m.modified()).ok();
    if last.is_some_and(|t| !older_than(t, now, FLATPAK_INTERVAL)) {
        return;
    }
    let ran = std::process::Command::new("flatpak")
        .args(["uninstall", "--user", "--unused", "--noninteractive", "-y"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match ran {
        Ok(_) => {
            if let Some(parent) = stamp.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&stamp, b"");
        }
        // Sin Flatpak instalado no hay nada que hacer.
        Err(_) => {}
    }
}

/// Una pasada de limpieza según las preferencias guardadas.
pub fn run() {
    let prefs = StoragePrefs::load();
    let now = SystemTime::now();
    if prefs.auto_empty_trash_30d {
        if let Some(trash) = trash_dir() {
            let freed = purge_trash(&trash, TRASH_MAX_AGE, now);
            if freed.items > 0 {
                tracing::info!(
                    "🗑️ Basurero: {} elementos de más de 30 días borrados ({} bytes)",
                    freed.items,
                    freed.bytes
                );
            }
        }
    }
    if prefs.optimize_storage {
        if let Some(dir) = thumbnails_dir() {
            let freed = purge_thumbnails(&dir, THUMBNAIL_MAX_AGE, now);
            if freed.items > 0 {
                tracing::info!(
                    "🧹 Miniaturas: {} sin abrir en 90 días borradas ({} bytes)",
                    freed.items,
                    freed.bytes
                );
            }
        }
        purge_unused_flatpaks(now);
    }
}

/// Lanza la limpieza en un hilo: una pasada a los `first_delay` y luego cada [`RUN_INTERVAL`].
pub fn start_background(first_delay: Duration) {
    let _ = std::thread::Builder::new()
        .name("malus-housekeeping".into())
        .spawn(move || {
            std::thread::sleep(first_delay);
            loop {
                run();
                std::thread::sleep(RUN_INTERVAL);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus-housekeeping-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_age(path: &Path, age: Duration, now: SystemTime) {
        let when = now - age;
        let file = File::options().write(true).open(path).unwrap();
        file.set_times(fs::FileTimes::new().set_accessed(when).set_modified(when)).unwrap();
    }

    #[test]
    fn purges_only_trash_items_older_than_the_limit() {
        let trash = temp_dir("trash");
        fs::create_dir_all(trash.join("info")).unwrap();
        fs::create_dir_all(trash.join("files/old-folder")).unwrap();
        fs::write(trash.join("files/old-folder/a.txt"), b"12345").unwrap();
        fs::write(trash.join("files/new.txt"), b"xy").unwrap();
        let now = SystemTime::now();
        for (name, days) in [("old-folder", 31), ("new.txt", 3)] {
            let info = trash.join("info").join(format!("{name}.trashinfo"));
            fs::write(&info, b"[Trash Info]\n").unwrap();
            set_age(&info, Duration::from_secs(days * 24 * 3600), now);
        }

        let freed = purge_trash(&trash, TRASH_MAX_AGE, now);

        assert_eq!(freed, Freed { items: 1, bytes: 5 });
        assert!(!trash.join("files/old-folder").exists());
        assert!(!trash.join("info/old-folder.trashinfo").exists());
        assert!(trash.join("files/new.txt").exists());
        assert!(trash.join("info/new.txt.trashinfo").exists());
        let _ = fs::remove_dir_all(trash);
    }

    #[test]
    fn purges_thumbnails_not_used_for_the_limit_in_every_size() {
        let dir = temp_dir("thumbs");
        fs::create_dir_all(dir.join("normal")).unwrap();
        fs::create_dir_all(dir.join("fail/gnome-thumbnail-factory")).unwrap();
        let now = SystemTime::now();
        for (rel, days) in [("normal/old.png", 120), ("normal/recent.png", 10), ("fail/gnome-thumbnail-factory/old.png", 100)] {
            let path = dir.join(rel);
            fs::write(&path, b"png").unwrap();
            set_age(&path, Duration::from_secs(days * 24 * 3600), now);
        }

        let freed = purge_thumbnails(&dir, THUMBNAIL_MAX_AGE, now);

        assert_eq!(freed.items, 2);
        assert!(dir.join("normal/recent.png").exists());
        assert!(!dir.join("normal/old.png").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_only_the_storage_options_from_the_general_settings() {
        let prefs: StoragePrefs =
            toml::from_str("auto_empty_trash_30d = true\nclock_24h = false\n").unwrap();
        assert!(prefs.auto_empty_trash_30d);
        assert!(!prefs.optimize_storage);
    }
}

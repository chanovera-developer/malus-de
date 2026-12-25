//! Dónde está instalado Malus DE.
//!
//! El instalador usa `/usr/local`, pero un paquete puede ir en `/usr` o en `/nix/store/…`. El
//! prefijo se deduce del propio ejecutable: `<prefijo>/bin/malus-de-…` con sus datos en
//! `<prefijo>/share/malus-de`. Si no se cumple (al ejecutar desde `target/`), es `/usr/local`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Prefijo del instalador (`scripts/install-session.sh`).
const DEFAULT_PREFIX: &str = "/usr/local";

/// Carpeta de datos a usar en lugar de `<prefijo>/share/malus-de`. Ha de ser absoluta.
pub const DATA_DIR_ENV: &str = "MALUS_DE_DATA_DIR";

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

fn prefix_from(exe_dir: Option<&Path>) -> PathBuf {
    exe_dir
        .filter(|dir| dir.file_name().is_some_and(|name| name == "bin"))
        .and_then(Path::parent)
        .filter(|prefix| prefix.join("share/malus-de").is_dir())
        .map_or_else(|| PathBuf::from(DEFAULT_PREFIX), Path::to_path_buf)
}

fn data_dir_from(env: Option<OsString>, prefix: &Path) -> PathBuf {
    env.map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| prefix.join("share/malus-de"))
}

fn binary_from(name: &str, exe_dir: Option<&Path>, bin_dir: &Path) -> PathBuf {
    exe_dir
        .into_iter()
        .chain([bin_dir])
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Prefijo de instalación: `/usr/local`, `/usr`, `/nix/store/…-malus-de`.
pub fn prefix() -> &'static Path {
    static PREFIX: OnceLock<PathBuf> = OnceLock::new();
    PREFIX.get_or_init(|| prefix_from(exe_dir().as_deref()))
}

/// Carpeta de los binarios instalados.
pub fn bin_dir() -> PathBuf {
    prefix().join("bin")
}

/// Carpeta de datos instalados: `icons`, `cursors`, `themes`, `wallpapers`, `dock`.
pub fn data_dir() -> &'static Path {
    static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
    DATA_DIR.get_or_init(|| data_dir_from(std::env::var_os(DATA_DIR_ENV), prefix()))
}

/// Programa de Malus: junto al ejecutable actual (desarrollo desde `target/`), entre los
/// instalados o, si no aparece, su nombre a secas para buscarlo en el `PATH`.
pub fn binary(name: &str) -> PathBuf {
    binary_from(name, exe_dir().as_deref(), &bin_dir())
}

fn other_data_dirs_from(xdg_data_dirs: Option<OsString>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in xdg_data_dirs.iter().flat_map(std::env::split_paths) {
        let usual = [Path::new("/usr/share"), Path::new("/usr/local/share")].contains(&dir.as_path());
        if dir.is_absolute() && !usual && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// Carpetas de datos del sistema (`XDG_DATA_DIRS`) aparte de `/usr/share` y `/usr/local/share`.
/// En NixOS son las únicas que hay.
pub fn other_data_dirs() -> Vec<PathBuf> {
    other_data_dirs_from(std::env::var_os("XDG_DATA_DIRS"))
}

/// Archivo de datos del sistema, p. ej. `sounds/freedesktop/stereo/bell.oga`: el de `/usr/share`
/// o, si no está, el de las demás carpetas de `XDG_DATA_DIRS`.
pub fn system_data_file(relative: &str) -> Option<PathBuf> {
    std::iter::once(PathBuf::from("/usr/share"))
        .chain(other_data_dirs())
        .map(|dir| dir.join(relative))
        .find(|path| path.is_file())
}

/// El sistema es NixOS: los programas están en `/nix/store` y `/usr` está casi vacío.
pub fn is_nixos() -> bool {
    static NIXOS: OnceLock<bool> = OnceLock::new();
    *NIXOS.get_or_init(|| Path::new("/etc/NIXOS").exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("malus-paths-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn prefix_follows_the_executable_only_when_installed() {
        let tmp = TempDir::new("prefix");
        let bin = tmp.0.join("bin");
        // Sin datos al lado no es una instalación.
        assert_eq!(prefix_from(Some(&bin)), Path::new("/usr/local"));
        std::fs::create_dir_all(tmp.0.join("share/malus-de")).unwrap();
        assert_eq!(prefix_from(Some(&bin)), tmp.0);
        assert_eq!(prefix_from(Some(&tmp.0.join("release"))), Path::new("/usr/local"));
        assert_eq!(prefix_from(None), Path::new("/usr/local"));
    }

    #[test]
    fn data_dir_defaults_to_the_installer_and_ignores_relative_overrides() {
        let default = Path::new("/usr/local/share/malus-de");
        let prefix = Path::new(DEFAULT_PREFIX);
        assert_eq!(data_dir_from(None, prefix), default);
        assert_eq!(data_dir_from(Some("".into()), prefix), default);
        assert_eq!(data_dir_from(Some("datos".into()), prefix), default);
        assert_eq!(data_dir_from(Some("/opt/malus".into()), prefix), Path::new("/opt/malus"));
    }

    #[test]
    fn other_data_dirs_skip_the_usual_relative_and_repeated_ones() {
        let xdg = "/run/current-system/sw/share:/usr/share:datos::/usr/local/share:/run/current-system/sw/share:/x";
        assert_eq!(
            other_data_dirs_from(Some(xdg.into())),
            [Path::new("/run/current-system/sw/share"), Path::new("/x")]
        );
        assert!(other_data_dirs_from(None).is_empty());
    }

    #[test]
    fn binary_prefers_the_sibling_then_the_installed_one() {
        let tmp = TempDir::new("binary");
        let (target, bin) = (tmp.0.join("release"), tmp.0.join("bin"));
        for dir in [&target, &bin] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let find = || binary_from("malus-de-x", Some(&target), &bin);
        assert_eq!(find(), Path::new("malus-de-x"));
        std::fs::write(bin.join("malus-de-x"), "").unwrap();
        assert_eq!(find(), bin.join("malus-de-x"));
        std::fs::write(target.join("malus-de-x"), "").unwrap();
        assert_eq!(find(), target.join("malus-de-x"));
    }
}

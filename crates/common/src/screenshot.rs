//! Ajustes de la herramienta de captura, que recuerda de una vez a otra: los comparten la interfaz del
//! compositor, que los cambia, y `malus-de-screenshot`, que guarda las capturas.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Adónde va una captura.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenshotDestination {
    Desktop,
    Documents,
    /// Carpeta de capturas, dentro de Imágenes (o de Videos, si es una grabación).
    Screenshots,
    Clipboard,
    Mail,
    Preview,
    /// La carpeta de `ScreenshotConfig::folder`.
    Folder,
}

impl ScreenshotDestination {
    /// Nombre con el que se guarda y se pasa a `malus-de-screenshot`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Documents => "documents",
            Self::Screenshots => "screenshots",
            Self::Clipboard => "clipboard",
            Self::Mail => "mail",
            Self::Preview => "preview",
            Self::Folder => "folder",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Desktop,
            Self::Documents,
            Self::Screenshots,
            Self::Clipboard,
            Self::Mail,
            Self::Preview,
            Self::Folder,
        ]
        .into_iter()
        .find(|d| d.as_str() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenshotConfig {
    /// Sin elegir, la barra propone el Escritorio y los atajos directos usan la carpeta de capturas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<ScreenshotDestination>,
    /// La última carpeta elegida con «Otra ubicación…».
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    pub timer_seconds: u32,
    pub floating_thumbnail: bool,
    pub remember_selection: bool,
    pub show_pointer: bool,
    pub record_microphone: bool,
    pub lossless_video: bool,
    /// Último modo, con el nombre que le da la interfaz.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Última selección: `x`, `y`, ancho y alto, en la pantalla en la que se hizo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<[f64; 4]>,
    /// Esquina superior izquierda de la barra, si se ha movido.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolbar: Option<[f64; 2]>,
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            destination: None,
            folder: None,
            timer_seconds: 0,
            floating_thumbnail: true,
            remember_selection: true,
            show_pointer: false,
            record_microphone: false,
            lossless_video: false,
            mode: None,
            selection: None,
            toolbar: None,
        }
    }
}

impl ScreenshotConfig {
    pub fn config_path() -> PathBuf {
        home().join(".config/malus-de/screenshot.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::config::write_file_atomic_if_changed(path, &text).map(|_| ())
    }

    /// Carpeta de `destination`. Los destinos que no guardan archivo no tienen.
    pub fn directory(&self, destination: ScreenshotDestination, video: bool) -> Option<PathBuf> {
        match destination {
            ScreenshotDestination::Desktop => Some(user_dir("DESKTOP", &["Escritorio", "Desktop"])),
            ScreenshotDestination::Documents => {
                Some(user_dir("DOCUMENTS", &["Documentos", "Documents"]))
            }
            ScreenshotDestination::Folder => self.folder.clone(),
            ScreenshotDestination::Screenshots if video => Some(
                user_dir("VIDEOS", &["Vídeos", "Videos"]).join(crate::i18n::t("screenshot.dir_recordings")),
            ),
            ScreenshotDestination::Screenshots => Some(
                user_dir("PICTURES", &["Imágenes", "Pictures"])
                    .join(crate::i18n::t("screenshot.dir_screenshots")),
            ),
            ScreenshotDestination::Clipboard
            | ScreenshotDestination::Mail
            | ScreenshotDestination::Preview => None,
        }
    }
}

/// Nombre para un archivo nuevo, sin extensión: «Captura de pantalla 2026-12-26 a las 8.38.00».
pub fn dated_file_name(prefix: &str) -> String {
    // SAFETY: `tm` es un valor simple que `localtime_r` rellena; si falla se queda a cero.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm
    };
    crate::i18n::tf(
        "screenshot.filename_with_date",
        &[
            ("prefix", prefix),
            ("date", &format!("{}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)),
            ("time", &format!("{}.{:02}.{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)),
        ],
    )
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Carpeta personal `XDG_<key>_DIR`; si no está configurada, la primera de `names` que exista.
fn user_dir(key: &str, names: &[&str]) -> PathBuf {
    let home = home();
    let key = format!("XDG_{key}_DIR");
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    std::env::var_os(&key)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            let text = std::fs::read_to_string(config.join("user-dirs.dirs")).ok()?;
            parse_user_dir(&text, &key, &home)
        })
        .or_else(|| names.iter().map(|name| home.join(name)).find(|path| path.is_dir()))
        .unwrap_or_else(|| home.join(names[names.len() - 1]))
}

fn parse_user_dir(text: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let value = text.lines().find_map(|line| {
        line.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?.trim().strip_prefix('"')?.strip_suffix('"')
    })?;
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip_and_tolerate_damage() {
        let dir = std::env::temp_dir().join(format!("malus-shot-cfg-{}", std::process::id()));
        let path = dir.join("screenshot.toml");
        assert_eq!(ScreenshotConfig::load_from(&path), ScreenshotConfig::default());

        let config = ScreenshotConfig {
            destination: Some(ScreenshotDestination::Folder),
            folder: Some("/tmp/mis capturas".into()),
            timer_seconds: 5,
            floating_thumbnail: false,
            mode: Some("window".into()),
            selection: Some([10.0, 20.5, 300.0, 200.0]),
            toolbar: Some([40.0, 50.0]),
            ..Default::default()
        };
        config.save_to(&path).unwrap();
        assert_eq!(ScreenshotConfig::load_from(&path), config);
        assert_eq!(config.directory(ScreenshotDestination::Folder, false), config.folder);

        std::fs::write(&path, "timer_seconds = 10\n").unwrap();
        let partial = ScreenshotConfig::load_from(&path);
        assert!(partial.timer_seconds == 10 && partial.floating_thumbnail);
        std::fs::write(&path, "esto no es toml").unwrap();
        assert_eq!(ScreenshotConfig::load_from(&path), ScreenshotConfig::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn user_folders_are_read_from_the_system_file() {
        let home = Path::new("/home/x");
        let text = "# nota\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_VIDEOS_DIR=\"/datos/video\"\nXDG_MUSIC_DIR=\"raro\"\n";
        let dir = |key| parse_user_dir(text, key, home);
        assert_eq!(dir("XDG_DESKTOP_DIR"), Some("/home/x/Escritorio".into()));
        assert_eq!(dir("XDG_VIDEOS_DIR"), Some("/datos/video".into()));
        assert_eq!(dir("XDG_MUSIC_DIR"), None);
        assert_eq!(dir("XDG_PICTURES_DIR"), None);
    }

    #[test]
    fn new_files_are_named_after_the_moment() {
        let name = dated_file_name("Captura");
        assert!(name.starts_with("Captura 20") && !name.contains(['{', '/', ':']), "{name}");
        assert_eq!(name.matches('.').count(), 2, "{name}");
    }

    #[test]
    fn destination_names_match_the_config_file() {
        for name in ["desktop", "documents", "screenshots", "clipboard", "mail", "preview", "folder"] {
            let destination = ScreenshotDestination::parse(name).unwrap();
            assert_eq!(destination.as_str(), name);
            assert_eq!(toml::Value::try_from(destination).unwrap().as_str(), Some(name));
        }
        assert_eq!(ScreenshotDestination::parse("otro"), None);
    }
}

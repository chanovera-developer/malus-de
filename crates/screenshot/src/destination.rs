//! Adónde va cada captura: a una carpeta, al portapapeles, a un correo o a Vista Previa.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use malus_de_common::file_chooser::{branches_binary, parse_output, ChooserRequest, APP_ID_ENV};
use malus_de_common::i18n::t;
use malus_de_common::ipc::{send_ipc_message, IpcMessage};
use malus_de_common::screenshot::{ScreenshotConfig, ScreenshotDestination};

/// Las capturas que se entregan a otra aplicación se guardan aquí mientras las usa.
const HANDOFF_LIFETIME: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Folder(PathBuf),
    Clipboard,
    Mail,
    Preview,
}

impl Target {
    pub fn new(config: &ScreenshotConfig, destination: ScreenshotDestination) -> Self {
        match destination {
            ScreenshotDestination::Clipboard => Self::Clipboard,
            ScreenshotDestination::Mail => Self::Mail,
            ScreenshotDestination::Preview => Self::Preview,
            other => Self::Folder(
                config.directory(other, false).unwrap_or_else(|| screenshots_directory(config)),
            ),
        }
    }
}

/// Carpeta de capturas de Imágenes.
pub fn screenshots_directory(config: &ScreenshotConfig) -> PathBuf {
    config
        .directory(ScreenshotDestination::Screenshots, false)
        .unwrap_or_else(std::env::temp_dir)
}

/// Carpeta para las capturas que van a otra aplicación, sin las que ya caducaron.
pub fn handoff_directory() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let directory = cache.join("malus-de/screenshots");
    remove_expired(&directory, SystemTime::now());
    directory
}

fn remove_expired(directory: &Path, now: SystemTime) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let expired = entry
            .metadata()
            .ok()
            .filter(|data| data.is_file())
            .and_then(|data| now.duration_since(data.modified().ok()?).ok())
            .is_some_and(|age| age > HANDOFF_LIFETIME);
        if expired && entry.path().extension().is_some_and(|e| e == "png") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Abre la captura en Vista Previa. Devuelve si pudo.
pub fn open_in_preview(path: &Path) -> bool {
    spawned(Command::new(malus_de_common::paths::binary("malus-de-preview")).arg(path).spawn())
}

/// Abre un correo nuevo con la captura adjunta. Devuelve si pudo.
pub fn open_in_mail(path: &Path) -> bool {
    match Command::new("xdg-email").arg("--attach").arg(path).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            tracing::warn!("xdg-email terminó con {status}");
            false
        }
        Err(error) => spawned(Err(error)),
    }
}

fn spawned(result: std::io::Result<std::process::Child>) -> bool {
    result
        .map_err(|error| tracing::warn!("No se pudo abrir la aplicación: {error}"))
        .is_ok()
}

/// «Otra ubicación…»: pide una carpeta, la recuerda y vuelve a abrir la barra de captura.
pub fn choose_folder() -> anyhow::Result<()> {
    let mut request = ChooserRequest::open_folder(t("screenshot.choose_folder_title"))
        .folder(ScreenshotConfig::load().folder);
    request.standalone = true;
    let output = Command::new(branches_binary())
        .args(request.args())
        .env(APP_ID_ENV, "org.malus.de.screenshot")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output();
    let folder = output
        .map_err(|error| tracing::warn!("No se pudo abrir el panel de Branches: {error}"))
        .ok()
        .and_then(|output| parse_output(&output.stdout))
        .and_then(|chosen| chosen.paths().into_iter().next());
    if let Some(folder) = folder {
        let mut config = ScreenshotConfig::load();
        config.folder = Some(folder);
        config.destination = Some(ScreenshotDestination::Folder);
        config.save()?;
    }
    send_ipc_message(&IpcMessage::TriggerScreenshot { interactive: true, record_video: false })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_was_never_chosen_falls_back_to_the_screenshots_folder() {
        let mut config = ScreenshotConfig::default();
        let fallback = Target::Folder(screenshots_directory(&config));
        assert_eq!(Target::new(&config, ScreenshotDestination::Folder), fallback);
        config.folder = Some("/tmp/mías".into());
        assert_eq!(
            Target::new(&config, ScreenshotDestination::Folder),
            Target::Folder("/tmp/mías".into())
        );
        assert_eq!(Target::new(&config, ScreenshotDestination::Mail), Target::Mail);
    }

    #[test]
    fn only_expired_captures_are_removed() {
        let dir = std::env::temp_dir().join(format!("malus-handoff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "nota.txt"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let now = SystemTime::now();
        remove_expired(&dir, now);
        assert!(dir.join("a.png").exists());
        remove_expired(&dir, now + HANDOFF_LIFETIME + Duration::from_secs(60));
        assert!(!dir.join("a.png").exists() && dir.join("nota.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

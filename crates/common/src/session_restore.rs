//! Guardado y restauración de ventanas abiertas entre sesiones de Malus DE
//! («Volver a abrir ventanas al iniciar la sesión»).
//!
//! El compositor guarda una instantánea atómica en `~/.config/malus-de/session-windows.toml`
//! justo antes de cerrar sesión, reiniciar o apagar cuando la preferencia está activa.
//! Al iniciar la siguiente sesión, la instantánea se consume de forma atómica (one-shot)
//! y se relanzan las aplicaciones registradas preservando la geometría recordada por el compositor.

use crate::apps::{
    index_applications, spawn_desktop_command, spawn_desktop_entry_path, DesktopAppEntry,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

/// Ventana abierta registrada para restaurarse al volver a iniciar sesión.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedSessionWindow {
    /// Identificador de aplicación (`app_id` Wayland o `WM_CLASS` X11).
    pub app_id: String,
    /// Título visible en el momento de guardar la sesión (informativo / fallback).
    #[serde(default)]
    pub title: String,
    /// Ruta absoluta al archivo `.desktop` resuelto para relanzar la aplicación limpiamente.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_file: Option<String>,
    /// Línea de comando fallback (apps nativas de Malus, Flatpak o `/proc/<pid>/cmdline`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Directorio de trabajo opcional para el relanzamiento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// Si la ventana estaba minimizada al guardar la sesión.
    #[serde(default)]
    pub is_minimized: bool,
    /// Geometría lógica `[x, y, width, height]` capturada al salir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<[i32; 4]>,
}

/// Instantánea completa de ventanas abiertas al salir de sesión.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedSessionState {
    pub saved_at_unix: u64,
    #[serde(default)]
    pub windows: Vec<SavedSessionWindow>,
}

fn malus_config_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de")
}

/// Ruta al archivo de preferencia del interruptor «Volver a abrir ventanas al iniciar la sesión».
pub fn reopen_windows_pref_path() -> PathBuf {
    malus_config_dir().join("session-reopen.conf")
}

/// Lee la preferencia persistida de «Volver a abrir ventanas al iniciar la sesión» (`true` por defecto).
pub fn load_reopen_windows_pref() -> bool {
    let path = reopen_windows_pref_path();
    let Ok(content) = fs::read_to_string(path) else {
        return true;
    };
    for line in content.lines() {
        if let Some(val) = line.trim().strip_prefix("reopen_windows=") {
            return val.trim().eq_ignore_ascii_case("true") || val.trim() == "1";
        }
    }
    true
}

/// Persiste la preferencia de «Volver a abrir ventanas al iniciar la sesión».
pub fn save_reopen_windows_pref(reopen: bool) {
    let path = reopen_windows_pref_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, format!("reopen_windows={}\n", reopen));
}

/// Ruta al archivo de instantánea de ventanas pendientes de restaurar.
pub fn session_windows_path() -> PathBuf {
    malus_config_dir().join("session-windows.toml")
}

/// Indica si existe una instantánea pendiente de restaurar en disco.
pub fn has_pending_session_state() -> bool {
    session_windows_path().is_file()
}

/// Guarda de forma atómica (archivo temporal + `sync_all` + rename) la instantánea de ventanas.
pub fn save_session_state_to(path: &Path, state: &SavedSessionState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let serialized = toml::to_string_pretty(state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let tmp_path = path.with_extension("toml.tmp");
    {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Guarda la instantánea de ventanas de sesión en la ubicación estándar de Malus DE.
pub fn save_session_state(state: &SavedSessionState) -> std::io::Result<()> {
    save_session_state_to(&session_windows_path(), state)
}

/// Elimina cualquier instantánea pendiente de restauración de sesión.
pub fn clear_session_state() {
    let path = session_windows_path();
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(path.with_extension("toml.tmp"));
}

/// Lee y elimina de forma atómica (one-shot) una instantánea de sesión desde `path`.
pub fn take_session_state_from(path: &Path) -> Option<SavedSessionState> {
    if !path.is_file() {
        return None;
    }
    let claimed = path.with_extension(format!("toml.restoring.{}", std::process::id()));
    let read_path = if fs::rename(path, &claimed).is_ok() {
        claimed
    } else {
        path.to_path_buf()
    };
    let raw = fs::read_to_string(&read_path).ok();
    let _ = fs::remove_file(&read_path);
    let state: SavedSessionState = toml::from_str(&raw?).ok()?;
    if state.windows.is_empty() {
        return None;
    }
    Some(state)
}

/// Consume de forma one-shot la instantánea de sesión pendiente en Malus DE.
pub fn take_session_state() -> Option<SavedSessionState> {
    take_session_state_from(&session_windows_path())
}

/// Indica si una ventana corresponde a un componente interno del shell o diálogo transitorio
/// que NO debe guardarse ni reabrirse como ventana de usuario.
pub fn is_excluded_session_app(app_id: &str, command: Option<&str>) -> bool {
    let id = app_id.trim().to_ascii_lowercase();
    let cmd = command.unwrap_or("").trim().to_ascii_lowercase();

    // Aplicaciones de usuario de Malus DE que SÍ deben restaurarse
    if id.contains("branches")
        || id.contains("malus-de-settings")
        || id == "org.malus_de.settings"
        || cmd.contains("malus-de-branches")
        || cmd.contains("malus-de-settings")
    {
        return false;
    }

    const EXCLUDED_TOKENS: &[&str] = &[
        "malus-de-compositor",
        "malus-de-shell",
        "malus-de-top-bar",
        "malus-de-dock",
        "malus-de-wallpaper",
        "malus-de-notifications",
        "malus-de-session-lock",
        "malus-de-canopy",
        "malus-de-screenshot",
        "malus-de-clipboard",
        "malus-de-clipboard-ui",
        "malus-de-polkit-dialog",
        "malus-de-link",
        "malus-de-dialogs",
        "malus-top-bar",
        "org.malus_de.shell",
        "org.malus_de.dock",
        "org.malus_de.topbar",
        "org.malus_de.top-bar",
        "org.malus_de.wallpaper",
        "org.malus_de.notifications",
        "org.malus_de.lockscreen",
        "org.malus_de.session-lock",
        "org.malus_de.dialogs",
        "org.malus_de.canopy",
        "org.malus_de.screenshot",
        "polkit",
        "xdg-desktop-portal",
        "gnome-keyring",
        "gcr-prompter",
    ];

    EXCLUDED_TOKENS
        .iter()
        .any(|tok| id.contains(tok) || cmd.contains(tok))
}

fn resolve_malus_sibling_binary(bin_name: &str) -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    bin_name.to_string()
}

fn read_flatpak_app_id(pid: i32) -> Option<String> {
    let info_path = format!("/proc/{pid}/root/.flatpak-info");
    let content = fs::read_to_string(info_path).ok()?;
    let mut in_app_section = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_app_section = trimmed == "[Application]";
            continue;
        }
        if in_app_section {
            if let Some(name) = trimmed.strip_prefix("name=") {
                let id = name.trim();
                if !id.is_empty() {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn quote_arg_if_needed(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | ':' | '=' | '+' | '@'))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

fn read_proc_cmdline_and_cwd(pid: i32) -> (Option<String>, Option<String>) {
    let raw = match fs::read(format!("/proc/{pid}/cmdline")) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => return (None, None),
    };
    let args: Vec<String> = raw
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .collect();
    if args.is_empty() {
        return (None, None);
    }

    let argv0_base = Path::new(&args[0])
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&args[0])
        .to_ascii_lowercase();

    // Evitar relanzar wrappers internos de sandboxing o runtimes genéricos sin .desktop
    if matches!(
        argv0_base.as_str(),
        "bwrap" | "xdg-dbus-proxy" | "flatpak-session-helper" | "systemd" | "dbus-daemon"
    ) {
        return (None, None);
    }

    // Para procesos Electron / Chromium crudos, descartar flags internos de subprocesos
    let filtered_args: Vec<String> = args
        .into_iter()
        .filter(|arg| {
            !arg.starts_with("--type=")
                && !arg.starts_with("--utility-sub-type=")
                && !arg.starts_with("--field-trial-handle=")
                && !arg.starts_with("--enable-crashpad")
        })
        .collect();

    if filtered_args.is_empty() {
        return (None, None);
    }

    let command = filtered_args
        .iter()
        .map(|a| quote_arg_if_needed(a))
        .collect::<Vec<_>>()
        .join(" ");

    let cwd = fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned());

    (Some(command), cwd)
}

/// Busca el `.desktop` más apropiado para un `app_id` (Wayland `app_id` o X11 `WM_CLASS`).
pub fn find_matching_desktop_entry<'a>(
    app_id: &str,
    flatpak_id: Option<&str>,
    indexed_apps: &'a [DesktopAppEntry],
) -> Option<&'a DesktopAppEntry> {
    let needle = app_id.trim().to_ascii_lowercase();
    let needle_no_desktop = needle.strip_suffix(".desktop").unwrap_or(&needle);
    let fp_lower = flatpak_id.map(|s| s.trim().to_ascii_lowercase());

    // 1. Coincidencia exacta con el stem del archivo `.desktop` (priorizando Flatpak ID o app_id)
    for app in indexed_apps {
        let stem = app
            .desktop_file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if fp_lower.as_deref().is_some_and(|fp| !fp.is_empty() && stem == fp) {
            return Some(app);
        }
        if !needle_no_desktop.is_empty() && stem == needle_no_desktop {
            return Some(app);
        }
    }

    // 2. Coincidencia con el último segmento del app_id invertido (p. ej. `org.mozilla.firefox` -> `firefox`)
    let last_segment = needle_no_desktop
        .rsplit('.')
        .next()
        .unwrap_or(needle_no_desktop);
    if !last_segment.is_empty() {
        for app in indexed_apps {
            let stem = app
                .desktop_file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let stem_last = stem.rsplit('.').next().unwrap_or(&stem);
            if stem == last_segment || stem_last == last_segment {
                return Some(app);
            }
        }
    }

    // 3. Coincidencia con matchers de DesktopAppEntry (StartupWMClass, ejecutable, nombre)
    if !needle_no_desktop.is_empty() {
        for app in indexed_apps {
            if app.matchers.iter().any(|m| {
                let ml = m.to_ascii_lowercase();
                ml == needle_no_desktop || ml == last_segment
            }) {
                return Some(app);
            }
        }
    }

    None
}

/// Construye un `SavedSessionWindow` resolviendo el mejor método de relanzamiento disponible.
pub fn build_saved_window(
    app_id: &str,
    title: &str,
    pid: Option<i32>,
    is_minimized: bool,
    geometry: Option<[i32; 4]>,
    indexed_apps: &[DesktopAppEntry],
) -> Option<SavedSessionWindow> {
    let clean_id = app_id.trim();
    if clean_id.is_empty() || is_excluded_session_app(clean_id, None) {
        return None;
    }

    let id_lower = clean_id.to_ascii_lowercase();

    // 1. Aplicaciones de usuario propias de Malus DE
    if id_lower == "malus-de-branches"
        || id_lower == "org.malus_de.branches"
        || id_lower == "branches"
    {
        return Some(SavedSessionWindow {
            app_id: clean_id.to_string(),
            title: title.to_string(),
            desktop_file: None,
            command: Some(resolve_malus_sibling_binary("malus-de-branches")),
            working_dir: None,
            is_minimized,
            geometry,
        });
    }
    if id_lower == "malus-de-settings"
        || id_lower == "org.malus_de.settings"
        || id_lower == "settings"
    {
        return Some(SavedSessionWindow {
            app_id: clean_id.to_string(),
            title: title.to_string(),
            desktop_file: None,
            command: Some(resolve_malus_sibling_binary("malus-de-settings")),
            working_dir: None,
            is_minimized,
            geometry,
        });
    }

    // 2. Detección de Flatpak + archivo `.desktop` instalado
    let flatpak_id = pid.and_then(read_flatpak_app_id);
    if let Some(entry) = find_matching_desktop_entry(clean_id, flatpak_id.as_deref(), indexed_apps)
    {
        return Some(SavedSessionWindow {
            app_id: clean_id.to_string(),
            title: title.to_string(),
            desktop_file: Some(entry.desktop_file.to_string_lossy().into_owned()),
            command: None,
            working_dir: None,
            is_minimized,
            geometry,
        });
    }

    if let Some(fp_id) = flatpak_id {
        return Some(SavedSessionWindow {
            app_id: clean_id.to_string(),
            title: title.to_string(),
            desktop_file: None,
            command: Some(format!("flatpak run {}", quote_arg_if_needed(&fp_id))),
            working_dir: None,
            is_minimized,
            geometry,
        });
    }

    // 3. Fallback: línea de comando de `/proc/<pid>/cmdline`
    let (command, working_dir) = pid.map(read_proc_cmdline_and_cwd).unwrap_or((None, None));
    if command.is_none() || is_excluded_session_app(clean_id, command.as_deref()) {
        return None;
    }

    Some(SavedSessionWindow {
        app_id: clean_id.to_string(),
        title: title.to_string(),
        desktop_file: None,
        command,
        working_dir,
        is_minimized,
        geometry,
    })
}

fn allows_multiple_restored_instances(win: &SavedSessionWindow) -> bool {
    let key = format!(
        "{} {}",
        win.app_id.to_ascii_lowercase(),
        win.command.as_deref().unwrap_or("").to_ascii_lowercase()
    );
    const MULTI_WINDOW_APPS: &[&str] = &[
        "malus-de-branches",
        "org.malus_de.branches",
        "kitty",
        "alacritty",
        "foot",
        "wezterm",
        "ghostty",
        "gnome-terminal",
        "konsole",
        "ptyxis",
    ];
    MULTI_WINDOW_APPS.iter().any(|tok| key.contains(tok))
}

fn dedup_key(win: &SavedSessionWindow) -> String {
    if let Some(ref df) = win.desktop_file {
        return format!("desktop:{}", df.to_ascii_lowercase());
    }
    if let Some(ref cmd) = win.command {
        return format!("cmd:{}", cmd.to_ascii_lowercase());
    }
    format!("app:{}", win.app_id.to_ascii_lowercase())
}

/// Deduplica la lista de ventanas para evitar relanzar varias veces apps de instancia única
/// (navegadores, IDEs, Electron, Ajustes) que ya restauran sus propias ventanas.
pub fn deduplicate_session_windows(windows: Vec<SavedSessionWindow>) -> Vec<SavedSessionWindow> {
    const MAX_MULTI_INSTANCES: usize = 4;
    const MAX_TOTAL_RESTORED: usize = 16;

    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();

    for win in windows {
        if out.len() >= MAX_TOTAL_RESTORED {
            break;
        }
        let key = dedup_key(&win);
        let limit = if allows_multiple_restored_instances(&win) {
            MAX_MULTI_INSTANCES
        } else {
            1
        };
        let count = counts.entry(key).or_insert(0);
        if *count < limit {
            *count += 1;
            out.push(win);
        }
    }

    out
}

/// Construye y guarda el estado de sesión con sello de tiempo actual.
pub fn build_session_state(windows: Vec<SavedSessionWindow>) -> SavedSessionState {
    let saved_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    SavedSessionState {
        saved_at_unix,
        windows: deduplicate_session_windows(windows),
    }
}

pub(crate) fn ensure_display_env_for_restore(wayland_display: Option<&str>) {
    if let Some(wd) = wayland_display.filter(|s| !s.trim().is_empty()) {
        std::env::set_var("WAYLAND_DISPLAY", wd);
    }
    if std::env::var_os("DISPLAY").is_none() {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let x11_file = PathBuf::from(runtime_dir).join("malus-xwayland-display");
            if let Ok(raw) = fs::read_to_string(x11_file) {
                let d = raw.trim();
                if !d.is_empty() {
                    std::env::set_var("DISPLAY", d);
                }
            }
        }
    }
}

/// Lanza las ventanas guardadas con un escalonado suave para no saturar el arranque de sesión.
pub fn restore_saved_session_windows(
    state: SavedSessionState,
    wayland_display: Option<&str>,
) -> usize {
    ensure_display_env_for_restore(wayland_display);
    let mut launched = 0usize;
    let total = state.windows.len();

    for (idx, win) in state.windows.into_iter().enumerate() {
        if idx > 0 {
            std::thread::sleep(Duration::from_millis(260));
        }

        let result = if let Some(ref desktop_path) = win.desktop_file {
            let p = Path::new(desktop_path);
            if p.is_file() {
                spawn_desktop_entry_path(p)
            } else if let Some(ref cmd) = win.command {
                spawn_desktop_command(cmd, win.working_dir.as_deref().map(Path::new))
            } else {
                Err(format!("Archivo .desktop no encontrado: {}", desktop_path))
            }
        } else if let Some(ref cmd) = win.command {
            spawn_desktop_command(cmd, win.working_dir.as_deref().map(Path::new))
        } else {
            // Último intento por índice de aplicaciones
            let apps = index_applications();
            if let Some(entry) = find_matching_desktop_entry(&win.app_id, None, &apps) {
                spawn_desktop_entry_path(&entry.desktop_file)
            } else {
                Err(format!("Sin comando ni .desktop para {}", win.app_id))
            }
        };

        match result {
            Ok(()) => {
                launched += 1;
                info!(
                    "🪟 [SessionRestore] Restaurada ({}/{}) app='{}' title='{}'",
                    launched, total, win.app_id, win.title
                );
            }
            Err(err) => {
                warn!(
                    "⚠️ [SessionRestore] No se pudo restaurar app='{}': {}",
                    win.app_id, err
                );
            }
        }
    }

    launched
}

/// Consume la instantánea pendiente (si existe) y restaura las aplicaciones guardadas.
pub fn restore_pending_session_blocking(wayland_display: Option<&str>) -> usize {
    let Some(state) = take_session_state() else {
        return 0;
    };
    info!(
        "🪟 [SessionRestore] Restaurando {} ventana(s) de la sesión anterior...",
        state.windows.len()
    );
    restore_saved_session_windows(state, wayland_display)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_app(stem: &str, name: &str, exec: &str, matchers: &[&str]) -> DesktopAppEntry {
        DesktopAppEntry {
            name: name.to_string(),
            icon: stem.to_string(),
            exec: exec.to_string(),
            desktop_file: PathBuf::from(format!("/usr/share/applications/{stem}.desktop")),
            comment: String::new(),
            categories: String::new(),
            search_terms: String::new(),
            matchers: matchers.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn excludes_internal_shell_components_but_keeps_user_malus_apps() {
        assert!(is_excluded_session_app("malus-de-top-bar", None));
        assert!(is_excluded_session_app("org.malus_de.dock", None));
        assert!(is_excluded_session_app("malus-de-wallpaper", None));
        assert!(is_excluded_session_app("malus-de-notifications", None));
        assert!(is_excluded_session_app("polkit-gnome-authentication-agent-1", None));

        assert!(!is_excluded_session_app("org.malus_de.branches", None));
        assert!(!is_excluded_session_app("malus-de-branches", None));
        assert!(!is_excluded_session_app("org.malus_de.settings", None));
        assert!(!is_excluded_session_app("malus-de-settings", None));
        assert!(!is_excluded_session_app("firefox", None));
    }

    #[test]
    fn matches_desktop_entries_by_exact_stem_reverse_dns_and_wm_class() {
        let apps = vec![
            fake_app("firefox", "Firefox", "firefox", &["firefox", "org.mozilla.firefox"]),
            fake_app("code", "Visual Studio Code", "code", &["code", "vscode"]),
            fake_app("com.mitchellh.ghostty", "Ghostty", "ghostty", &["ghostty"]),
        ];

        assert_eq!(
            find_matching_desktop_entry("org.mozilla.firefox", None, &apps)
                .map(|a| a.name.as_str()),
            Some("Firefox")
        );
        assert_eq!(
            find_matching_desktop_entry("Code", None, &apps).map(|a| a.name.as_str()),
            Some("Visual Studio Code")
        );
        assert_eq!(
            find_matching_desktop_entry("ghostty", Some("com.mitchellh.ghostty"), &apps)
                .map(|a| a.name.as_str()),
            Some("Ghostty")
        );
    }

    #[test]
    fn deduplicates_single_instance_apps_while_allowing_multi_window_terminals() {
        let windows = vec![
            SavedSessionWindow {
                app_id: "firefox".into(),
                title: "Tab 1".into(),
                desktop_file: Some("/usr/share/applications/firefox.desktop".into()),
                command: None,
                working_dir: None,
                is_minimized: false,
                geometry: None,
            },
            SavedSessionWindow {
                app_id: "firefox".into(),
                title: "Tab 2".into(),
                desktop_file: Some("/usr/share/applications/firefox.desktop".into()),
                command: None,
                working_dir: None,
                is_minimized: false,
                geometry: None,
            },
            SavedSessionWindow {
                app_id: "kitty".into(),
                title: "Shell 1".into(),
                desktop_file: Some("/usr/share/applications/kitty.desktop".into()),
                command: None,
                working_dir: None,
                is_minimized: false,
                geometry: None,
            },
            SavedSessionWindow {
                app_id: "kitty".into(),
                title: "Shell 2".into(),
                desktop_file: Some("/usr/share/applications/kitty.desktop".into()),
                command: None,
                working_dir: None,
                is_minimized: false,
                geometry: None,
            },
        ];

        let deduped = deduplicate_session_windows(windows);
        assert_eq!(deduped.len(), 3);
        assert_eq!(deduped.iter().filter(|w| w.app_id == "firefox").count(), 1);
        assert_eq!(deduped.iter().filter(|w| w.app_id == "kitty").count(), 2);
    }

    #[test]
    fn save_and_one_shot_take_roundtrips_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "malus-session-restore-test-{}",
            std::process::id()
        ));
        let path = dir.join("session-windows.toml");
        let _ = fs::remove_dir_all(&dir);

        let state = build_session_state(vec![SavedSessionWindow {
            app_id: "org.malus_de.branches".into(),
            title: "Proyectos".into(),
            desktop_file: None,
            command: Some("malus-de-branches".into()),
            working_dir: Some("/home/cristian/Proyectos".into()),
            is_minimized: false,
            geometry: Some([120, 80, 1024, 680]),
        }]);

        save_session_state_to(&path, &state).expect("save session state");
        assert!(path.is_file());

        let loaded = take_session_state_from(&path).expect("take session state");
        assert_eq!(loaded, state);
        // One-shot: el segundo intento debe devolver None
        assert!(!path.exists());
        assert!(take_session_state_from(&path).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}

//! Indexado y análisis compartido de archivos `.desktop` (XDG / Flatpak) para Canopy, Branches y Dock.

use crate::config::{DockAppConfig, DockIconAppearance};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopAppEntry {
    pub name: String,
    pub exec: String,
    pub desktop_file: PathBuf,
    pub icon: String,
    pub comment: String,
    pub categories: String,
    pub search_terms: String,
    pub matchers: Vec<String>,
}

impl DesktopAppEntry {
    pub fn to_dock_app(&self) -> DockAppConfig {
        DockAppConfig {
            name: self.name.clone(),
            icon: self.icon.clone(),
            command: self.exec.clone(),
            matchers: self.matchers.clone(),
            icon_appearance: DockIconAppearance::Auto,
        }
    }
}

pub fn session_locale_codes() -> (String, String) {
    match crate::i18n::LocaleConfig::load().language {
        crate::i18n::LanguagePreference::Es => ("es_ES".to_string(), "es".to_string()),
        crate::i18n::LanguagePreference::En => ("en_US".to_string(), "en".to_string()),
        crate::i18n::LanguagePreference::System => {
            let raw = std::env::var("LC_ALL")
                .or_else(|_| std::env::var("LC_MESSAGES"))
                .or_else(|_| std::env::var("LANG"))
                .unwrap_or_default();
            let without_encoding = raw.split('.').next().unwrap_or("");
            let full = without_encoding.split('@').next().unwrap_or("").trim();
            let lang = full.split('_').next().unwrap_or("").trim();
            (full.to_string(), lang.to_string())
        }
    }
}

pub fn application_dirs_from(
    home: Option<&Path>,
    xdg_data_home: Option<&Path>,
    xdg_data_dirs: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let user_data_home = xdg_data_home
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .or_else(|| home.map(|path| path.join(".local/share")));

    if let Some(data_home) = user_data_home {
        dirs.push(data_home.join("applications"));
    }
    if let Some(home) = home {
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }

    let mut data_dirs: Vec<PathBuf> = xdg_data_dirs
        .filter(|dirs| !dirs.is_empty())
        .map(std::env::split_paths)
        .map(Iterator::collect)
        .unwrap_or_default();
    data_dirs.retain(|path| path.is_absolute());
    if data_dirs.is_empty() {
        data_dirs = vec![
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ];
    }
    dirs.extend(data_dirs.into_iter().map(|path| path.join("applications")));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut unique_dirs = Vec::with_capacity(dirs.len());
    for dir in dirs {
        if !unique_dirs.contains(&dir) {
            unique_dirs.push(dir);
        }
    }
    unique_dirs
}

pub fn build_app_matchers(name: &str, command: &str, desktop_file: &Path) -> Vec<String> {
    let mut matchers = Vec::new();
    let mut push_unique = |val: String| {
        let trimmed = val.trim().to_string();
        if !trimmed.is_empty()
            && !matchers
                .iter()
                .any(|m: &String| m.eq_ignore_ascii_case(&trimmed))
        {
            matchers.push(trimmed);
        }
    };

    if let Some(stem) = desktop_file.file_stem().and_then(|s| s.to_str()) {
        push_unique(stem.to_string());
        push_unique(stem.to_lowercase());
    }
    if let Some(first_bin) = command
        .split_whitespace()
        .next()
        .and_then(|bin| Path::new(bin).file_name())
        .and_then(|s| s.to_str())
    {
        push_unique(first_bin.to_lowercase());
    }
    push_unique(name.to_lowercase());
    matchers
}

fn clean_exec_line(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|part| {
            let unquoted = part.trim_matches('"').trim_matches('\'');
            !unquoted.starts_with('%') && !matches!(unquoted, "@@" | "@@u" | "@@U" | "@@f" | "@@F")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct DesktopLocaleKeys {
    full_locale: String,
    lang_code: String,
    name_full_key: String,
    name_lang_key: String,
    comment_full_key: String,
    comment_lang_key: String,
    keywords_full_key: String,
    keywords_lang_key: String,
}

impl DesktopLocaleKeys {
    fn current() -> Self {
        let (full_locale, lang_code) = session_locale_codes();
        let name_full_key = format!("Name[{full_locale}]");
        let name_lang_key = format!("Name[{lang_code}]");
        let comment_full_key = format!("Comment[{full_locale}]");
        let comment_lang_key = format!("Comment[{lang_code}]");
        let keywords_full_key = format!("Keywords[{full_locale}]");
        let keywords_lang_key = format!("Keywords[{lang_code}]");
        Self {
            full_locale,
            lang_code,
            name_full_key,
            name_lang_key,
            comment_full_key,
            comment_lang_key,
            keywords_full_key,
            keywords_lang_key,
        }
    }
}

fn parse_desktop_file_inner(path: &Path, include_hidden: bool) -> Option<DesktopAppEntry> {
    let locale_keys = DesktopLocaleKeys::current();
    parse_desktop_file_with_locale(path, include_hidden, &locale_keys)
}

fn parse_desktop_file_with_locale(
    path: &Path,
    include_hidden: bool,
    locale: &DesktopLocaleKeys,
) -> Option<DesktopAppEntry> {
    let content = fs::read_to_string(path).ok()?;

    let mut in_desktop_entry = false;
    let mut seen_desktop_entry = false;
    let mut entry_type: Option<String> = None;
    let mut name_default = None;
    let mut name_lang = None;
    let mut name_full = None;
    let mut exec_raw: Option<&str> = None;
    let mut icon = None;
    let mut comment_default = None;
    let mut comment_lang = None;
    let mut comment_full = None;
    let mut categories = String::new();
    let mut search_terms = Vec::new();
    let mut nodisplay = false;
    let mut hidden = false;

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            if seen_desktop_entry && in_desktop_entry {
                break;
            }
            in_desktop_entry = line == "[Desktop Entry]";
            if in_desktop_entry {
                seen_desktop_entry = true;
            }
            continue;
        }
        if !in_desktop_entry || line.starts_with('#') {
            continue;
        }
        let Some((raw_key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let value = raw_value.trim();

        if key == "Type" && entry_type.is_none() {
            entry_type = Some(value.to_string());
        } else if key == "Name" && name_default.is_none() {
            name_default = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if !locale.full_locale.is_empty() && key == locale.name_full_key {
            name_full = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if !locale.lang_code.is_empty() && key == locale.name_lang_key {
            name_lang = Some(value.to_string());
            search_terms.push(value.to_lowercase());
        } else if key == "Exec" && exec_raw.is_none() {
            exec_raw = Some(value);
        } else if key == "Icon" && icon.is_none() {
            icon = Some(value.to_string());
        } else if key == "Comment" && comment_default.is_none() {
            comment_default = Some(value.to_string());
        } else if !locale.full_locale.is_empty() && key == locale.comment_full_key {
            comment_full = Some(value.to_string());
        } else if !locale.lang_code.is_empty() && key == locale.comment_lang_key {
            comment_lang = Some(value.to_string());
        } else if key == "Keywords"
            || (!locale.full_locale.is_empty() && key == locale.keywords_full_key)
            || (!locale.lang_code.is_empty() && key == locale.keywords_lang_key)
        {
            search_terms.push(value.to_lowercase());
        } else if key == "Categories" {
            categories = value.to_string();
        } else if key == "NoDisplay" {
            nodisplay = value.eq_ignore_ascii_case("true");
        } else if key == "Hidden" {
            hidden = value.eq_ignore_ascii_case("true");
        }
    }

    if let Some(t) = entry_type {
        if t != "Application" {
            return None;
        }
    }
    if !include_hidden && (nodisplay || hidden) {
        return None;
    }

    let name = name_full.or(name_lang).or(name_default)?;
    let exec = clean_exec_line(exec_raw?);
    let icon = icon
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "application-x-executable".to_string());
    let comment = comment_full
        .or(comment_lang)
        .or(comment_default)
        .unwrap_or_default();
    let matchers = build_app_matchers(&name, &exec, path);

    Some(DesktopAppEntry {
        name,
        exec,
        desktop_file: path.to_path_buf(),
        icon,
        comment,
        categories,
        search_terms: search_terms.join(" "),
        matchers,
    })
}

pub fn parse_desktop_file(path: &Path) -> Option<DesktopAppEntry> {
    parse_desktop_file_inner(path, false)
}

pub fn parse_desktop_file_any(path: &Path) -> Option<DesktopAppEntry> {
    parse_desktop_file_inner(path, true)
}

/// Convierte un `.desktop` en entrada del Dock solo si es de confianza (`System` o `Trusted`),
/// para impedir anclar y ejecutar lanzadores descargados sin pasar por A1 (ADR 0024, M5).
pub fn desktop_file_to_dock_app(path: &Path) -> Option<DockAppConfig> {
    if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
        return None;
    }
    if desktop_entry_trust(path) == DesktopTrust::Untrusted {
        tracing::warn!(
            "🔒 [SECURITY] Se bloqueó anclar al Dock un lanzador .desktop sin confianza: {:?}",
            path
        );
        return None;
    }
    parse_desktop_file_any(path).map(|entry| entry.to_dock_app())
}

pub fn application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let xdg_data_dirs = std::env::var_os("XDG_DATA_DIRS");
    application_dirs_from(
        home.as_deref(),
        xdg_data_home.as_deref(),
        xdg_data_dirs.as_deref(),
    )
}

/// Indica si `path` es un lanzador `.desktop` ubicado dentro de alguno de los directorios
/// estándar de aplicaciones del sistema/usuario (como en la vista «Aplicaciones» de Branches).
pub fn is_application_desktop_file(path: &Path) -> bool {
    if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    static APP_DIRS_CACHE: OnceLock<Vec<(PathBuf, Option<PathBuf>)>> = OnceLock::new();
    let cached_dirs = APP_DIRS_CACHE.get_or_init(|| {
        application_dirs()
            .into_iter()
            .map(|dir| {
                let canon = fs::canonicalize(&dir).ok();
                (dir, canon)
            })
            .collect()
    });
    if cached_dirs.iter().any(|(dir, _)| dir == parent) {
        return true;
    }
    let Some(canonical_parent) = fs::canonicalize(parent).ok() else {
        return false;
    };
    cached_dirs
        .iter()
        .any(|(_, canon)| canon.as_ref() == Some(&canonical_parent))
}

/// Si un lanzador `.desktop` se puede ejecutar sin preguntar (ADR 0024, A1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopTrust {
    /// Su ruta real está en una carpeta de aplicaciones (sistema, usuario o Flatpak).
    System,
    /// El usuario confió en él: es suyo, tiene permiso de ejecución y la marca
    /// `metadata::trusted` de gio (la misma que usa Nautilus).
    Trusted,
    /// Cualquier otro: descargado, recibido, en un USB o extraído de un archivo comprimido.
    Untrusted,
}

/// Atributo de gio con el que el usuario marca un lanzador como de confianza.
pub const DESKTOP_TRUSTED_ATTRIBUTE: &str = "metadata::trusted";

/// Clasifica `path` sin efectos: `app_dirs` son las carpetas de aplicaciones, `uid` el
/// usuario actual y `marked` si el archivo lleva [`DESKTOP_TRUSTED_ATTRIBUTE`].
pub fn classify_desktop_trust(
    path: &Path,
    app_dirs: &[PathBuf],
    uid: u32,
    marked: bool,
) -> DesktopTrust {
    use std::os::unix::fs::MetadataExt;

    if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
        return DesktopTrust::Untrusted;
    }
    // La ruta real cuenta, no la del enlace: un enlace en el Escritorio hacia una entrada
    // del sistema es del sistema, y uno en una carpeta de aplicaciones hacia Descargas no.
    let Ok(real) = fs::canonicalize(path) else {
        return DesktopTrust::Untrusted;
    };
    if let Some(parent) = real.parent() {
        let in_app_dir = app_dirs
            .iter()
            .any(|dir| fs::canonicalize(dir).is_ok_and(|dir| dir == parent));
        if in_app_dir {
            return DesktopTrust::System;
        }
    }
    let Ok(meta) = fs::metadata(&real) else {
        return DesktopTrust::Untrusted;
    };
    if marked && meta.is_file() && meta.uid() == uid && meta.mode() & 0o100 != 0 {
        DesktopTrust::Trusted
    } else {
        DesktopTrust::Untrusted
    }
}

/// Confianza de un lanzador `.desktop` para el usuario actual (modo sin GIO: solo los
/// lanzadores en carpetas de aplicaciones del sistema/usuario son de confianza; para leer
/// `metadata::trusted` usa `malus_de_ui::desktop_trust::desktop_entry_trust`).
pub fn desktop_entry_trust(path: &Path) -> DesktopTrust {
    let uid = unsafe { libc::geteuid() };
    classify_desktop_trust(path, &application_dirs(), uid, false)
}

pub fn read_desktop_launch_metadata(path: &Path) -> (bool, Option<PathBuf>) {
    let Ok(content) = fs::read_to_string(path) else {
        return (false, None);
    };
    let mut in_entry = false;
    let mut terminal = false;
    let mut work_dir = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_entry = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_entry || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if key == "Terminal" {
                terminal = val.eq_ignore_ascii_case("true");
            } else if key == "Path" && !val.is_empty() {
                let p = PathBuf::from(val);
                if p.is_dir() {
                    work_dir = Some(p);
                }
            }
        }
    }
    (terminal, work_dir)
}

pub fn split_desktop_exec_args(command_line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut has_token = false;

    for ch in command_line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            has_token = true;
            continue;
        }
        match ch {
            '\\' if !in_single => {
                escaped = true;
                has_token = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                has_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                has_token = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

pub fn spawn_terminal_desktop_command(
    command_line: &str,
    working_dir: Option<&Path>,
) -> Result<(), String> {
    let tokens = split_desktop_exec_args(command_line);
    if tokens.is_empty() {
        return Err("Comando de aplicación vacío".to_string());
    }
    let terminals = [
        "ghostty",
        "ptyxis",
        "gnome-terminal",
        "alacritty",
        "kitty",
        "xterm",
    ];
    for term in terminals {
        let mut cmd = std::process::Command::new(term);
        if let Some(wd) = working_dir {
            cmd.current_dir(wd);
        }
        if term == "gnome-terminal" {
            cmd.arg("--");
        } else {
            cmd.arg("-e");
        }
        cmd.args(&tokens);
        crate::config::apply_isolated_environment(&mut cmd);
        if let Ok(mut child) = cmd.spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
    }
    Err("No se encontró un emulador de terminal para ejecutar la aplicación".to_string())
}

pub fn spawn_desktop_command(command_line: &str, working_dir: Option<&Path>) -> Result<(), String> {
    let raw_parts = split_desktop_exec_args(command_line);
    let mut env_pairs: Vec<(String, String)> = Vec::new();
    let mut idx = 0;
    if raw_parts.first().map(|s| s.as_str()) == Some("env") {
        idx = 1;
    }
    while idx < raw_parts.len() {
        if let Some((k, v)) = raw_parts[idx].split_once('=') {
            if !k.is_empty() && !k.contains('/') {
                env_pairs.push((k.to_string(), v.to_string()));
                idx += 1;
                continue;
            }
        }
        break;
    }
    let remaining = &raw_parts[idx..];
    let Some((exe, args)) = remaining.split_first() else {
        return Err("Comando de aplicación vacío".to_string());
    };

    let target_path_buf;
    let mut wrapped_target_bin: Option<&str> = None;
    let target_exe = if exe == "gnome-control-center" {
        "malus-de-settings"
    } else if let Some(wrapper) = crate::config::resolve_electron_ide_wrapper(exe) {
        wrapped_target_bin = Some(exe.as_str());
        target_path_buf = wrapper.to_string_lossy().to_string();
        &target_path_buf
    } else {
        exe.as_str()
    };

    let local_bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(target_exe)))
        .filter(|p| p.is_file());

    let mut command = if let Some(bin) = local_bin {
        std::process::Command::new(bin)
    } else {
        std::process::Command::new(target_exe)
    };
    command.args(args);
    if let Some(wd) = working_dir {
        command.current_dir(wd);
    }
    crate::config::apply_isolated_environment(&mut command);
    for (k, v) in env_pairs {
        command.env(k, v);
    }
    if let Some(orig_exe) = wrapped_target_bin {
        command.env("MALUS_IDE_BIN", orig_exe);
    }

    let mut child = command
        .spawn()
        .map_err(|e| format!("Error al ejecutar {}: {}", target_exe, e))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Ejecuta un archivo `.desktop` respetando wrappers de Malus DE, `Terminal=true` y `Path=`.
pub fn spawn_desktop_entry_path(path: &Path) -> Result<(), String> {
    if path
        .file_name()
        .is_some_and(|name| name == "io.mpv.Mpv.desktop")
    {
        if spawn_desktop_command(
            "flatpak run io.mpv.Mpv --gpu-context=wayland --player-operation-mode=pseudo-gui",
            None,
        )
        .is_ok()
        {
            return Ok(());
        }
    }

    let (wants_terminal, working_dir) = read_desktop_launch_metadata(path);
    let entry = parse_desktop_file_any(path)
        .ok_or_else(|| "No se pudo leer la entrada .desktop".to_string())?;
    if entry.exec.trim().is_empty() {
        return Err("Entrada .desktop sin comando Exec".to_string());
    }
    if wants_terminal {
        spawn_terminal_desktop_command(&entry.exec, working_dir.as_deref())
    } else {
        spawn_desktop_command(&entry.exec, working_dir.as_deref())
    }
}

/// La aplicación a la que pertenece una ventana, según su `app_id`: primero el lanzador que se llama
/// igual, y si no, el que lo tenga entre sus nombres. Lee disco: quien llame debe guardar el resultado.
pub fn application_for_window(app_id: &str) -> Option<DesktopAppEntry> {
    let app_id = app_id.trim();
    if app_id.is_empty() || app_id.contains('/') {
        return None;
    }
    let lower = app_id.to_lowercase();
    let same_name = application_dirs()
        .iter()
        .flat_map(|dir| [app_id, lower.as_str()].map(|id| dir.join(format!("{id}.desktop"))))
        .find_map(|path| parse_desktop_file_any(&path));
    same_name.or_else(|| {
        index_applications()
            .into_iter()
            .find(|app| app.matchers.iter().any(|m| m.eq_ignore_ascii_case(app_id)))
    })
}

/// La aplicación que dice llamarse `class` en su `StartupWMClass`: «Antigravity» es «Antigravity IDE». Lee disco.
pub fn application_for_wm_class(class: &str) -> Option<DesktopAppEntry> {
    application_for_wm_class_in(&application_dirs(), class)
}

fn application_for_wm_class_in(dirs: &[PathBuf], class: &str) -> Option<DesktopAppEntry> {
    let class = class.trim();
    if class.is_empty() {
        return None;
    }
    let says_so = |path: &PathBuf| {
        path.extension().is_some_and(|e| e == "desktop")
            && fs::read_to_string(path).is_ok_and(|raw| {
                raw.lines().filter_map(|l| l.strip_prefix("StartupWMClass=")).any(|c| c.trim().eq_ignore_ascii_case(class))
            })
    };
    dirs.iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten().map(|e| e.path()))
        .filter(says_so)
        .find_map(|path| parse_desktop_file_any(&path))
}

pub fn index_applications() -> Vec<DesktopAppEntry> {
    let mut apps = Vec::new();
    let dirs = application_dirs();
    let locale_keys = DesktopLocaleKeys::current();

    for dir in &dirs {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("desktop") {
                    if let Some(app) = parse_desktop_file_with_locale(&path, false, &locale_keys) {
                        apps.push(app);
                    }
                }
            }
        }
    }

    apps.sort_by_cached_key(|a| a.name.to_lowercase());
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

fn push_unique_path(dirs: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !dirs.contains(&candidate) {
        dirs.push(candidate);
    }
}

pub fn extra_icon_search_paths() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let xdg_data_dirs = std::env::var_os("XDG_DATA_DIRS");
    let mut dirs = icon_root_dirs_from(
        home.as_deref(),
        xdg_data_home.as_deref(),
        xdg_data_dirs.as_deref(),
    );
    if let Some(ref home) = home {
        push_unique_path(&mut dirs, home.join(".config/malus-de/icons"));
    }
    push_unique_path(&mut dirs, crate::paths::data_dir().join("icons"));
    push_unique_path(&mut dirs, PathBuf::from("/usr/share/malus-de/icons"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            push_unique_path(&mut dirs, parent.join("assets/icons"));
            push_unique_path(&mut dirs, parent.join("../../assets/icons"));
            push_unique_path(&mut dirs, parent.join("../../data/icons"));
        }
    }
    dirs
}

fn icon_root_dirs_from(
    home: Option<&Path>,
    xdg_data_home: Option<&Path>,
    xdg_data_dirs: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        push_unique_path(&mut dirs, home.join(".local/share/icons"));
        push_unique_path(
            &mut dirs,
            home.join(".local/share/flatpak/exports/share/icons"),
        );
        push_unique_path(&mut dirs, home.join(".icons"));
    }
    if let Some(data_home) = xdg_data_home.filter(|p| p.is_absolute()) {
        push_unique_path(&mut dirs, data_home.join("icons"));
    }

    let mut data_dirs: Vec<PathBuf> = xdg_data_dirs
        .filter(|d| !d.is_empty())
        .map(std::env::split_paths)
        .map(Iterator::collect)
        .unwrap_or_default();
    data_dirs.retain(|p| p.is_absolute());
    if data_dirs.is_empty() {
        data_dirs = vec![
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ];
    }
    for dir in data_dirs {
        push_unique_path(&mut dirs, dir.join("icons"));
    }
    push_unique_path(
        &mut dirs,
        PathBuf::from("/var/lib/flatpak/exports/share/icons"),
    );
    push_unique_path(&mut dirs, PathBuf::from("/usr/local/share/icons"));
    push_unique_path(&mut dirs, PathBuf::from("/usr/share/icons"));
    dirs
}

fn pixmap_dirs_from(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        push_unique_path(&mut dirs, home.join(".local/share/pixmaps"));
    }
    push_unique_path(&mut dirs, PathBuf::from("/usr/local/share/pixmaps"));
    push_unique_path(&mut dirs, PathBuf::from("/usr/share/pixmaps"));
    dirs
}

pub fn resolve_icon_file_path_in_dirs(
    icon_name: &str,
    icon_roots: &[PathBuf],
    pixmap_dirs: &[PathBuf],
    home: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = icon_name.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }

    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = home {
            let expanded = home.join(rest);
            if expanded.is_file() {
                return Some(expanded);
            }
        }
    }

    let direct = Path::new(trimmed);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }

    let has_raster_or_svg_ext = matches!(
        direct
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_lowercase())
            .as_deref(),
        Some("svg" | "png")
    );
    let stem = if has_raster_or_svg_ext {
        direct
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(trimmed)
    } else {
        trimmed
    };

    let subdirs: &[&str] = if stem.ends_with("-symbolic") {
        &[
            "symbolic/actions",
            "symbolic/apps",
            "symbolic/categories",
            "symbolic/devices",
            "symbolic/mimetypes",
            "symbolic/places",
            "symbolic/status",
            "actions/symbolic",
            "apps/symbolic",
            "categories/symbolic",
            "devices/symbolic",
            "mimetypes/symbolic",
            "places/symbolic",
            "status/symbolic",
            "scalable/apps",
            "scalable/categories",
            "scalable/places",
            "scalable/status",
        ]
    } else {
        &[
            "apps/scalable",
            "scalable/apps",
            "512x512/apps",
            "256x256/apps",
            "128x128/apps",
            "96x96/apps",
            "64x64/apps",
            "48x48/apps",
            "32x32/apps",
            "24x24/apps",
            "16x16/apps",
            "categories/32",
            "scalable/categories",
            "places/scalable",
            "scalable/places",
            "status/32",
            "scalable/status",
            "devices/scalable",
            "48x48/devices",
        ]
    };

    let themes = [
        "Malus-Dark",
        "Malus",
        "Colloid-Dark",
        "Colloid-Light",
        "Colloid",
        "hicolor",
        "Adwaita",
    ];
    for root in icon_roots {
        for theme in &themes {
            let theme_dir = root.join(theme);
            if !theme_dir.is_dir() {
                continue;
            }
            for sub in subdirs {
                let sub_dir = theme_dir.join(sub);
                if has_raster_or_svg_ext {
                    let candidate = sub_dir.join(trimmed);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
                for ext in ["svg", "png"] {
                    let candidate = sub_dir.join(format!("{stem}.{ext}"));
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }

    for pixmap_dir in pixmap_dirs {
        if has_raster_or_svg_ext {
            let candidate = pixmap_dir.join(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for ext in ["svg", "png"] {
            let candidate = pixmap_dir.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

const MAX_ICON_PATH_CACHE_ENTRIES: usize = 2048;

static ICON_PATH_CACHE: OnceLock<Mutex<HashMap<String, Option<PathBuf>>>> = OnceLock::new();

/// Limpia la caché en memoria de rutas de iconos resueltas (p. ej. tras cambiar de tema).
pub fn invalidate_icon_path_cache() {
    if let Some(lock) = ICON_PATH_CACHE.get() {
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clear();
    }
}

struct CachedIconSearchRoots {
    home: Option<PathBuf>,
    icon_roots: Vec<PathBuf>,
    pixmap_dirs: Vec<PathBuf>,
}

fn cached_icon_search_roots() -> &'static CachedIconSearchRoots {
    static ROOTS: OnceLock<CachedIconSearchRoots> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let icon_roots = extra_icon_search_paths()
            .into_iter()
            .filter(|d| d.is_dir())
            .collect();
        let pixmap_dirs = pixmap_dirs_from(home.as_deref())
            .into_iter()
            .filter(|d| d.is_dir())
            .collect();
        CachedIconSearchRoots {
            home,
            icon_roots,
            pixmap_dirs,
        }
    })
}

/// Resuelve el archivo de icono (`.svg` o `.png`) para un nombre de icono de `.desktop`.
/// Usa caché en memoria (positivo y negativo) para evitar cientos de `stat()` por consulta.
pub fn resolve_icon_file_path(icon_name: &str) -> Option<PathBuf> {
    let trimmed = icon_name.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return None;
    }

    let lock = ICON_PATH_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    {
        let guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(hit) = guard.get(trimmed) {
            return hit.clone();
        }
    }

    let roots = cached_icon_search_roots();
    let resolved = resolve_icon_file_path_in_dirs(
        trimmed,
        &roots.icon_roots,
        &roots.pixmap_dirs,
        roots.home.as_deref(),
    );

    let mut guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.len() >= MAX_ICON_PATH_CACHE_ENTRIES {
        guard.clear();
    }
    guard.insert(trimmed.to_string(), resolved.clone());
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_found_by_the_name_its_windows_use() {
        let dir = std::env::temp_dir().join(format!("malus-wmclass-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("editor-ide.desktop"),
            "[Desktop Entry]\nType=Application\nName=Editor IDE\nExec=true\nIcon=editor\nStartupWMClass=Editor\n",
        )
        .unwrap();
        let find = |class: &str| application_for_wm_class_in(std::slice::from_ref(&dir), class).map(|app| app.name);
        assert_eq!(find("editor").as_deref(), Some("Editor IDE"));
        assert_eq!(find("edit"), None);
        assert_eq!(find(" "), None);
        fs::remove_file(dir.join("editor-ide.desktop")).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn application_dirs_include_xdg_and_flatpak_exports() {
        let home = Path::new("/home/test");
        let data_dirs = std::env::join_paths([
            "/opt/apps/share",
            "/usr/share",
            "/var/lib/flatpak/exports/share",
        ])
        .unwrap();
        let dirs = application_dirs_from(
            Some(home),
            Some(Path::new("/home/test/.data")),
            Some(data_dirs.as_os_str()),
        );

        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/home/test/.data/applications"),
                PathBuf::from("/home/test/.local/share/flatpak/exports/share/applications"),
                PathBuf::from("/opt/apps/share/applications"),
                PathBuf::from("/usr/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
            ]
        );
    }

    #[test]
    fn parse_desktop_file_respects_nodisplay_and_builds_dock_app() {
        let temp_dir = std::env::temp_dir().join("malus_common_apps_test");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let visible_path = temp_dir.join("org.example.Demo.desktop");
        fs::write(
            &visible_path,
            "[Desktop Entry]\nType=Application\nName=Demo App\nExec=/usr/bin/demo --flag %U\nIcon=demo-icon\nComment=Sample\n",
        )
        .unwrap();

        let hidden_path = temp_dir.join("hidden.desktop");
        fs::write(
            &hidden_path,
            "[Desktop Entry]\nType=Application\nName=Hidden Helper\nExec=/usr/bin/helper\nNoDisplay=true\n",
        )
        .unwrap();

        assert!(parse_desktop_file(&hidden_path).is_none());
        let entry = parse_desktop_file(&visible_path).expect("visible desktop entry");
        assert_eq!(entry.name, "Demo App");
        assert_eq!(entry.exec, "/usr/bin/demo --flag");
        assert_eq!(entry.icon, "demo-icon");

        // Un .desktop fuera de las carpetas de aplicaciones y sin marca de confianza debe
        // rechazarse al intentar anclarlo al Dock (ADR 0024, M5).
        assert!(desktop_file_to_dock_app(&visible_path).is_none());

        let dock_app = entry.to_dock_app();
        assert_eq!(dock_app.name, "Demo App");
        assert_eq!(dock_app.command, "/usr/bin/demo --flag");
        assert_eq!(dock_app.icon, "demo-icon");
        assert!(dock_app.matchers.iter().any(|m| m == "org.example.Demo"));
        assert!(dock_app.matchers.iter().any(|m| m == "demo"));

        assert_eq!(
            super::clean_exec_line("/usr/bin/flatpak run --file-forwarding io.mpv.Mpv @@u %U @@"),
            "/usr/bin/flatpak run --file-forwarding io.mpv.Mpv"
        );
        assert!(super::is_application_desktop_file(Path::new(
            "/usr/share/applications/org.example.Demo.desktop"
        )));
        assert!(!super::is_application_desktop_file(Path::new(
            "/home/user/Escritorio/org.example.Demo.desktop"
        )));
        assert!(!super::is_application_desktop_file(Path::new(
            "/usr/share/applications/not-desktop.txt"
        )));

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn resolve_icon_file_path_finds_hicolor_flatpak_and_pixmap_icons() {
        let temp_dir = std::env::temp_dir().join("malus_common_icon_resolve_test");
        let _ = fs::remove_dir_all(&temp_dir);

        let flatpak_icons = temp_dir.join("flatpak/icons");
        let hicolor_svg = flatpak_icons.join("hicolor/scalable/apps");
        let pixmaps = temp_dir.join("pixmaps");
        fs::create_dir_all(&hicolor_svg).unwrap();
        fs::create_dir_all(&pixmaps).unwrap();

        let svg_icon = hicolor_svg.join("org.example.Flatpak.svg");
        let png_pixmap = pixmaps.join("vscode.png");
        fs::write(&svg_icon, b"<svg/>").unwrap();
        fs::write(&png_pixmap, b"png").unwrap();

        assert_eq!(
            resolve_icon_file_path_in_dirs(
                "org.example.Flatpak",
                &[flatpak_icons.clone()],
                &[pixmaps.clone()],
                None,
            ),
            Some(svg_icon)
        );
        assert_eq!(
            resolve_icon_file_path_in_dirs(
                "vscode",
                &[flatpak_icons.clone()],
                &[pixmaps.clone()],
                None,
            ),
            Some(png_pixmap.clone())
        );
        assert_eq!(
            resolve_icon_file_path_in_dirs("vscode.png", &[flatpak_icons], &[pixmaps], None,),
            Some(png_pixmap)
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn resolve_icon_file_path_prefers_malus_and_colloid_themes() {
        let temp_dir = std::env::temp_dir().join("malus_common_colloid_resolve_test");
        let _ = fs::remove_dir_all(&temp_dir);

        let malus_symbolic = temp_dir.join("Malus-Dark/symbolic/actions");
        let colloid_apps = temp_dir.join("Colloid-Dark/apps/scalable");
        let adwaita_apps = temp_dir.join("Adwaita/scalable/apps");
        fs::create_dir_all(&malus_symbolic).unwrap();
        fs::create_dir_all(&colloid_apps).unwrap();
        fs::create_dir_all(&adwaita_apps).unwrap();

        let sym_path = malus_symbolic.join("go-previous-symbolic.svg");
        let app_colloid = colloid_apps.join("firefox.svg");
        let app_adwaita = adwaita_apps.join("firefox.svg");
        fs::write(&sym_path, b"<svg/>").unwrap();
        fs::write(&app_colloid, b"<svg/>").unwrap();
        fs::write(&app_adwaita, b"<svg/>").unwrap();

        assert_eq!(
            resolve_icon_file_path_in_dirs("go-previous-symbolic", &[temp_dir.clone()], &[], None,),
            Some(sym_path)
        );
        assert_eq!(
            resolve_icon_file_path_in_dirs("firefox", &[temp_dir.clone()], &[], None),
            Some(app_colloid)
        );

        let _ = fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn desktop_trust_follows_real_path_owner_exec_bit_and_mark() {
        use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

        let root = std::env::temp_dir().join(format!("malus_desktop_trust_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let apps = root.join("share/applications");
        let downloads = root.join("Descargas");
        fs::create_dir_all(&apps).unwrap();
        fs::create_dir_all(&downloads).unwrap();
        let app_dirs = vec![apps.clone()];
        let entry = "[Desktop Entry]\nType=Application\nName=Factura.pdf\nExec=/bin/true\n";
        let uid = fs::metadata(&root).unwrap().uid();

        // En una carpeta de aplicaciones, y un enlace del Escritorio hacia ella.
        let system = apps.join("org.example.App.desktop");
        fs::write(&system, entry).unwrap();
        assert_eq!(classify_desktop_trust(&system, &app_dirs, uid, false), DesktopTrust::System);
        let shortcut = downloads.join("acceso.desktop");
        symlink(&system, &shortcut).unwrap();
        assert_eq!(classify_desktop_trust(&shortcut, &app_dirs, uid, false), DesktopTrust::System);

        // Descargado: sin permiso de ejecución ni marca, no basta con uno de los dos.
        let foreign = downloads.join("Factura.pdf.desktop");
        fs::write(&foreign, entry).unwrap();
        assert_eq!(classify_desktop_trust(&foreign, &app_dirs, uid, true), DesktopTrust::Untrusted);
        fs::set_permissions(&foreign, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(classify_desktop_trust(&foreign, &app_dirs, uid, false), DesktopTrust::Untrusted);
        assert_eq!(classify_desktop_trust(&foreign, &app_dirs, uid, true), DesktopTrust::Trusted);
        // De otro usuario, aunque lleve la marca.
        assert_eq!(classify_desktop_trust(&foreign, &app_dirs, uid + 1, true), DesktopTrust::Untrusted);

        // Un enlace dentro de la carpeta de aplicaciones que apunta a Descargas no es del sistema.
        let planted = apps.join("planted.desktop");
        symlink(&foreign, &planted).unwrap();
        assert_eq!(classify_desktop_trust(&planted, &app_dirs, uid, false), DesktopTrust::Untrusted);

        // Otra extensión o un archivo que no existe.
        let script = downloads.join("factura.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        assert_eq!(classify_desktop_trust(&script, &app_dirs, uid, true), DesktopTrust::Untrusted);
        assert_eq!(
            classify_desktop_trust(&downloads.join("no.desktop"), &app_dirs, uid, true),
            DesktopTrust::Untrusted
        );

        // Anclar un .desktop no confiable al Dock debe rechazarse (ADR 0024, M5).
        let untrusted = downloads.join("evil-drop.desktop");
        fs::write(&untrusted, entry).unwrap();
        assert!(desktop_file_to_dock_app(&untrusted).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    /// Glifos `"…-symbolic"` que nombra el código de `dir`.
    fn glyphs_used_in(dir: &Path, out: &mut std::collections::BTreeSet<String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                glyphs_used_in(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = fs::read_to_string(&path).unwrap();
                let names = source.split('"').filter(|s| s.len() > "-symbolic".len() && s.ends_with("-symbolic"));
                out.extend(names.filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).map(String::from));
            }
        }
    }

    #[test]
    fn every_glyph_we_use_is_from_phosphor() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut used = std::collections::BTreeSet::new();
        for krate in fs::read_dir(root.join("crates")).unwrap().flatten() {
            let src = krate.path().join("src");
            if src.is_dir() {
                glyphs_used_in(&src, &mut used);
            }
        }
        // Nombre inventado de una prueba de Branches.
        used.remove("unknown-symbolic");
        assert!(used.len() > 150, "{}", used.len());

        for theme in ["Malus", "Malus-Dark"] {
            // Por nombre: si en alguna carpeta hay otro dibujo, GTK puede elegirlo según el tamaño.
            let mut phosphor: std::collections::HashMap<String, bool> = Default::default();
            for context in fs::read_dir(root.join("assets/icons").join(theme)).unwrap().flatten() {
                for folder in fs::read_dir(context.path()).into_iter().flatten().flatten() {
                    for icon in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
                        let file = icon.file_name().to_string_lossy().into_owned();
                        let Some(name) = file.strip_suffix(".svg").filter(|n| used.contains(*n)) else { continue };
                        let svg = fs::read_to_string(icon.path()).unwrap_or_default();
                        *phosphor.entry(name.to_string()).or_insert(true) &= svg.contains("viewBox=\"0 0 256 256\"");
                    }
                }
            }
            let wrong: Vec<_> = used.iter().filter(|n| phosphor.get(*n) != Some(&true)).collect();
            assert!(wrong.is_empty(), "{theme}: añádelos a scripts/phosphor-icons.py: {wrong:?}");
        }
    }
}

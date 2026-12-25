//! Descubrimiento de usuarios humanos, avatares y sesiones Wayland disponibles
//! para el modo greeter de `malus-de-session-lock`.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginUser {
    pub username: String,
    pub display_name: String,
    pub home: PathBuf,
    pub avatar_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaylandSessionEntry {
    pub id: String,
    pub name: String,
    pub exec_cmd: Vec<String>,
    pub desktop_names: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GreeterLastState {
    pub last_user: Option<String>,
    pub last_session_id: Option<String>,
}

fn greeter_state_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    paths.push(PathBuf::from(malus_de_common::config::GREETER_CACHE_DIR).join("state.json"));
    if let Ok(state_home) = std::env::var("XDG_STATE_HOME") {
        if !state_home.trim().is_empty() {
            paths.push(PathBuf::from(state_home).join("malus-de-greeter.json"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            paths.push(PathBuf::from(home).join(".local/state/malus-de-greeter.json"));
        }
    }
    paths
}

pub fn load_greeter_last_state() -> GreeterLastState {
    for path in greeter_state_paths() {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<GreeterLastState>(&raw) {
                return parsed;
            }
        }
    }
    GreeterLastState::default()
}

pub fn save_greeter_last_state(state: &GreeterLastState) {
    let Ok(payload) = serde_json::to_string_pretty(state) else {
        return;
    };
    for path in greeter_state_paths() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&path, &payload).is_ok() {
            break;
        }
    }
}

/// Parsea `/etc/passwd` extrayendo usuarios humanos con shell interactivo válido (`UID >= 1000`).
pub fn parse_passwd_human_users(passwd_raw: &str) -> Vec<LoginUser> {
    let mut users = Vec::new();
    let mut seen = HashSet::new();
    for line in passwd_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() < 7 {
            continue;
        }
        let username = parts[0].trim();
        let Ok(uid) = parts[2].trim().parse::<u32>() else {
            continue;
        };
        let gecos = parts[4].trim();
        let home = PathBuf::from(parts[5].trim());
        let shell = parts[6].trim();

        if uid < 1000 || uid >= 65534 || username.is_empty() {
            continue;
        }
        if matches!(username, "nobody" | "nfsnobody" | "greeter" | "gdm" | "sddm") {
            continue;
        }
        if shell.ends_with("nologin")
            || shell.ends_with("/false")
            || shell.ends_with("/sync")
            || shell.ends_with("/halt")
            || shell.ends_with("/shutdown")
            || shell.is_empty()
        {
            continue;
        }
        if !seen.insert(username.to_string()) {
            continue;
        }

        let display_name = gecos
            .split(',')
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(username)
            .to_string();

        let avatar_path = resolve_user_avatar_path(username, &home);
        users.push(LoginUser {
            username: username.to_string(),
            display_name,
            home,
            avatar_path,
        });
    }
    users.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| a.username.cmp(&b.username))
    });
    users
}

pub fn resolve_user_avatar_path(username: &str, home: &Path) -> Option<PathBuf> {
    let cache_dir = Path::new(malus_de_common::config::GREETER_CACHE_DIR);
    let candidates = [
        PathBuf::from("/var/lib/AccountsService/icons").join(username),
        cache_dir.join(format!("avatar-{username}.png")),
        cache_dir.join(format!("avatar-{username}.jpg")),
        cache_dir.join(format!("avatar-{username}.webp")),
        home.join(".face"),
        home.join(".face.icon"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Descubre usuarios humanos disponibles para iniciar sesión.
pub fn discover_login_users() -> Vec<LoginUser> {
    let raw = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut users = parse_passwd_human_users(&raw);

    // Respaldo: si no se detectó ninguno (p. ej. entorno contenedor), usar el usuario actual
    if users.is_empty() {
        let fallback_user = crate::auth::current_username();
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/"));
        users.push(LoginUser {
            avatar_path: resolve_user_avatar_path(&fallback_user, &home),
            display_name: fallback_user.clone(),
            username: fallback_user,
            home,
        });
    }

    users
}

/// Divide un campo `Exec=` de un archivo `.desktop` respetando comillas simples/dobles
/// y omitiendo placeholders (`%u`, `%f`, etc.).
pub fn split_desktop_exec(raw: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in raw.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if c.is_whitespace() && !in_single && !in_double => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }

    args.into_iter()
        .filter(|tok| !(tok.len() == 2 && tok.starts_with('%')))
        .collect()
}

/// Parsea el contenido de un archivo `.desktop` de `wayland-sessions`.
pub fn parse_wayland_session_desktop(id: &str, raw: &str) -> Option<WaylandSessionEntry> {
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut exec_raw: Option<String> = None;
    let mut try_exec: Option<String> = None;
    let mut desktop_names: Option<String> = None;
    let mut hidden = false;
    let mut no_display = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_entry = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Name" if name.is_none() => name = Some(val.to_string()),
            "Exec" => exec_raw = Some(val.to_string()),
            "TryExec" => try_exec = Some(val.to_string()),
            "DesktopNames" => desktop_names = Some(val.to_string()),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if hidden || no_display {
        return None;
    }
    if let Some(ref check) = try_exec {
        if check.starts_with('/') && !Path::new(check).exists() {
            return None;
        }
    }
    let exec_cmd = split_desktop_exec(exec_raw.as_deref()?);
    if exec_cmd.is_empty() {
        return None;
    }
    Some(WaylandSessionEntry {
        id: id.to_string(),
        name: name.unwrap_or_else(|| id.to_string()),
        exec_cmd,
        desktop_names,
    })
}

/// Lanzador de la sesión de Malus instalada.
pub fn malus_session_command() -> String {
    let path = malus_de_common::paths::bin_dir().join("malus-session");
    path.to_string_lossy().into_owned()
}

/// Descubre sesiones Wayland instaladas en `/usr/local/share/wayland-sessions`,
/// `/usr/share/wayland-sessions` y las demás carpetas de `XDG_DATA_DIRS`, dejando **Malus DE** siempre en primer lugar.
pub fn discover_wayland_sessions() -> Vec<WaylandSessionEntry> {
    let dirs = ["/usr/local/share", "/usr/share"]
        .map(PathBuf::from)
        .into_iter()
        .chain(malus_de_common::paths::other_data_dirs())
        .map(|dir| dir.join("wayland-sessions"));
    let mut sessions = Vec::new();
    let mut seen_ids = HashSet::new();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !seen_ids.insert(stem.to_string()) {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&path) {
                if let Some(parsed) = parse_wayland_session_desktop(stem, &raw) {
                    sessions.push(parsed);
                }
            }
        }
    }

    if sessions.is_empty() {
        sessions.push(WaylandSessionEntry {
            id: "malus".to_string(),
            name: "Malus DE".to_string(),
            exec_cmd: vec![malus_session_command()],
            desktop_names: Some("Malus;GNOME;".to_string()),
        });
    }

    sessions.sort_by(|a, b| {
        let a_is_malus = a.id.eq_ignore_ascii_case("malus")
            || a.name.to_ascii_lowercase().contains("malus");
        let b_is_malus = b.id.eq_ignore_ascii_case("malus")
            || b.name.to_ascii_lowercase().contains("malus");
        b_is_malus
            .cmp(&a_is_malus)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    sessions
}

/// Construye las variables de entorno recomendadas para pasar en `StartSession` a `greetd`.
pub fn build_session_env(session: &WaylandSessionEntry) -> Vec<String> {
    let mut env = vec![
        "XDG_SESSION_TYPE=wayland".to_string(),
        format!("XDG_SESSION_DESKTOP={}", session.id),
    ];
    if let Some(ref names) = session.desktop_names {
        let clean = names.trim().trim_end_matches(';').replace(';', ":");
        if !clean.is_empty() {
            env.push(format!("XDG_CURRENT_DESKTOP={clean}"));
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_human_interactive_users_from_passwd() {
        let raw = "\
root:x:0:0:root:/root:/bin/bash
greeter:x:978:978:greetd greeter:/var/lib/greetd:/sbin/nologin
nobody:x:65534:65534:Kernel Overflow User:/:/sbin/nologin
cristian:x:1000:1000:Cristian Graciano,,,:/home/cristian:/bin/bash
ana:x:1001:1001:Ana Lopez:/home/ana:/usr/bin/zsh
svc:x:1002:1002:Service:/var/empty:/usr/sbin/nologin
";
        let users = parse_passwd_human_users(raw);
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].username, "ana");
        assert_eq!(users[0].display_name, "Ana Lopez");
        assert_eq!(users[1].username, "cristian");
        assert_eq!(users[1].display_name, "Cristian Graciano");
    }

    #[test]
    fn parses_wayland_desktop_entry_and_builds_env() {
        let desktop = "\
[Desktop Entry]
Name=Malus DE
Comment=macOS-inspired Wayland Desktop Environment
Exec=/usr/local/bin/malus-session
Type=Application
DesktopNames=Malus;GNOME;
";
        let entry = parse_wayland_session_desktop("malus", desktop).unwrap();
        assert_eq!(entry.name, "Malus DE");
        assert_eq!(entry.exec_cmd, vec!["/usr/local/bin/malus-session"]);
        let env = build_session_env(&entry);
        assert!(env.contains(&"XDG_SESSION_TYPE=wayland".to_string()));
        assert!(env.contains(&"XDG_CURRENT_DESKTOP=Malus:GNOME".to_string()));
    }
}

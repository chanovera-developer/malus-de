//! Apps que han puesto un icono en la barra de menús (`~/.config/malus-de/menubar-apps.toml`). La barra
//! apunta las que van apareciendo y Ajustes elige cuáles se dejan ver («Permitir en la barra de menús»).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuBarApp {
    pub name: String,
    /// Nombre de icono del tema o ruta; vacío si no se conoce.
    pub icon: String,
    pub allowed: bool,
}

impl Default for MenuBarApp {
    fn default() -> Self {
        Self { name: String::new(), icon: String::new(), allowed: true }
    }
}

/// Las apps conocidas, por identidad (la de Flatpak, el ejecutable o la que da su icono).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuBarApps {
    pub apps: BTreeMap<String, MenuBarApp>,
}

impl MenuBarApps {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/menubar-apps.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::config_path())
            .ok()
            .and_then(|content| toml::from_str(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string_pretty(self).map_err(std::io::Error::other)?)
    }

    /// Las que no se conocen se dejan ver.
    pub fn is_allowed(&self, id: &str) -> bool {
        self.apps.get(id).is_none_or(|app| app.allowed)
    }
}

/// Identidad de la app que dirige el proceso `pid`: la de Flatpak o Snap, o su ejecutable. `None` si es
/// un intérprete, que no dice de qué app se trata.
pub fn app_id_of_process(pid: u32) -> Option<String> {
    let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
    sandbox_app_id(&cgroup).or_else(|| {
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        executable_app_id(&exe.file_name()?.to_string_lossy())
    })
}

fn sandbox_app_id(cgroup: &str) -> Option<String> {
    cgroup.lines().find_map(|line| {
        let unit = line.rsplit('/').next()?;
        if let Some(rest) = unit.strip_prefix("app-flatpak-") {
            // app-flatpak-<id>-<número>.scope; en el id, systemd escribe los guiones como `\x2d`.
            return Some(rest.rsplit_once('-')?.0.replace("\\x2d", "-"));
        }
        unit.strip_prefix("snap.")?.split('.').next().map(str::to_string)
    })
    .filter(|id| !id.is_empty())
}

fn executable_app_id(name: &str) -> Option<String> {
    const INTERPRETERS: [&str; 9] =
        ["python", "node", "electron", "java", "perl", "ruby", "gjs", "bash", "mono"];
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    let generic = INTERPRETERS.iter().any(|i| {
        name.strip_prefix(i).is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-'))
    });
    // `xembedsniproxy` publica los iconos antiguos de otras apps.
    (!name.is_empty() && !generic && name != "xembedsniproxy").then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_are_identified_by_their_sandbox_or_executable() {
        let flatpak = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-com.example.Chat\\x2dBeta-123456.scope\n";
        assert_eq!(sandbox_app_id(flatpak).as_deref(), Some("com.example.Chat-Beta"));
        assert_eq!(
            sandbox_app_id("0::/user.slice/snap.chat.chat-1a2b.scope").as_deref(),
            Some("chat")
        );
        assert_eq!(sandbox_app_id("0::/user.slice/session-2.scope"), None);
        assert_eq!(executable_app_id("localsend_app").as_deref(), Some("localsend_app"));
        assert_eq!(executable_app_id("chat (deleted)").as_deref(), Some("chat"));
        assert_eq!(executable_app_id("python3.14"), None);
        assert_eq!(executable_app_id("electron37"), None);
    }

    #[test]
    fn unknown_apps_are_allowed_and_the_choice_survives_a_round_trip() {
        let mut apps = MenuBarApps::default();
        assert!(apps.is_allowed("chat"));
        apps.apps.insert(
            "com.example.Chat".into(),
            MenuBarApp { name: "Chat".into(), icon: "chat".into(), allowed: false },
        );
        let back: MenuBarApps = toml::from_str(&toml::to_string_pretty(&apps).unwrap()).unwrap();
        assert_eq!(back, apps);
        assert!(!back.is_allowed("com.example.Chat"));
    }
}

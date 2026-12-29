//! Lo que Malus sabe del uso de la cámara, el micrófono y el sonido del equipo, y lo que hace cumplir.
//!
//! La barra apunta aquí qué app usó cada cosa y cuándo (`privacy-usage.toml`, en la carpeta de estado):
//! es la lista que enseña Ajustes. No sale del equipo.

use crate::config::PrivacyConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sensor {
    Camera,
    Microphone,
    SystemAudio,
}

/// Lo que se recuerda de una app. Las fechas son segundos desde 1970; 0 es nunca.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppUse {
    pub name: String,
    pub icon: String,
    pub camera: u64,
    pub microphone: u64,
    pub system_audio: u64,
    /// Malus la silenció. El servidor de sonido lo recuerda para la próxima vez que grabe, así que
    /// hay que deshacerlo entonces si ya se ha permitido.
    pub muted: bool,
}

impl AppUse {
    pub fn last(&self, sensor: Sensor) -> u64 {
        match sensor {
            Sensor::Camera => self.camera,
            Sensor::Microphone => self.microphone,
            Sensor::SystemAudio => self.system_audio,
        }
    }

    pub fn used(&mut self, sensor: Sensor, at: u64) {
        *match sensor {
            Sensor::Camera => &mut self.camera,
            Sensor::Microphone => &mut self.microphone,
            Sensor::SystemAudio => &mut self.system_audio,
        } = at;
    }
}

/// Las apps por su clave ([`app_key`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Usage(pub BTreeMap<String, AppUse>);

impl Usage {
    fn path() -> Option<PathBuf> {
        Some(crate::housekeeping::state_dir()?.join("privacy-usage.toml"))
    }

    pub fn load() -> Self {
        let text = Self::path().and_then(|path| std::fs::read_to_string(path).ok());
        text.and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        crate::config::write_file_atomic_if_changed(&path, &text).map(drop)
    }
}

/// Con el que graban las capturas y las notas de voz de Malus. Las pide quien usa el equipo, así que no
/// salen en las listas ni se silencian.
pub const OWN_NAME: &str = "Malus DE";

/// Con qué se reconoce una app entre un uso y otro: su lanzador o, si no tiene, el nombre que da.
pub fn app_key(desktop_file: Option<&std::path::Path>, name: &str) -> String {
    let id = desktop_file.and_then(|path| path.file_stem()).and_then(|stem| stem.to_str());
    id.unwrap_or(name).trim().to_lowercase()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Si el modo hermético está activado. Para sitios que lo preguntan a menudo: lee el archivo como
/// mucho una vez por segundo.
pub fn lockdown() -> bool {
    static LAST: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    match *last {
        Some((at, on)) if at.elapsed() < Duration::from_secs(1) => on,
        _ => {
            let on = PrivacyConfig::load().lockdown_mode;
            *last = Some((Instant::now(), on));
            on
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppAccess;
    use std::path::Path;

    #[test]
    fn undecided_apps_are_only_blocked_in_lockdown() {
        let mut access = AppAccess::default();
        assert!(access.allows("zoom", false));
        assert!(!access.allows("zoom", true));
        access.set("zoom", true);
        assert!(access.allows("zoom", true));
        access.set("zoom", false);
        assert!(!access.allows("zoom", false));
        assert_eq!((access.allowed.len(), access.blocked.len()), (0, 1));
    }

    #[test]
    fn usage_survives_the_file() {
        let mut usage = Usage::default();
        let app = usage.0.entry("org.demo.app".into()).or_default();
        app.name = "Demo".into();
        app.used(Sensor::Microphone, 12);
        assert_eq!((app.last(Sensor::Microphone), app.last(Sensor::Camera)), (12, 0));
        let text = toml::to_string(&usage).unwrap();
        assert_eq!(toml::from_str::<Usage>(&text).unwrap(), usage);
    }

    #[test]
    fn the_key_is_the_launcher_or_the_name() {
        assert_eq!(app_key(Some(Path::new("/usr/share/applications/Org.Demo.App.desktop")), "Demo"), "org.demo.app");
        assert_eq!(app_key(None, "Grabadora inventada"), "grabadora inventada");
    }
}

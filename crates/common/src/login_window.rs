//! Lo que enseña la ventana de inicio de sesión de Malus. Es de todo el equipo: la escribe
//! `scripts/malus-de-login-window.sh` como root y la leen esa ventana, el compositor que la sostiene y Ajustes.

use crate::config::LoginWindowMode;
use std::path::Path;

const FILE: &str = "/var/lib/malus-de/login-window";
const GREETD: &str = "/etc/greetd/config.toml";

/// Las ayudas de accesibilidad de esa ventana, en el orden en que se ofrecen, con el nombre que llevan en el
/// archivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aid {
    ScreenReader,
    Zoom,
    Keyboard,
    StickyKeys,
    SlowKeys,
    MouseKeys,
}

impl Aid {
    pub const ALL: [Self; 6] =
        [Self::ScreenReader, Self::Zoom, Self::Keyboard, Self::StickyKeys, Self::SlowKeys, Self::MouseKeys];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ScreenReader => "reader",
            Self::Zoom => "zoom",
            Self::Keyboard => "keyboard",
            Self::StickyKeys => "sticky",
            Self::SlowKeys => "slow",
            Self::MouseKeys => "mouse",
        }
    }

    /// Clave de su nombre a la vista.
    pub const fn title_key(self) -> &'static str {
        match self {
            Self::ScreenReader => "aids.reader",
            Self::Zoom => "aids.zoom",
            Self::Keyboard => "aids.keyboard",
            Self::StickyKeys => "aids.sticky",
            Self::SlowKeys => "aids.slow",
            Self::MouseKeys => "aids.mouse",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginWindow {
    pub mode: LoginWindowMode,
    pub power_buttons: bool,
    pub message: Option<String>,
    pub aids: Vec<Aid>,
}

impl Default for LoginWindow {
    fn default() -> Self {
        Self { mode: LoginWindowMode::UserList, power_buttons: true, message: None, aids: Vec::new() }
    }
}

impl LoginWindow {
    pub fn load() -> Self {
        std::fs::read_to_string(FILE).map(|raw| Self::parse(&raw)).unwrap_or_default()
    }

    pub fn has(&self, aid: Aid) -> bool {
        self.aids.contains(&aid)
    }

    /// Una línea `clave=valor` por ajuste; lo que falta o no se entiende se queda como venía de fábrica.
    fn parse(raw: &str) -> Self {
        let mut found = Self::default();
        for (key, value) in raw.lines().filter_map(|line| line.split_once('=')) {
            match key {
                "mode" if value == "name" => found.mode = LoginWindowMode::NameAndPassword,
                "power" => found.power_buttons = value != "off",
                "message" => found.message = Some(value.trim().to_string()).filter(|text| !text.is_empty()),
                "aids" => found.aids = Aid::ALL.into_iter().filter(|a| value.split(',').any(|n| n == a.name())).collect(),
                _ => {}
            }
        }
        found
    }
}

/// Si el equipo arranca en la ventana de inicio de sesión de Malus, la única que hace caso de estos ajustes.
/// En NixOS greetd no usa `/etc/greetd`, pero su módulo crea la carpeta de la ventana.
pub fn is_ours() -> bool {
    match std::fs::read_to_string(GREETD) {
        Ok(config) => config.contains("malus-greeter"),
        Err(_) => Path::new(crate::config::GREETER_CACHE_DIR).is_dir() && Path::new("/etc/NIXOS").exists(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_script_writes_and_ignores_the_rest() {
        let found = LoginWindow::parse("mode=name\npower=off\nmessage= Si lo encuentras: a=b \naids=mouse,zoom,otra\nx\n");
        assert_eq!(found.mode, LoginWindowMode::NameAndPassword);
        assert!(!found.power_buttons);
        assert_eq!(found.message.as_deref(), Some("Si lo encuentras: a=b"));
        assert_eq!(found.aids, [Aid::Zoom, Aid::MouseKeys]);
        assert_eq!(LoginWindow::parse("mode=raro\nmessage=\naids=none\n"), LoginWindow::default());
    }
}

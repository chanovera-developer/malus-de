//! Atajos de teclado del entorno: qué acciones hay, su combinación de fábrica y los cambios de
//! cada persona (`~/.config/malus-de/shortcuts.toml`). Los lee el compositor y los edita Ajustes.

use crate::config::write_file_atomic_if_changed;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Una combinación: modificadores y el nombre XKB de una tecla sin modificar (`3`, `space`, `F5`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Combo {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    pub key: String,
}

impl Combo {
    /// Una tecla de texto sin más modificador que ⇧ no puede ser un atajo: no se podría escribir.
    pub fn is_usable(&self) -> bool {
        if self.key.is_empty() {
            return false;
        }
        self.ctrl || self.alt || self.logo || is_function_key(&self.key) || is_special_key(&self.key)
    }

    /// Como en los menús de macOS: `⌃⌥⇧⌘` y la tecla.
    pub fn symbols(&self) -> String {
        let mut out = String::new();
        for (on, symbol) in [(self.ctrl, "⌃"), (self.alt, "⌥"), (self.shift, "⇧"), (self.logo, "⌘")] {
            if on {
                out.push_str(symbol);
            }
        }
        out.push_str(&key_label(&self.key));
        out
    }

    /// Con los nombres de las teclas de un teclado de PC: `Ctrl + Mayús + 3`.
    pub fn spelled_out(&self) -> String {
        let t = crate::i18n::t;
        let mut parts: Vec<String> = [
            (self.ctrl, "shortcuts.key_ctrl"),
            (self.alt, "shortcuts.key_alt"),
            (self.shift, "shortcuts.key_shift"),
            (self.logo, "shortcuts.key_super"),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, key)| t(key).to_string())
        .collect();
        parts.push(key_label(&self.key));
        parts.join(" + ")
    }
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (on, name) in [(self.ctrl, "ctrl"), (self.alt, "alt"), (self.shift, "shift"), (self.logo, "super")] {
            if on {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key)
    }
}

impl FromStr for Combo {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, ()> {
        let mut combo = Self::default();
        let mut parts = text.trim().split('+').map(str::trim).peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                combo.key = part.to_string();
                break;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => combo.ctrl = true,
                "alt" => combo.alt = true,
                "shift" => combo.shift = true,
                "super" | "logo" => combo.logo = true,
                _ => return Err(()),
            }
        }
        if combo.key.is_empty() { Err(()) } else { Ok(combo) }
    }
}

impl Serialize for Combo {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Combo {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse()
            .map_err(|()| serde::de::Error::custom(format!("combinación de teclas no válida: «{text}»")))
    }
}

pub fn is_function_key(key: &str) -> bool {
    key.strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=35).contains(&n))
}

/// Teclas que no escriben nada y tampoco hacen falta para moverse por un texto.
fn is_special_key(key: &str) -> bool {
    key.starts_with("XF86") || matches!(key, "Print" | "Pause" | "Scroll_Lock" | "Menu")
}

/// Cómo se enseña una tecla por su nombre XKB.
pub fn key_label(key: &str) -> String {
    let symbol = match key {
        "space" => return crate::i18n::t("shortcuts.key_space").to_string(),
        "Print" => return crate::i18n::t("shortcuts.key_print").to_string(),
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "Return" => "↩",
        "KP_Enter" => "⌤",
        "Escape" => "⎋",
        "Tab" | "ISO_Left_Tab" => "⇥",
        "BackSpace" => "⌫",
        "Delete" => "⌦",
        "Page_Up" | "Prior" => "⇞",
        "Page_Down" | "Next" => "⇟",
        "Home" => "↖",
        "End" => "↘",
        "comma" => ",",
        "period" => ".",
        "slash" => "/",
        "backslash" => "\\",
        "minus" => "-",
        "plus" => "+",
        "equal" => "=",
        "grave" => "`",
        "bar" => "|",
        "less" => "<",
        "greater" => ">",
        "semicolon" => ";",
        "colon" => ":",
        "apostrophe" => "'",
        "quotedbl" => "\"",
        "bracketleft" => "[",
        "bracketright" => "]",
        "braceleft" => "{",
        "braceright" => "}",
        "ntilde" => "Ñ",
        "ccedilla" => "Ç",
        "dead_acute" => "´",
        "dead_grave" => "`",
        "dead_circumflex" => "^",
        "dead_diaeresis" => "¨",
        "dead_tilde" => "~",
        "questiondown" => "¿",
        "exclamdown" => "¡",
        "degree" => "°",
        "masculine" => "º",
        _ if key.chars().count() == 1 => return key.to_uppercase(),
        _ => key.strip_prefix("XF86").unwrap_or(key),
    };
    symbol.to_string()
}

/// Apartados de la hoja «Atajos de teclado…», en su orden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Dock,
    Display,
    MissionControl,
    Windows,
    Keyboard,
    InputSources,
    Screenshots,
    Canopy,
    Accessibility,
}

impl Category {
    pub const ALL: [Self; 9] = [
        Self::Dock,
        Self::Display,
        Self::MissionControl,
        Self::Windows,
        Self::Keyboard,
        Self::InputSources,
        Self::Screenshots,
        Self::Canopy,
        Self::Accessibility,
    ];
}

/// Grupo desplegable dentro de un apartado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Spaces,
    General,
    Halves,
    Quarters,
    Arrange,
}

impl Group {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Spaces => "shortcuts.group_spaces",
            Self::General => "shortcuts.group_general",
            Self::Halves => "shortcuts.group_halves",
            Self::Quarters => "shortcuts.group_quarters",
            Self::Arrange => "shortcuts.group_arrange",
        }
    }
}

/// Lo que el código sabe de una acción.
struct Definition {
    action: ShortcutAction,
    id: &'static str,
    label: &'static str,
    category: Category,
    group: Option<Group>,
    /// Combinación con Super de tecla de comandos, y con Ctrl. Vacía si no trae ninguna.
    super_keys: &'static str,
    ctrl_keys: &'static str,
}

macro_rules! actions {
    ($($category:ident $(/ $group:ident)? => $action:ident $id:literal $super_keys:literal $ctrl_keys:literal;)*) => {
        /// Todo lo que se puede hacer con un atajo del entorno.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ShortcutAction { $($action,)* }

        impl ShortcutAction {
            /// En el orden en que salen en Ajustes.
            pub const ALL: &'static [Self] = &[$(Self::$action,)*];
        }

        const DEFINITIONS: &[Definition] = &[$(Definition {
            action: ShortcutAction::$action,
            id: $id,
            label: concat!("shortcuts.", $id),
            category: Category::$category,
            group: actions!(@group $($group)?),
            super_keys: $super_keys,
            ctrl_keys: $ctrl_keys,
        },)*];
    };
    (@group) => { None };
    (@group $group:ident) => { Some(Group::$group) };
}

actions! {
    Dock => DockAutoHide "dock_auto_hide" "alt+super+d" "alt+super+d";

    Display => BrightnessDown "brightness_down" "F14" "F14";
    Display => BrightnessUp "brightness_up" "F15" "F15";

    MissionControl => MissionControl "mission_control" "ctrl+Up" "ctrl+alt+Up";
    MissionControl => NotificationCenter "notification_center" "" "";
    MissionControl => DoNotDisturb "do_not_disturb" "" "";
    MissionControl => AppWindows "app_windows" "ctrl+Down" "ctrl+alt+Down";
    MissionControl => ShowDesktop "show_desktop" "super+F3" "ctrl+alt+d";
    MissionControl / Spaces => SpaceLeft "space_left" "ctrl+Left" "ctrl+alt+Left";
    MissionControl / Spaces => SpaceRight "space_right" "ctrl+Right" "ctrl+alt+Right";
    MissionControl / Spaces => Space1 "space_1" "" "";
    MissionControl / Spaces => Space2 "space_2" "" "";
    MissionControl / Spaces => Space3 "space_3" "" "";
    MissionControl / Spaces => Space4 "space_4" "" "";

    Windows / General => Minimize "minimize" "super+m" "ctrl+alt+m";
    Windows / General => Hide "hide" "super+h" "ctrl+alt+h";
    Windows / General => Fill "fill" "super+Up" "super+Up";
    Windows / General => Center "center" "" "";
    Windows / General => Restore "restore" "super+Down" "super+Down";
    Windows / General => Quit "quit" "super+q" "alt+F4";
    Windows / General => AutoTiling "auto_tiling" "super+y" "ctrl+alt+y";
    Windows / Halves => LeftHalf "left_half" "super+Left" "super+Left";
    Windows / Halves => RightHalf "right_half" "super+Right" "super+Right";
    Windows / Halves => TopHalf "top_half" "" "";
    Windows / Halves => BottomHalf "bottom_half" "" "";
    Windows / Quarters => TopLeft "top_left" "" "";
    Windows / Quarters => TopRight "top_right" "" "";
    Windows / Quarters => BottomLeft "bottom_left" "" "";
    Windows / Quarters => BottomRight "bottom_right" "" "";
    Windows / Arrange => ArrangeLeftRight "arrange_left_right" "" "";
    Windows / Arrange => ArrangeRightLeft "arrange_right_left" "" "";
    Windows / Arrange => ArrangeTopBottom "arrange_top_bottom" "" "";
    Windows / Arrange => ArrangeBottomTop "arrange_bottom_top" "" "";
    Windows / Arrange => ArrangeQuarters "arrange_quarters" "" "";
    Windows / Arrange => ArrangeLeftQuarters "arrange_left_quarters" "" "";

    Keyboard => DockFocus "dock_focus" "ctrl+F3" "ctrl+F3";
    Keyboard => NextWindow "next_window" "super+grave" "alt+grave";
    Keyboard => ContextMenu "context_menu" "" "";
    Keyboard => OpenSettings "open_settings" "super+comma" "ctrl+alt+comma";
    Keyboard => Lock "lock" "ctrl+super+q" "ctrl+alt+l";
    Keyboard => ClipboardHistory "clipboard_history" "" "";
    Keyboard => Shelf "shelf" "" "";

    InputSources => PreviousSource "previous_source" "ctrl+space" "super+space";
    InputSources => NextSource "next_source" "ctrl+alt+space" "shift+super+space";
    InputSources => EmojiPicker "emoji_picker" "ctrl+super+space" "ctrl+super+space";

    Screenshots => ScreenshotFull "screenshot_full" "shift+super+3" "ctrl+shift+3";
    Screenshots => ScreenshotFullClipboard "screenshot_full_clipboard" "ctrl+shift+super+3" "ctrl+alt+shift+3";
    Screenshots => ScreenshotArea "screenshot_area" "shift+super+4" "ctrl+shift+4";
    Screenshots => ScreenshotAreaClipboard "screenshot_area_clipboard" "ctrl+shift+super+4" "ctrl+alt+shift+4";
    Screenshots => ScreenshotPanel "screenshot_panel" "shift+super+5" "ctrl+shift+5";
    Screenshots => StopRecording "stop_recording" "ctrl+super+Escape" "ctrl+alt+Escape";
    Screenshots => TextFromScreen "text_from_screen" "shift+super+o" "ctrl+alt+o";

    Canopy => Canopy "canopy" "super+space" "ctrl+space";
    Canopy => BranchesWindow "branches_window" "alt+super+space" "alt+super+space";
    Canopy => CanopyApps "canopy_apps" "" "";

    Accessibility => IncreaseContrast "increase_contrast" "" "";
    Accessibility => InvertColors "invert_colors" "ctrl+alt+super+8" "ctrl+alt+super+8";
    Accessibility => AccessibilityControls "accessibility_controls" "alt+super+F5" "alt+super+F5";
    Accessibility => ScreenReader "screen_reader" "super+F5" "super+F5";
}

impl ShortcutAction {
    fn definition(self) -> &'static Definition {
        DEFINITIONS
            .iter()
            .find(|d| d.action == self)
            .expect("la tabla sale de la misma macro que el enum")
    }

    pub fn id(self) -> &'static str {
        self.definition().id
    }

    pub fn from_id(id: &str) -> Option<Self> {
        DEFINITIONS.iter().find(|d| d.id == id).map(|d| d.action)
    }

    pub fn label_key(self) -> &'static str {
        self.definition().label
    }

    pub fn category(self) -> Category {
        self.definition().category
    }

    pub fn group(self) -> Option<Group> {
        self.definition().group
    }

    pub fn default_combo(self, use_super: bool) -> Option<Combo> {
        let def = self.definition();
        let keys = if use_super { def.super_keys } else { def.ctrl_keys };
        keys.parse().ok()
    }
}

/// Lo que alguien ha cambiado de una acción.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ShortcutOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Combo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

/// Atajo a un elemento de menú por su nombre exacto. Sin `app`, vale en todas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppShortcut {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    pub menu_title: String,
    pub keys: Combo,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ShortcutsConfig {
    /// Solo lo que no está como de fábrica, por identificador de acción.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub actions: BTreeMap<String, ShortcutOverride>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<AppShortcut>,
}

impl ShortcutsConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/shortcuts.toml")
    }

    pub fn load_in(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join("shortcuts.toml"))
            .ok()
            .and_then(|text| {
                toml::from_str(&text)
                    .inspect_err(|err| tracing::warn!("shortcuts.toml no se entiende: {err}"))
                    .ok()
            })
            .unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::config_path().parent().map(Self::load_in).unwrap_or_default()
    }

    pub fn save_in(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let body = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        let text = format!("# Atajos de teclado cambiados en Ajustes\n\n{body}");
        write_file_atomic_if_changed(&dir.join("shortcuts.toml"), &text).map(|_| ())
    }

    pub fn save(&self) -> std::io::Result<()> {
        match Self::config_path().parent() {
            Some(dir) => self.save_in(dir),
            None => Ok(()),
        }
    }

    /// La combinación de una acción, esté o no activada.
    pub fn combo(&self, action: ShortcutAction, use_super: bool) -> Option<Combo> {
        self.actions
            .get(action.id())
            .and_then(|change| change.keys.clone())
            .or_else(|| action.default_combo(use_super))
    }

    /// Sin combinación no hay nada que activar.
    pub fn is_enabled(&self, action: ShortcutAction, use_super: bool) -> bool {
        self.combo(action, use_super).is_some()
            && self.actions.get(action.id()).and_then(|c| c.enabled).unwrap_or(true)
    }

    pub fn active_combo(&self, action: ShortcutAction, use_super: bool) -> Option<Combo> {
        self.combo(action, use_super).filter(|_| self.is_enabled(action, use_super))
    }

    pub fn set_enabled(&mut self, action: ShortcutAction, enabled: bool) {
        self.actions.entry(action.id().to_string()).or_default().enabled = (!enabled).then_some(false);
        self.forget_unchanged(action);
    }

    /// Asigna una combinación, que queda activada.
    pub fn set_combo(&mut self, action: ShortcutAction, combo: Combo, use_super: bool) {
        let is_default = action.default_combo(use_super).as_ref() == Some(&combo);
        let change = self.actions.entry(action.id().to_string()).or_default();
        change.keys = (!is_default).then_some(combo);
        change.enabled = None;
        self.forget_unchanged(action);
    }

    fn forget_unchanged(&mut self, action: ShortcutAction) {
        if self.actions.get(action.id()) == Some(&ShortcutOverride::default()) {
            self.actions.remove(action.id());
        }
    }

    pub fn restore(&mut self, category: Category) {
        self.actions
            .retain(|id, _| ShortcutAction::from_id(id).is_none_or(|action| action.category() != category));
    }

    pub fn is_changed(&self, category: Category) -> bool {
        self.actions
            .keys()
            .any(|id| ShortcutAction::from_id(id).is_some_and(|action| action.category() == category))
    }

    /// Acciones activas con la misma combinación que `action`.
    pub fn conflicts(&self, action: ShortcutAction, use_super: bool) -> Vec<ShortcutAction> {
        let Some(combo) = self.active_combo(action, use_super) else {
            return Vec::new();
        };
        ShortcutAction::ALL
            .iter()
            .copied()
            .filter(|other| *other != action && self.active_combo(*other, use_super).as_ref() == Some(&combo))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(text: &str) -> Combo {
        text.parse().unwrap()
    }

    #[test]
    fn combos_are_read_and_written() {
        let c = combo("ctrl+shift+super+3");
        assert!(c.ctrl && c.shift && c.logo && !c.alt);
        assert_eq!(c.key, "3");
        assert_eq!(c.to_string(), "ctrl+shift+super+3");
        assert_eq!(c.symbols(), "⌃⇧⌘3");
        assert_eq!(combo("super+comma").symbols(), "⌘,");
        assert_eq!(combo("alt+super+d").symbols(), "⌥⌘D");
        assert!("".parse::<Combo>().is_err());
        assert!("ctrl+".parse::<Combo>().is_err());
        assert!("hyper+a".parse::<Combo>().is_err());
    }

    #[test]
    fn typing_keys_need_a_modifier() {
        assert!(!combo("a").is_usable());
        assert!(!combo("shift+a").is_usable());
        assert!(!combo("Return").is_usable());
        assert!(combo("F11").is_usable());
        assert!(combo("Print").is_usable());
        assert!(combo("alt+a").is_usable());
        assert!(!is_function_key("F") && !is_function_key("F99") && !is_function_key("f3"));
    }

    #[test]
    fn every_action_is_well_defined() {
        let mut ids = std::collections::HashSet::new();
        for action in ShortcutAction::ALL {
            assert!(ids.insert(action.id()), "{} repetido", action.id());
            assert_eq!(ShortcutAction::from_id(action.id()), Some(*action));
            let def = action.definition();
            for keys in [def.super_keys, def.ctrl_keys] {
                assert!(keys.is_empty() || combo(keys).is_usable(), "{keys}");
                assert!(keys.is_empty() || combo(keys).to_string() == keys, "{keys} sin ordenar");
            }
            for text in [action.label_key()].into_iter().chain(action.group().map(Group::label_key)) {
                assert_ne!(crate::i18n::t(text), text, "falta la traducción");
            }
        }
    }

    #[test]
    fn factory_shortcuts_do_not_clash() {
        for use_super in [true, false] {
            for action in ShortcutAction::ALL {
                assert_eq!(ShortcutsConfig::default().conflicts(*action, use_super), [], "{action:?}");
            }
        }
    }

    #[test]
    fn only_changes_are_kept() {
        let mut cfg = ShortcutsConfig::default();
        let action = ShortcutAction::Canopy;
        cfg.set_enabled(action, false);
        assert_eq!(cfg.active_combo(action, true), None);
        assert_eq!(cfg.combo(action, true), Some(combo("super+space")));
        cfg.set_enabled(action, true);
        assert_eq!(cfg, ShortcutsConfig::default());

        cfg.set_enabled(action, false);
        cfg.set_combo(action, combo("super+m"), true);
        assert_eq!(cfg.active_combo(action, true), Some(combo("super+m")), "asignar la vuelve a activar");
        assert_eq!(cfg.conflicts(action, true), [ShortcutAction::Minimize]);
        assert_eq!(cfg.active_combo(action, false), Some(combo("super+m")), "vale en los dos modos");
        assert!(cfg.is_changed(Category::Canopy) && !cfg.is_changed(Category::Windows));
        cfg.set_combo(action, combo("super+space"), true);
        assert_eq!(cfg, ShortcutsConfig::default());
    }

    #[test]
    fn an_action_without_keys_is_off() {
        let mut cfg = ShortcutsConfig::default();
        let action = ShortcutAction::Center;
        assert!(!cfg.is_enabled(action, true));
        cfg.set_enabled(action, true);
        assert!(!cfg.is_enabled(action, true));
        cfg.set_combo(action, combo("ctrl+super+c"), true);
        assert!(cfg.is_enabled(action, true));
        cfg.restore(Category::Windows);
        assert_eq!(cfg, ShortcutsConfig::default());
    }

    #[test]
    fn the_file_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("malus-shortcuts-{}", std::process::id()));
        let mut cfg = ShortcutsConfig::default();
        cfg.set_combo(ShortcutAction::Center, combo("ctrl+super+c"), true);
        cfg.set_enabled(ShortcutAction::Lock, false);
        cfg.apps.push(AppShortcut {
            app: String::new(),
            menu_title: "Nueva pestaña".into(),
            keys: combo("ctrl+super+t"),
            enabled: true,
        });
        cfg.save_in(&dir).unwrap();
        assert_eq!(ShortcutsConfig::load_in(&dir), cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

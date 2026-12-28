//! Las combinaciones activas de `shortcuts.toml`, listas para compararlas con cada pulsación.

use malus_de_common::shortcuts::{Combo, ShortcutAction, ShortcutsConfig};
use smithay::input::keyboard::{keysyms, xkb, Keysym, KeysymHandle, ModifiersState};

/// Una tecla según el teclado activo, sin contar sus modificadores.
#[derive(Debug, Clone, Default)]
pub struct PressedKey {
    pub keycode: u32,
    /// Lo que escribe sin modificadores, lo mismo en un alfabeto latino y lo que escribe ahora.
    syms: Vec<Keysym>,
}

impl PressedKey {
    pub fn new(handle: &KeysymHandle<'_>) -> Self {
        let mut syms = handle.raw_syms();
        syms.extend(handle.raw_latin_sym_or_raw_current_sym());
        syms.push(lowercase(handle.modified_sym()));
        Self { keycode: handle.raw_code().raw(), syms }
    }

    /// Nombre con el que se guarda en un atajo. `None` si es una modificadora.
    pub fn name(&self) -> Option<String> {
        if let Some(digit) = digit_for(self.keycode) {
            return Some(digit.to_string());
        }
        let sym = lowercase(*self.syms.iter().find(|s| s.raw() != keysyms::KEY_NoSymbol)?);
        if sym.is_modifier_key() || (keysyms::KEY_ISO_Lock..=keysyms::KEY_ISO_Level5_Lock).contains(&sym.raw()) {
            return None;
        }
        let name = xkb::keysym_get_name(sym);
        (!name.is_empty()).then_some(name)
    }

    fn is(&self, key: &Key) -> bool {
        // Los números, por su sitio: en AZERTY hace falta ⇧ para escribirlos.
        key.keycode == Some(self.keycode) || self.syms.contains(&key.sym)
    }
}

fn lowercase(sym: Keysym) -> Keysym {
    let lower = sym.key_char().filter(|c| c.is_uppercase()).and_then(|c| c.to_lowercase().next());
    lower.map_or(sym, Keysym::from_char)
}

/// La fila de los números: códigos XKB del 1 al 0.
fn digit_for(keycode: u32) -> Option<char> {
    (10..=19).contains(&keycode).then(|| char::from(b'0' + ((keycode - 9) % 10) as u8))
}

#[derive(Debug, Clone, PartialEq)]
struct Key {
    sym: Keysym,
    keycode: Option<u32>,
}

#[derive(Debug, Clone)]
struct Prepared {
    combo: Combo,
    key: Key,
}

impl Prepared {
    fn new(combo: &Combo) -> Option<Self> {
        let sym = xkb::keysym_from_name(&combo.key, xkb::KEYSYM_NO_FLAGS);
        let keycode = match combo.key.as_str() {
            // La tecla que hay sobre el tabulador, escriba lo que escriba.
            "grave" => Some(49),
            digit if digit.len() == 1 => (10..=19).find(|code| digit_for(*code).is_some_and(|d| digit.starts_with(d))),
            _ => None,
        };
        (sym.raw() != keysyms::KEY_NoSymbol).then(|| Self { combo: combo.clone(), key: Key { sym, keycode } })
    }

    fn matches(&self, mods: &ModifiersState, key: &PressedKey) -> bool {
        let c = &self.combo;
        (c.ctrl, c.alt, c.shift, c.logo) == (mods.ctrl, mods.alt, mods.shift, mods.logo) && key.is(&self.key)
    }
}

#[derive(Debug, Default)]
pub struct ShortcutTable {
    pub cfg: ShortcutsConfig,
    use_super: bool,
    actions: Vec<(Prepared, ShortcutAction)>,
    /// Identificadores de la app (ninguno: todas) y nombre del elemento de menú.
    menus: Vec<(Prepared, Vec<String>, String)>,
}

impl ShortcutTable {
    pub fn new(cfg: ShortcutsConfig, use_super: bool) -> Self {
        let actions = ShortcutAction::ALL
            .iter()
            .filter_map(|action| Some((Prepared::new(&cfg.active_combo(*action, use_super)?)?, *action)))
            .collect();
        let menus = cfg
            .apps
            .iter()
            .filter(|s| s.enabled)
            .filter_map(|s| Some((Prepared::new(&s.keys)?, app_ids(&s.app), s.menu_title.clone())))
            .collect();
        Self { cfg, use_super, actions, menus }
    }

    pub fn action(&self, mods: &ModifiersState, key: &PressedKey) -> Option<ShortcutAction> {
        self.actions.iter().find(|(combo, _)| combo.matches(mods, key)).map(|(_, action)| *action)
    }

    pub fn is_enabled(&self, action: ShortcutAction) -> bool {
        self.cfg.is_enabled(action, self.use_super)
    }

    /// Conserva la combinación de fábrica.
    pub fn is_factory(&self, action: ShortcutAction) -> bool {
        self.cfg.combo(action, self.use_super) == action.default_combo(self.use_super)
    }

    /// Elemento de menú que abre esta combinación en `app`. Los de una app van antes que los de todas.
    pub fn menu_item(&self, mods: &ModifiersState, key: &PressedKey, app: &str) -> Option<&str> {
        let app = app.to_lowercase();
        let find = |of_app: bool| {
            self.menus
                .iter()
                .find(|(combo, ids, _)| {
                    let here = if of_app { ids.contains(&app) } else { ids.is_empty() };
                    here && combo.matches(mods, key)
                })
                .map(|(_, _, title)| title.as_str())
        };
        find(true).or_else(|| find(false))
    }
}

/// Cómo puede llamarse una ventana de la app cuyo lanzador es `launcher`.
fn app_ids(launcher: &str) -> Vec<String> {
    if launcher.is_empty() {
        return Vec::new();
    }
    let known = malus_de_common::apps::application_for_window(launcher).map(|app| app.matchers).unwrap_or_default();
    let mut ids: Vec<String> = known.iter().map(|id| id.to_lowercase()).collect();
    ids.push(launcher.to_lowercase());
    ids
}

/// La combinación que se está pulsando, para guardarla como atajo.
pub fn pressed_combo(mods: &ModifiersState, key: &PressedKey) -> Option<Combo> {
    Some(Combo {
        ctrl: mods.ctrl,
        alt: mods.alt,
        shift: mods.shift,
        logo: mods.logo,
        key: key.name()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::shortcuts::AppShortcut;

    fn mods(text: &str) -> ModifiersState {
        ModifiersState {
            ctrl: text.contains("ctrl"),
            alt: text.contains("alt"),
            shift: text.contains("shift"),
            logo: text.contains("super"),
            ..Default::default()
        }
    }

    fn key(keycode: u32, syms: &[u32]) -> PressedKey {
        PressedKey { keycode, syms: syms.iter().map(|s| Keysym::new(*s)).collect() }
    }

    #[test]
    fn factory_combinations_depend_on_the_keyboard_mode() {
        let mac = ShortcutTable::new(ShortcutsConfig::default(), true);
        let linux = ShortcutTable::new(ShortcutsConfig::default(), false);
        let space = key(65, &[keysyms::KEY_space]);
        assert_eq!(mac.action(&mods("super"), &space), Some(ShortcutAction::Canopy));
        assert_eq!(mac.action(&mods("ctrl"), &space), Some(ShortcutAction::PreviousSource));
        assert_eq!(linux.action(&mods("ctrl"), &space), Some(ShortcutAction::Canopy));
        let up = key(111, &[keysyms::KEY_Up]);
        assert_eq!(mac.action(&mods("ctrl"), &up), Some(ShortcutAction::MissionControl));
        assert_eq!(mac.action(&mods("ctrl+alt"), &up), None);
        assert_eq!(linux.action(&mods("ctrl+alt"), &up), Some(ShortcutAction::MissionControl));
    }

    #[test]
    fn numbers_and_the_key_above_tab_go_by_position() {
        let table = ShortcutTable::new(ShortcutsConfig::default(), true);
        let three = key(12, &[keysyms::KEY_quotedbl]);
        assert_eq!(table.action(&mods("shift+super"), &three), Some(ShortcutAction::ScreenshotFull));
        assert_eq!(three.name().as_deref(), Some("3"));
        let above_tab = key(49, &[keysyms::KEY_bar]);
        assert_eq!(table.action(&mods("super"), &above_tab), Some(ShortcutAction::NextWindow));
    }

    #[test]
    fn every_factory_key_exists() {
        for use_super in [true, false] {
            for action in ShortcutAction::ALL {
                if let Some(combo) = action.default_combo(use_super) {
                    assert!(Prepared::new(&combo).is_some(), "{combo}");
                }
            }
        }
    }

    #[test]
    fn recorded_keys_are_read_back() {
        let pressed = key(38, &[keysyms::KEY_a, keysyms::KEY_A]);
        let combo = pressed_combo(&mods("ctrl+super"), &pressed).unwrap();
        assert_eq!(combo.to_string(), "ctrl+super+a");
        assert!(Prepared::new(&combo).unwrap().matches(&mods("ctrl+super"), &pressed));
        assert_eq!(pressed_combo(&mods("ctrl"), &key(37, &[keysyms::KEY_Control_L])), None);
        assert_eq!(pressed_combo(&mods(""), &key(108, &[keysyms::KEY_ISO_Level3_Shift])), None);
    }

    #[test]
    fn an_app_shortcut_beats_the_general_one() {
        let shortcut = |app: &str, title: &str| AppShortcut {
            app: app.into(),
            menu_title: title.into(),
            keys: "ctrl+super+t".parse().unwrap(),
            enabled: true,
        };
        let cfg = ShortcutsConfig {
            apps: vec![shortcut("", "Ayuda"), shortcut("org.gimp.GIMP", "Escalar")],
            ..Default::default()
        };
        let table = ShortcutTable::new(cfg, true);
        let (mods, t) = (mods("ctrl+super"), key(28, &[keysyms::KEY_t]));
        assert_eq!(table.menu_item(&mods, &t, "org.gimp.gimp"), Some("Escalar"));
        assert_eq!(table.menu_item(&mods, &t, "firefox"), Some("Ayuda"));
        assert_eq!(table.menu_item(&mods, &t, ""), Some("Ayuda"));
    }
}

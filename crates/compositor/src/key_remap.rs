//! Lo que se cambia de una tecla antes de que XKB la vea: las modificadoras reasignadas en Ajustes,
//! la tecla Globo y las teclas de función con su dibujo.

use malus_de_common::config::{KeyboardPrefsConfig, ModifierMap, ModifierRole};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Códigos XKB (evdev + 8). El de la tecla Globo queda fuera del mapa: solo la ve el compositor.
const CAPS: u32 = 66;
const LEFT_CONTROL: u32 = 37;
const RIGHT_CONTROL: u32 = 105;
/// El ⌥ derecho no entra: en muchos teclados es AltGr.
const OPTION: u32 = 64;
const LEFT_COMMAND: u32 = 133;
const RIGHT_COMMAND: u32 = 134;
const ESCAPE: u32 = 9;
pub const GLOBE: u32 = 464 + 8;

/// Más tiempo pulsada ya es usarla de modificadora.
const GLOBE_TAP: Duration = Duration::from_millis(400);

/// De F1 a F12: lo que llevan dibujado en un teclado de Apple.
const DRAWN: [(u32, Option<u32>); 12] = [
    (67, Some(232)), // brillo -
    (68, Some(233)), // brillo +
    (69, Some(128)), // Mission Control
    (70, Some(225)), // buscar
    (71, None),
    (72, None),
    (73, Some(173)), // pista anterior
    (74, Some(172)), // reproducir
    (75, Some(171)), // pista siguiente
    (76, Some(121)), // silencio
    (95, Some(122)), // volumen -
    (96, Some(123)), // volumen +
];

#[derive(Debug, Default)]
pub struct KeyRemap {
    pub prefs: KeyboardPrefsConfig,
    /// Lo que se envió al pulsar cada tecla, para soltar lo mismo aunque cambien los ajustes.
    held: HashMap<u32, Option<u32>>,
    /// Pulsada sola y desde cuándo.
    globe_tap: Option<Instant>,
    globe_held: bool,
}

/// Lo que hay que hacer con una tecla ya traducida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Translated {
    Key(u32),
    /// No llega a nadie.
    Swallow,
    /// Se ha soltado la tecla Globo sin usarla con otra.
    GlobeTap,
}

impl KeyRemap {
    /// `chord`: hay otra modificadora pulsada (Ctrl + Alt + F1 sigue siendo Ctrl + Alt + F1).
    pub fn translate(&mut self, keyboard: &str, keycode: u32, pressed: bool, chord: bool) -> Translated {
        let sent = if pressed {
            if keycode != GLOBE {
                self.globe_tap = None;
            }
            let sent = self.target(keyboard, keycode, chord);
            self.held.insert(keycode, sent);
            sent
        } else {
            self.held.remove(&keycode).unwrap_or(Some(keycode))
        };
        match sent {
            Some(GLOBE) if pressed => {
                self.globe_held = true;
                self.globe_tap = Some(Instant::now());
                Translated::Swallow
            }
            Some(GLOBE) => {
                self.globe_held = false;
                match self.globe_tap.take() {
                    Some(since) if since.elapsed() < GLOBE_TAP => Translated::GlobeTap,
                    _ => Translated::Swallow,
                }
            }
            Some(key) => Translated::Key(key),
            None => Translated::Swallow,
        }
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.globe_tap = None;
        self.globe_held = false;
    }

    fn target(&self, keyboard: &str, keycode: u32, chord: bool) -> Option<u32> {
        if let Some(role) = role_of(&self.prefs.modifier_map(keyboard), keycode) {
            let right = matches!(keycode, RIGHT_CONTROL | RIGHT_COMMAND);
            return match role {
                ModifierRole::CapsLock => Some(CAPS),
                ModifierRole::Control => Some(if right { RIGHT_CONTROL } else { LEFT_CONTROL }),
                ModifierRole::Option => Some(OPTION),
                ModifierRole::Command => Some(if right { RIGHT_COMMAND } else { LEFT_COMMAND }),
                ModifierRole::Escape => Some(ESCAPE),
                ModifierRole::Globe => Some(GLOBE),
                ModifierRole::Nothing => None,
            };
        }
        if chord {
            return Some(keycode);
        }
        Some(self.function_key(is_apple(keyboard), keycode))
    }

    /// Una tecla de función cambia de papel si se pide lo contrario de lo que hace el teclado;
    /// la tecla Globo da la vuelta a lo elegido.
    fn function_key(&self, apple: bool, keycode: u32) -> u32 {
        // Las de Apple mandan ya su dibujo; en un teclado de PC, F1 es F1.
        let standard = self.prefs.standard_function_keys.unwrap_or(!apple) != self.globe_held;
        let found = if standard && apple {
            DRAWN.iter().find(|(_, drawn)| *drawn == Some(keycode)).map(|(plain, _)| *plain)
        } else if !standard && !apple {
            DRAWN.iter().find(|(plain, _)| *plain == keycode).and_then(|(_, drawn)| *drawn)
        } else {
            None
        };
        found.unwrap_or(keycode)
    }
}

pub fn is_apple(keyboard: &str) -> bool {
    keyboard.contains("Apple") || keyboard.contains("Magic Keyboard")
}

fn role_of(map: &ModifierMap, keycode: u32) -> Option<ModifierRole> {
    Some(match keycode {
        CAPS => map.caps_lock,
        LEFT_CONTROL | RIGHT_CONTROL => map.control,
        OPTION => map.option,
        LEFT_COMMAND | RIGHT_COMMAND => map.command,
        GLOBE => map.globe,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PC: &str = "Teclado USB";
    const APPLE: &str = "Apple Inc. Magic Keyboard";

    fn remap(change: impl FnOnce(&mut ModifierMap)) -> KeyRemap {
        let mut keys = KeyRemap::default();
        let mut map = ModifierMap::for_keyboard(PC);
        change(&mut map);
        keys.prefs.set_modifier_map(map);
        keys
    }

    #[test]
    fn untouched_keyboards_send_the_same_keys() {
        let mut keys = KeyRemap::default();
        for code in [CAPS, LEFT_CONTROL, RIGHT_CONTROL, OPTION, 108, LEFT_COMMAND, RIGHT_COMMAND, 38, 67, 96, 232] {
            for name in [PC, APPLE] {
                assert_eq!(keys.translate(name, code, true, false), Translated::Key(code));
                assert_eq!(keys.translate(name, code, false, false), Translated::Key(code));
            }
        }
    }

    #[test]
    fn a_role_only_applies_to_its_keyboard() {
        let mut keys = remap(|m| m.caps_lock = ModifierRole::Control);
        assert_eq!(keys.translate(PC, CAPS, true, false), Translated::Key(LEFT_CONTROL));
        assert_eq!(keys.translate(PC, CAPS, false, false), Translated::Key(LEFT_CONTROL));
        assert_eq!(keys.translate("Otro", CAPS, true, false), Translated::Key(CAPS));
    }

    #[test]
    fn a_key_is_released_as_it_was_pressed() {
        let mut keys = remap(|m| m.caps_lock = ModifierRole::Escape);
        keys.translate(PC, CAPS, true, false);
        keys.prefs = KeyboardPrefsConfig::default();
        assert_eq!(keys.translate(PC, CAPS, false, false), Translated::Key(ESCAPE));

        let mut keys = remap(|m| m.command = ModifierRole::Nothing);
        assert_eq!(keys.translate(PC, LEFT_COMMAND, true, false), Translated::Swallow);
        assert_eq!(keys.translate(PC, LEFT_COMMAND, false, false), Translated::Swallow);
    }

    #[test]
    fn sides_are_kept_when_swapping() {
        let mut keys = remap(|m| {
            m.control = ModifierRole::Command;
            m.command = ModifierRole::Control;
        });
        assert_eq!(keys.translate(PC, RIGHT_CONTROL, true, false), Translated::Key(RIGHT_COMMAND));
        assert_eq!(keys.translate(PC, LEFT_COMMAND, true, true), Translated::Key(LEFT_CONTROL));
    }

    #[test]
    fn the_globe_key_acts_when_tapped_alone() {
        let mut keys = KeyRemap::default();
        assert_eq!(keys.translate(APPLE, GLOBE, true, false), Translated::Swallow);
        assert_eq!(keys.translate(APPLE, GLOBE, false, false), Translated::GlobeTap);
        keys.translate(APPLE, GLOBE, true, false);
        keys.translate(APPLE, 38, true, false);
        assert_eq!(keys.translate(APPLE, GLOBE, false, false), Translated::Swallow);
    }

    #[test]
    fn function_keys_follow_the_choice() {
        let mut keys = KeyRemap::default();
        keys.prefs.standard_function_keys = Some(false);
        assert_eq!(keys.translate(PC, 95, true, false), Translated::Key(122));
        assert_eq!(keys.translate(PC, 71, true, false), Translated::Key(71), "F5 no lleva dibujo");
        assert_eq!(keys.translate(PC, 67, true, true), Translated::Key(67), "Ctrl + Alt + F1");
        assert_eq!(keys.translate(APPLE, 122, true, false), Translated::Key(122));
        keys.prefs.standard_function_keys = Some(true);
        assert_eq!(keys.translate(PC, 96, true, false), Translated::Key(96));
        assert_eq!(keys.translate(APPLE, 122, true, false), Translated::Key(95));
        keys.translate(APPLE, GLOBE, true, false);
        assert_eq!(keys.translate(APPLE, 121, true, false), Translated::Key(121), "con Globo, al revés");
    }
}

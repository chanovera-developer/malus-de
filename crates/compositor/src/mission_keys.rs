//! Teclas de Mission Control elegidas en Ajustes («Escritorio y Dock» > «Atajos…»): una de función
//! o un modificador pulsado y soltado solo, en vez de la combinación de siempre.

use crate::state::MalusState;
use malus_de_common::config::{DesktopDockConfig, HotCornerAction, MissionKey};
use smithay::input::keyboard::{keysyms, Keysym, ModifiersState};
use std::time::{Duration, Instant};

/// Más tiempo pulsado ya es usarlo de modificador (Ctrl + rueda, ⇧ + clic…).
const TAP: Duration = Duration::from_millis(350);

/// Modificador pulsado solo, que actúa si se suelta sin haber tocado nada más.
#[derive(Debug, Clone, Copy)]
pub struct ModifierTap {
    keycode: u32,
    since: Instant,
    action: HotCornerAction,
}

/// Por posición en el teclado: el ⌥ derecho es AltGr en muchos.
fn modifier_key(keycode: u32) -> Option<MissionKey> {
    Some(match keycode {
        37 => MissionKey::LeftControl,
        50 => MissionKey::LeftShift,
        62 => MissionKey::RightShift,
        64 => MissionKey::LeftOption,
        105 => MissionKey::RightControl,
        108 => MissionKey::RightOption,
        133 => MissionKey::LeftCommand,
        134 => MissionKey::RightCommand,
        _ => return None,
    })
}

fn action_for(cfg: &DesktopDockConfig, key: MissionKey) -> Option<HotCornerAction> {
    [
        (cfg.mission_control_key, HotCornerAction::MissionControl),
        (cfg.app_windows_key, HotCornerAction::AppWindows),
        (cfg.show_desktop_key, HotCornerAction::ShowDesktop),
    ]
    .into_iter()
    .find_map(|(chosen, action)| (chosen == key).then_some(action))
}

/// Acción de la tecla `sym` con `mods`, sin contar los modificadores sueltos.
fn action_for_press(cfg: &DesktopDockConfig, sym: Keysym, mods: &ModifiersState, use_super: bool) -> Option<HotCornerAction> {
    let (ctrl, alt, shift, logo) = (mods.ctrl, mods.alt, mods.shift, mods.logo);
    if !(ctrl || alt || shift || logo) {
        let number = sym.raw().checked_sub(keysyms::KEY_F1)? + 1;
        let key = MissionKey::ALL.into_iter().find(|k| k.function_number() == Some(number))?;
        return action_for(cfg, key);
    }
    let arrows = !shift && ctrl && !logo && alt != use_super;
    let desktop = if use_super {
        sym.raw() == keysyms::KEY_F3 && logo && !ctrl && !alt && !shift
    } else {
        matches!(sym.raw(), keysyms::KEY_d | keysyms::KEY_D) && ctrl && alt && !logo && !shift
    };
    let (chosen, action) = match sym.raw() {
        keysyms::KEY_Up if arrows => (cfg.mission_control_key, HotCornerAction::MissionControl),
        keysyms::KEY_Down if arrows => (cfg.app_windows_key, HotCornerAction::AppWindows),
        _ if desktop => (cfg.show_desktop_key, HotCornerAction::ShowDesktop),
        _ => return None,
    };
    (chosen == MissionKey::Default).then_some(action)
}

impl MalusState {
    /// Pulsación de una tecla. Devuelve si era de Mission Control y ya se ha atendido.
    pub fn mission_key_pressed(&mut self, sym: Keysym, mods: &ModifiersState) -> bool {
        let action = action_for_press(&self.desktop_dock_cfg, sym, mods, self.input_cfg.use_super_as_command);
        if let Some(action) = action {
            self.run_mission_action(action);
        }
        action.is_some()
    }

    /// Anota un modificador elegido como atajo si se pulsa solo; cualquier otra tecla lo descarta.
    pub fn watch_modifier_tap(&mut self, keycode: u32, held: usize) {
        self.modifier_tap = modifier_key(keycode)
            .filter(|_| held <= 1)
            .and_then(|key| action_for(&self.desktop_dock_cfg, key))
            .map(|action| ModifierTap { keycode, since: Instant::now(), action });
    }

    pub fn finish_modifier_tap(&mut self, keycode: u32) {
        let Some(tap) = self.modifier_tap.take() else { return };
        let busy = self.is_session_locked() || self.greeter_mode || self.screenshot_ui.is_open();
        if tap.keycode == keycode && tap.since.elapsed() < TAP && !busy {
            self.run_mission_action(tap.action);
        }
    }

    /// Lo que hacen las esquinas activas y las teclas de Mission Control.
    pub fn run_mission_action(&mut self, action: HotCornerAction) {
        match action {
            HotCornerAction::MissionControl => self.toggle_expose(crate::expose::ExposeMode::Global),
            HotCornerAction::AppWindows => self.toggle_app_expose(),
            HotCornerAction::ShowDesktop => self.toggle_show_desktop(),
            HotCornerAction::NotificationCenter => self
                .ipc_broadcaster
                .broadcast(&malus_de_common::ipc::IpcMessage::ToggleNotificationCenter),
            HotCornerAction::Apps => self.toggle_canopy_apps(),
            HotCornerAction::DisplaySleep => self.idle.sleep_displays(),
            HotCornerAction::LockScreen => self.lock_session_with_reason("mission-action"),
            HotCornerAction::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(ctrl: bool, alt: bool, logo: bool) -> ModifiersState {
        ModifiersState { ctrl, alt, logo, ..Default::default() }
    }

    #[test]
    fn default_combinations_depend_on_the_keyboard_mode() {
        let cfg = DesktopDockConfig::default();
        let up = Keysym::new(keysyms::KEY_Up);
        let down = Keysym::new(keysyms::KEY_Down);
        assert_eq!(action_for_press(&cfg, up, &mods(true, false, false), true), Some(HotCornerAction::MissionControl));
        assert_eq!(action_for_press(&cfg, down, &mods(true, true, false), false), Some(HotCornerAction::AppWindows));
        assert_eq!(action_for_press(&cfg, up, &mods(true, true, false), true), None);
        assert_eq!(action_for_press(&cfg, up, &mods(true, false, false), false), None);
        let f3 = Keysym::new(keysyms::KEY_F3);
        assert_eq!(action_for_press(&cfg, f3, &mods(false, false, true), true), Some(HotCornerAction::ShowDesktop));
        assert_eq!(action_for_press(&cfg, f3, &mods(true, false, false), true), None, "enfoca el Dock");
        let d = Keysym::new(keysyms::KEY_d);
        assert_eq!(action_for_press(&cfg, d, &mods(true, true, false), false), Some(HotCornerAction::ShowDesktop));
        assert_eq!(action_for_press(&cfg, d, &mods(false, false, false), false), None);
    }

    #[test]
    fn a_chosen_key_replaces_the_default() {
        let cfg = DesktopDockConfig {
            mission_control_key: MissionKey::F9,
            app_windows_key: MissionKey::None,
            show_desktop_key: MissionKey::F11,
            ..Default::default()
        };
        let none = mods(false, false, false);
        let press = |key, m: &ModifiersState| action_for_press(&cfg, Keysym::new(key), m, true);
        assert_eq!(press(keysyms::KEY_F9, &none), Some(HotCornerAction::MissionControl));
        assert_eq!(press(keysyms::KEY_F11, &none), Some(HotCornerAction::ShowDesktop));
        assert_eq!(press(keysyms::KEY_F10, &none), None);
        assert_eq!(press(keysyms::KEY_F9, &mods(false, true, false)), None);
        assert_eq!(press(keysyms::KEY_Up, &mods(true, false, false)), None);
        assert_eq!(press(keysyms::KEY_Down, &mods(true, false, false)), None);
    }

    #[test]
    fn modifiers_are_told_apart_by_side() {
        let cfg = DesktopDockConfig { app_windows_key: MissionKey::RightOption, ..Default::default() };
        let action = |code| modifier_key(code).and_then(|k| action_for(&cfg, k));
        assert_eq!((action(108), action(64), action(38)), (Some(HotCornerAction::AppWindows), None, None));
    }
}

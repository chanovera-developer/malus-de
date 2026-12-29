//! Lo que hace cada atajo del entorno y la tecla Globo, y las ayudas al escribir.

use crate::media_keys::{MediaKeyAction, OsdIconKind};
use crate::shortcut_table::{pressed_combo, PressedKey, ShortcutTable};
use crate::state::MalusState;
use malus_de_common::accessibility::AccessibilityConfig;
use malus_de_common::config::{HotCornerAction, KeyboardPrefsConfig, MissionKey};
use malus_de_common::ipc::{IpcMessage, WindowPlace};
use malus_de_common::shortcuts::{ShortcutAction, ShortcutsConfig};
use smithay::input::keyboard::{keysyms, Keycode, Keysym, ModifiersState};
use smithay::reexports::wayland_server::Resource;
use smithay::wayland::seat::WaylandFocus;
use std::collections::HashSet;
use std::process::Command;
use std::time::{Duration, Instant};

/// Sin pulsar nada en este tiempo, Ajustes ya no espera un atajo.
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Default)]
pub struct ShortcutState {
    pub table: ShortcutTable,
    /// Ajustes espera la combinación que se pulse, que no llega a hacer nada.
    capture: Option<(String, Instant)>,
    /// Teclas que se escribieron de otra forma (`typing_aids`): su liberación tampoco se manda.
    replaced: HashSet<Keycode>,
    /// La tecla anterior fue un acento muerto: la siguiente es suya.
    after_dead_key: bool,
}

fn run(command: &mut Command) {
    match command.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(err) => tracing::warn!("no se pudo abrir {:?}: {err}", command.get_program()),
    }
}

fn set_gsetting(schema: &str, key: &str, value: bool) {
    run(Command::new("gsettings").args(["set", schema, key, if value { "true" } else { "false" }]));
}

impl MalusState {
    fn run_malus_app(&self, binary: &str, args: &[&str]) {
        let mut command = Command::new(malus_de_common::paths::binary(binary));
        command.args(args).env("WAYLAND_DISPLAY", &self.socket_name);
        malus_de_common::config::apply_isolated_environment(&mut command);
        run(&mut command);
    }

    /// Relee los atajos y las preferencias del teclado.
    pub fn reload_keyboard_prefs(&mut self) {
        self.key_remap.prefs = KeyboardPrefsConfig::load();
        self.shortcuts.table = ShortcutTable::new(ShortcutsConfig::load(), self.input_cfg.use_super_as_command);
        self.keyboard_light.prefs_changed();
    }

    /// Acción de una combinación. Las de Mission Control ceden ante la tecla elegida en
    /// Escritorio y Dock, que se mira aparte.
    pub fn shortcut_for(&self, mods: &ModifiersState, key: &PressedKey) -> Option<ShortcutAction> {
        let dock = &self.desktop_dock_cfg;
        self.shortcuts.table.action(mods, key).filter(|action| {
            let chosen = match action {
                ShortcutAction::MissionControl => dock.mission_control_key,
                ShortcutAction::AppWindows => dock.app_windows_key,
                ShortcutAction::ShowDesktop => dock.show_desktop_key,
                _ => MissionKey::Default,
            };
            chosen == MissionKey::Default
        })
    }

    pub fn start_shortcut_capture(&mut self, request_id: String) {
        self.shortcuts.capture = Some((request_id, Instant::now()));
    }

    pub fn cancel_shortcut_capture(&mut self) {
        self.shortcuts.capture = None;
    }

    /// Entrega a Ajustes la combinación pulsada. Devuelve si la estaba esperando.
    pub fn capture_shortcut(&mut self, mods: &ModifiersState, key: &PressedKey) -> bool {
        let Some((_, since)) = &self.shortcuts.capture else { return false };
        if since.elapsed() > CAPTURE_TIMEOUT {
            self.shortcuts.capture = None;
            return false;
        }
        // Una modificadora sola: aún falta la tecla.
        let Some(combo) = pressed_combo(mods, key) else { return false };
        let cancelled = combo.key == "Escape" && !(combo.ctrl || combo.alt || combo.logo);
        if let Some((request_id, _)) = self.shortcuts.capture.take() {
            let keys = (!cancelled).then(|| combo.to_string());
            self.ipc_broadcaster.broadcast(&IpcMessage::ShortcutCaptured { request_id, keys });
        }
        true
    }

    /// Ejecuta un atajo. Devuelve `false` si ahora no tiene nada que hacer y la tecla es de la app.
    pub fn run_shortcut(&mut self, action: ShortcutAction, keycode: u32) -> bool {
        use ShortcutAction as A;
        let place = |state: &mut Self, place| state.place_active_window(place);
        tracing::info!("⌨️ Atajo de teclado: {}", action.id());
        match action {
            A::DockAutoHide => {
                let mut cfg = malus_de_common::config::DockConfig::load_or_create_default();
                cfg.auto_hide = !cfg.auto_hide;
                if let Err(err) = cfg.save() {
                    tracing::warn!("no se pudo guardar dock.toml: {err}");
                }
                self.ipc_broadcaster.inject(IpcMessage::ReloadDockConfig);
            }
            A::BrightnessDown => self.media_shortcut(MediaKeyAction::BrightnessDown { fine: false }, keycode),
            A::BrightnessUp => self.media_shortcut(MediaKeyAction::BrightnessUp { fine: false }, keycode),
            A::MissionControl => self.run_mission_action(HotCornerAction::MissionControl),
            A::AppWindows => self.run_mission_action(HotCornerAction::AppWindows),
            A::ShowDesktop => self.run_mission_action(HotCornerAction::ShowDesktop),
            A::NotificationCenter => self.run_mission_action(HotCornerAction::NotificationCenter),
            A::DoNotDisturb => toggle_do_not_disturb(),
            A::SpaceLeft => self.switch_workspace_delta(-1),
            A::SpaceRight => self.switch_workspace_delta(1),
            A::Space1 => self.switch_workspace(0),
            A::Space2 => self.switch_workspace(1),
            A::Space3 => self.switch_workspace(2),
            A::Space4 => self.switch_workspace(3),
            A::Minimize | A::Hide => self.minimize_active_window(),
            A::Fill => return self.snap_active_window(crate::state::SnapMode::Maximize),
            A::Restore => return self.snap_active_window(crate::state::SnapMode::CenterRestore),
            A::LeftHalf => return self.snap_active_window(crate::state::SnapMode::LeftHalf),
            A::RightHalf => return self.snap_active_window(crate::state::SnapMode::RightHalf),
            A::Center => place(self, WindowPlace::Center),
            A::TopHalf => place(self, WindowPlace::Top),
            A::BottomHalf => place(self, WindowPlace::Bottom),
            A::TopLeft => place(self, WindowPlace::TopLeft),
            A::TopRight => place(self, WindowPlace::TopRight),
            A::BottomLeft => place(self, WindowPlace::BottomLeft),
            A::BottomRight => place(self, WindowPlace::BottomRight),
            A::ArrangeLeftRight => place(self, WindowPlace::LeftAndRight),
            A::ArrangeRightLeft => place(self, WindowPlace::RightAndLeft),
            A::ArrangeTopBottom => place(self, WindowPlace::TopAndBottom),
            A::ArrangeBottomTop => place(self, WindowPlace::BottomAndTop),
            A::ArrangeQuarters => place(self, WindowPlace::Quarters),
            A::ArrangeLeftQuarters => place(self, WindowPlace::LeftAndQuarters),
            // En modo Linux el atajo es de la ventana, no de la app.
            A::Quit if self.input_cfg.use_super_as_command => self.quit_active_app(),
            A::Quit => self.close_active_window(),
            A::AutoTiling => self.toggle_auto_tiling(),
            A::DockFocus => self.focus_dock_keyboard(true),
            A::NextWindow => self.focus_next_app_window(),
            A::ContextMenu => {
                let Some(keyboard) = self.seat.get_keyboard() else { return false };
                crate::shortcuts::send_synthetic_menu_key(self, &keyboard);
            }
            A::OpenSettings => {
                // `⌘,` en una app abre sus preferencias; solo es de Ajustes en el escritorio.
                let shared = self.input_cfg.use_super_as_command && self.shortcuts.table.is_factory(action);
                if shared && self.focused_window_app_id().is_some() {
                    return false;
                }
                self.run_malus_app("malus-de-settings", &[]);
            }
            A::Lock => self.lock_session_with_reason("shortcut"),
            A::ClipboardHistory => self.ipc_broadcaster.broadcast(&IpcMessage::ToggleClipboardHistory),
            A::Shelf => self.ipc_broadcaster.broadcast(&IpcMessage::ToggleShelf),
            A::PreviousSource => return self.change_input_source(false),
            A::NextSource => return self.change_input_source(true),
            A::EmojiPicker => self.ipc_broadcaster.broadcast(&IpcMessage::ToggleEmojiPicker),
            A::ScreenshotFull => self.start_full_screenshot(false),
            A::ScreenshotFullClipboard => self.start_full_screenshot(true),
            A::ScreenshotArea => self.start_area_screenshot(false),
            A::ScreenshotAreaClipboard => self.start_area_screenshot(true),
            A::ScreenshotPanel => self.start_interactive_screenshot(),
            A::StopRecording => {
                if self.active_screen_recording.is_none() {
                    return false;
                }
                self.stop_screen_recording();
            }
            A::TextFromScreen => self.start_ocr_screenshot(),
            A::Canopy => self.toggle_canopy(),
            A::CanopyApps => self.toggle_canopy_apps(),
            A::BranchesWindow => self.run_malus_app("malus-de-branches", &["--new-window"]),
            A::IncreaseContrast => {
                let mut cfg = AccessibilityConfig::load();
                cfg.increase_contrast = !cfg.increase_contrast;
                cfg.save();
                set_gsetting("org.gnome.desktop.a11y.interface", "high-contrast", cfg.increase_contrast);
            }
            A::InvertColors => {
                let mut cfg = AccessibilityConfig::load();
                cfg.invert_colors = !cfg.invert_colors;
                cfg.save();
                self.ipc_broadcaster.inject(IpcMessage::ReloadDisplayBrightness);
            }
            A::AccessibilityControls => self.run_malus_app("malus-de-settings", &["--panel", "accessibility"]),
            A::ScreenReader => {
                let mut cfg = AccessibilityConfig::load();
                cfg.voiceover_enabled = !cfg.voiceover_enabled;
                cfg.save();
                set_gsetting(
                    "org.gnome.desktop.a11y.applications",
                    "screen-reader-enabled",
                    cfg.voiceover_enabled,
                );
                if cfg.voiceover_enabled {
                    run(&mut Command::new("orca"));
                } else {
                    run(Command::new("pkill").args(["-x", "orca"]));
                }
            }
        }
        true
    }

    fn media_shortcut(&mut self, action: MediaKeyAction, keycode: u32) {
        let now = Instant::now();
        self.media_keys.register_key_press(keycode, action, now);
        self.execute_media_key_action(action, now);
    }

    fn snap_active_window(&mut self, mode: crate::state::SnapMode) -> bool {
        let Some(window) = self.get_active_window() else { return false };
        let output = self
            .space
            .outputs_for_element(&window)
            .into_iter()
            .next()
            .or_else(|| self.space.outputs().next().cloned());
        let Some(output) = output else { return false };
        let usable = self.usable_zone_for_output(&output);
        crate::state::snap_window(self, &window, mode, usable);
        true
    }

    /// La ventana de la misma app que lleva más tiempo sin usarse: repetirlo las recorre todas.
    fn focus_next_app_window(&mut self) {
        let Some(active) = self.get_active_window().and_then(|w| w.wl_surface().map(|s| s.into_owned())) else {
            return;
        };
        let app = crate::state::app_id_for_surface(&active);
        let next = self
            .space
            .elements()
            .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
            .find(|s| *s != active && app.is_some() && crate::state::app_id_for_surface(s) == app)
            .and_then(|s| self.window_ids.get(&s).copied());
        if let Some(id) = next {
            self.switch_to_window(id);
        }
    }

    /// Pasa a otra fuente de entrada y la anuncia. Devuelve si había otra.
    pub fn change_input_source(&mut self, forward: bool) -> bool {
        let Some(source) = self.key_remap.prefs.neighbour_source(&self.input_cfg, forward) else {
            return false;
        };
        self.apply_keyboard_layout(&source.layout, &source.variant);
        let output = self.preferred_osd_output_name();
        self.media_keys.show_osd(
            output,
            OsdIconKind::Language,
            malus_de_common::i18n::t("compositor.osd.input_source"),
            source.display_name(),
            None,
            false,
            Instant::now(),
        );
        true
    }

    /// La tecla Globo, pulsada y soltada sola.
    pub fn globe_key_tapped(&mut self) {
        if self.is_session_locked() || self.greeter_mode {
            return;
        }
        match self.key_remap.prefs.globe_key_action_idx {
            0 => {
                self.change_input_source(true);
            }
            1 => self.ipc_broadcaster.broadcast(&IpcMessage::ToggleEmojiPicker),
            _ => {}
        }
    }

    /// Corrige lo escrito justo antes de que llegue esta tecla. Devuelve `true` si la tecla ya va
    /// incluida en la corrección y no debe llegar a la app.
    pub fn aid_typing(&mut self, sym: Keysym, keycode: Keycode, mods: &ModifiersState) -> bool {
        if sym.is_modifier_key() || (keysyms::KEY_ISO_Lock..=keysyms::KEY_ISO_Level5_Lock).contains(&sym.raw()) {
            return false;
        }
        let dead = (keysyms::KEY_dead_grave..=keysyms::KEY_dead_greek).contains(&sym.raw())
            || sym.raw() == keysyms::KEY_Multi_key;
        let composing = std::mem::replace(&mut self.shortcuts.after_dead_key, dead);
        if dead || composing || mods.ctrl || mods.alt || mods.logo {
            return false;
        }
        let Some(key) = sym.key_char() else { return false };
        let Some(field) = self.text_inputs.field() else { return false };
        let Some(edit) = crate::typing_aids::edit_for_key(&self.key_remap.prefs, field, key) else {
            return false;
        };
        self.text_inputs.edit(edit.delete_before, &edit.insert);
        if edit.replaces_key {
            self.shortcuts.replaced.insert(keycode);
        }
        edit.replaces_key
    }

    /// Una tecla soltada cuya pulsación no llegó a la app.
    pub fn release_was_replaced(&mut self, keycode: Keycode) -> bool {
        self.shortcuts.replaced.remove(&keycode)
    }

    /// Escribe `text` en la ventana activa en cuanto recupere el foco; si su app no usa
    /// `text-input`, lo pega.
    pub fn tick_pending_text(&mut self) {
        let Some((text, since)) = self.pending_text.take() else { return };
        let elapsed = since.elapsed();
        if elapsed > Duration::from_millis(1500) {
            return;
        }
        // Margen para que la app active su campo al recibir el foco.
        let focus = self.seat.get_keyboard().and_then(|k| k.current_focus()).filter(|f| f.is_alive());
        let in_window = focus.is_some_and(|f| self.window_for_surface(&f).is_some());
        if elapsed < Duration::from_millis(120) || !in_window {
            self.pending_text = Some((text, since));
            return;
        }
        if !self.text_inputs.edit(0, &text) {
            self.ipc_broadcaster.broadcast(&IpcMessage::PasteText { text });
        }
    }
}

fn toggle_do_not_disturb() {
    use malus_de_common::config::FocusConfig;
    let mut cfg = FocusConfig::load();
    let active = !cfg.is_active_now();
    cfg.active_focus_id = active.then(|| "do-not-disturb".to_string());
    cfg.active_until = None;
    if let Err(err) = cfg.save() {
        tracing::warn!("no se pudo guardar focus.toml: {err}");
    }
    set_gsetting("org.gnome.desktop.notifications", "show-banners", !active);
}

impl MalusState {
    /// Aplica las teclas reasignadas en Ajustes. `None`: no llega a nadie.
    pub fn translate_key(&mut self, keyboard: &str, keycode: Keycode, pressed: bool) -> Option<Keycode> {
        use crate::key_remap::Translated;
        let chord = self.seat.get_keyboard().is_some_and(|k| {
            let mods = k.modifier_state();
            mods.ctrl || mods.alt || mods.logo
        });
        match self.key_remap.translate(keyboard, keycode.raw(), pressed, chord) {
            Translated::Key(code) => Some(Keycode::new(code)),
            Translated::Swallow => None,
            Translated::GlobeTap => {
                self.globe_key_tapped();
                None
            }
        }
    }
}

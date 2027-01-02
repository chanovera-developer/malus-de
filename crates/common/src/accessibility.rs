//! Ajustes de accesibilidad (`~/.config/malus-de/accessibility-settings.toml`): los escribe Ajustes
//! y los controles del Centro de Control, y los lee quien los aplica.

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::login_window::Aid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AccessibilityConfig {
    // Visión
    pub voiceover_enabled: bool,
    pub zoom_shortcuts: bool,
    pub zoom_trackpad_gesture: bool,
    pub zoom_scroll_gesture: bool,
    pub zoom_modifier_idx: usize,
    pub zoom_style_idx: usize,
    pub hover_text: bool,
    pub hover_color: bool,
    pub hover_typing: bool,
    pub invert_colors: bool,
    pub invert_mode_smart: bool,
    pub increase_contrast: bool,
    pub show_borders: bool,
    pub differentiate_without_color: bool,
    pub dim_flashing_lights: bool,
    pub show_window_title_icons: bool,
    pub display_contrast: f64,
    pub text_scale_factor: f64,
    pub menubar_size_large: bool,
    pub prefer_horizontal_text: bool,
    pub shake_mouse_to_locate: bool,
    pub cursor_size: i32,
    pub color_filters_enabled: bool,
    pub color_filter_type_idx: usize,
    pub color_filter_intensity: f64,
    // Movimiento
    pub reduce_motion: bool,
    pub autoplay_animated_images: bool,
    pub prefer_non_blinking_cursor: bool,
    // Lectura y voz
    pub accessibility_reader: bool,
    pub speak_selection: bool,
    pub speak_item_under_pointer: bool,
    pub speak_announcements: bool,
    pub speak_while_typing: bool,
    pub voice_lang_idx: usize,
    pub system_voice_idx: usize,
    pub detect_languages: bool,
    pub custom_pronunciations: bool,
    pub audio_descriptions: bool,
    // Físico y motriz
    pub voice_control_enabled: bool,
    pub voice_control_show_hints: bool,
    pub voice_control_play_sound: bool,
    pub voice_control_overlay_idx: usize,
    pub full_keyboard_access: bool,
    pub sticky_keys: bool,
    pub slow_keys: bool,
    pub onscreen_keyboard: bool,
    pub double_click_speed: f64,
    pub spring_loading: bool,
    pub spring_loading_speed: f64,
    pub ignore_trackpad_with_mouse: bool,
    pub mouse_keys: bool,
    pub alternate_pointer_actions: bool,
    pub head_pointer: bool,
    pub switch_control_enabled: bool,
    pub switch_auto_scan: bool,
    // Audición
    pub flash_screen_on_alert: bool,
    pub mono_audio: bool,
    pub background_sounds: bool,
    pub background_sound_idx: usize,
    pub background_sound_volume: f64,
    pub headphone_accommodations: bool,
    pub headphone_tune_idx: usize,
    pub headphone_boost_level: f64,
    pub caption_style_idx: usize,
    pub prefer_sdh_captions: bool,
    pub auto_captions_on_lang_mismatch: bool,
    pub show_captions_on_mute: bool,
    pub show_captions_on_skip_back: bool,
    pub apply_captions_to_all_apps: bool,
    pub live_captions_enabled: bool,
    pub live_captions_font_pt: u32,
    // Lectura / General
    pub live_speech_enabled: bool,
    pub siri_detect_atypical_speech: bool,
    pub siri_spoken_responses_idx: usize,
    pub shortcut_enabled_mask: u32,
    pub shortcut_speak_menu: bool,
}

impl Default for AccessibilityConfig {
    fn default() -> Self {
        Self {
            voiceover_enabled: false,
            zoom_shortcuts: false,
            zoom_trackpad_gesture: false,
            zoom_scroll_gesture: false,
            zoom_modifier_idx: 0,
            zoom_style_idx: 0,
            hover_text: false,
            hover_color: false,
            hover_typing: false,
            invert_colors: false,
            invert_mode_smart: true,
            increase_contrast: false,
            show_borders: false,
            differentiate_without_color: false,
            dim_flashing_lights: false,
            show_window_title_icons: false,
            display_contrast: 0.0,
            text_scale_factor: 1.0,
            menubar_size_large: false,
            prefer_horizontal_text: false,
            shake_mouse_to_locate: true,
            cursor_size: 24,
            color_filters_enabled: false,
            color_filter_type_idx: 0,
            color_filter_intensity: 0.8,
            reduce_motion: false,
            autoplay_animated_images: true,
            prefer_non_blinking_cursor: false,
            accessibility_reader: false,
            speak_selection: false,
            speak_item_under_pointer: false,
            speak_announcements: false,
            speak_while_typing: false,
            voice_lang_idx: 0,
            system_voice_idx: 0,
            detect_languages: true,
            custom_pronunciations: false,
            audio_descriptions: false,
            voice_control_enabled: false,
            voice_control_show_hints: true,
            voice_control_play_sound: false,
            voice_control_overlay_idx: 0,
            full_keyboard_access: false,
            sticky_keys: false,
            slow_keys: false,
            onscreen_keyboard: false,
            double_click_speed: 0.7,
            spring_loading: true,
            spring_loading_speed: 0.5,
            ignore_trackpad_with_mouse: false,
            mouse_keys: false,
            alternate_pointer_actions: false,
            head_pointer: false,
            switch_control_enabled: false,
            switch_auto_scan: true,
            flash_screen_on_alert: false,
            mono_audio: false,
            background_sounds: false,
            background_sound_idx: 0,
            background_sound_volume: 0.65,
            headphone_accommodations: false,
            headphone_tune_idx: 0,
            headphone_boost_level: 0.0,
            caption_style_idx: 0,
            prefer_sdh_captions: false,
            auto_captions_on_lang_mismatch: true,
            show_captions_on_mute: true,
            show_captions_on_skip_back: true,
            apply_captions_to_all_apps: false,
            live_captions_enabled: false,
            live_captions_font_pt: 32,
            live_speech_enabled: false,
            siri_detect_atypical_speech: false,
            siri_spoken_responses_idx: 0,
            shortcut_enabled_mask: 0xFFFF_FFFF,
            shortcut_speak_menu: true,
        }
    }
}

impl AccessibilityConfig {
    pub fn config_path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(".config/malus-de/accessibility-settings.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    /// Lo guarda y, si cambia algo del teclado, el puntero o el zoom, se lo dice al compositor.
    pub fn save(&self) {
        let path = Self::config_path();
        let aids = InputAids::from(self);
        let changed = InputAids::from(&Self::load()) != aids;
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = toml::to_string_pretty(self) {
            let _ = fs::write(path, raw);
        }
        if changed {
            aids.apply(None);
        }
    }
}

/// La tecla que, mantenida, hace que la rueda agrande la pantalla. En el orden en que se ofrecen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomModifier {
    #[default]
    Control,
    Option,
    Command,
}

/// Estilo visual del zoom de accesibilidad. En el orden en que se ofrecen en Ajustes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoomStyle {
    #[default]
    FullScreen,
    SplitScreen,
    PictureInPicture,
}

/// Las ayudas que hace el compositor con el teclado, el puntero y la pantalla.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InputAids {
    pub sticky: bool,
    pub slow: bool,
    pub mouse: bool,
    pub zoom_keys: bool,
    pub zoom_wheel: Option<ZoomModifier>,
    pub zoom_trackpad: bool,
    pub zoom_style: ZoomStyle,
}

impl InputAids {
    /// Se las da al compositor. `zoomed`: además, agranda ya la pantalla o la deja como estaba.
    pub fn apply(self, zoomed: Option<bool>) {
        let _ = crate::ipc::IpcClient::send_command(crate::ipc::IpcMessage::SetInputAids { aids: self, zoomed });
    }

    /// Las de la ventana de inicio de sesión, donde el zoom es todo o nada.
    pub fn of_login(on: impl Fn(Aid) -> bool) -> Self {
        Self {
            sticky: on(Aid::StickyKeys),
            slow: on(Aid::SlowKeys),
            mouse: on(Aid::MouseKeys),
            zoom_keys: on(Aid::Zoom),
            zoom_wheel: on(Aid::Zoom).then_some(ZoomModifier::Control),
            zoom_trackpad: false,
            zoom_style: ZoomStyle::FullScreen,
        }
    }
}

impl From<&AccessibilityConfig> for InputAids {
    fn from(cfg: &AccessibilityConfig) -> Self {
        let modifier = [ZoomModifier::Control, ZoomModifier::Option, ZoomModifier::Command];
        let style = [ZoomStyle::FullScreen, ZoomStyle::SplitScreen, ZoomStyle::PictureInPicture];
        Self {
            sticky: cfg.sticky_keys,
            slow: cfg.slow_keys,
            mouse: cfg.mouse_keys,
            zoom_keys: cfg.zoom_shortcuts,
            zoom_wheel: cfg.zoom_scroll_gesture.then(|| modifier.get(cfg.zoom_modifier_idx).copied().unwrap_or_default()),
            zoom_trackpad: cfg.zoom_trackpad_gesture,
            zoom_style: style.get(cfg.zoom_style_idx).copied().unwrap_or_default(),
        }
    }
}

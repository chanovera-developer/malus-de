//! Catálogo de los controles que se pueden poner en el Centro de Control y en la barra de menús.

use serde::{Deserialize, Serialize};

use crate::i18n::{t_for, Language};

type Span = (u8, u8);

const CONNECTION: &[Span] = &[(1, 1), (2, 1), (2, 2)];
const BUTTON: &[Span] = &[(1, 1), (2, 1)];
const SLIDER: &[Span] = &[(2, 1), (4, 1)];
const MEDIA: &[Span] = &[(2, 2), (4, 2)];
const SQUARE: &[Span] = &[(2, 2)];

/// Categorías de la galería, en el orden de su barra lateral.
macro_rules! categories {
    ($($variant:ident $id:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ControlCategory {
            $($variant,)*
        }

        impl ControlCategory {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)*
                }
            }

            pub fn display_name(self, es: bool) -> &'static str {
                let key = match self {
                    $(Self::$variant => concat!("config_ui.category_", $id),)*
                };
                t_for(if es { Language::Es } else { Language::En }, key)
            }
        }
    };
}

categories! {
    NowPlaying "now_playing",
    Shortcuts "shortcuts",
    Battery "battery",
    Lock "lock",
    FastUser "fast_user",
    Capture "capture",
    Home "home",
    Connectivity "connectivity",
    Focus "focus",
    Desktop "desktop",
    Notes "notes",
    VoiceNotes "voice_notes",
    Display "display",
    Clock "clock",
    Performance "performance",
    Sound "sound",
    Keyboard "keyboard",
    Utilities "utilities",
    A11y "a11y",
    A11yHearing "a11y_hearing",
    A11yMotor "a11y_motor",
    A11yVision "a11y_vision",
}

/// Una fila por control: variante, identificador (el que se guarda en los `.toml`), categoría,
/// tamaño con el que se añade, tamaños posibles y si Malus DE ya sabe hacerlo.
macro_rules! controls {
    ($($variant:ident $id:literal $category:ident $span:expr, $sizes:ident, $ready:literal;)*) => {
        /// Controles del Centro de Control estilo macOS Tahoe.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum ControlWidgetKind {
            $(#[serde(rename = $id)] $variant,)*
        }

        impl ControlWidgetKind {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id,)*
                }
            }

            pub fn display_name(self, es: bool) -> &'static str {
                let key = match self {
                    $(Self::$variant => concat!("config_ui.widget_", $id),)*
                };
                t_for(if es { Language::Es } else { Language::En }, key)
            }

            pub fn category(self) -> ControlCategory {
                match self {
                    $(Self::$variant => ControlCategory::$category,)*
                }
            }

            /// Tamaño (columnas × filas) con el que se añade.
            pub fn default_span(self) -> Span {
                match self {
                    $(Self::$variant => $span,)*
                }
            }

            /// Tamaños (columnas × filas) entre los que se puede cambiar en «Editar controles».
            pub fn sizes(self) -> &'static [Span] {
                match self {
                    $(Self::$variant => $sizes,)*
                }
            }

            /// Si Malus DE ya tiene la función. Los que no, salen atenuados en la galería.
            pub fn is_implemented(self) -> bool {
                match self {
                    $(Self::$variant => $ready,)*
                }
            }
        }
    };
}

controls! {
    Wifi "wifi" Connectivity (2, 1), CONNECTION, true;
    Bluetooth "bluetooth" Connectivity (2, 1), CONNECTION, true;
    AirDrop "air_drop" Connectivity (2, 1), BUTTON, true;
    NowPlaying "now_playing" NowPlaying (2, 2), MEDIA, true;
    StageManager "stage_manager" Desktop (1, 1), BUTTON, true;
    ScreenMirroring "screen_mirroring" Display (1, 1), BUTTON, true;
    DarkMode "dark_mode" Display (1, 1), BUTTON, true;
    DesktopFinder "desktop_finder" Desktop (1, 1), BUTTON, true;
    Focus "focus" Focus (2, 1), BUTTON, true;
    Display "display" Display (4, 1), SLIDER, true;
    Sound "sound" Sound (4, 1), SLIDER, true;
    Clipboard "clipboard" Utilities (2, 1), BUTTON, true;
    PowerProfile "power_profile" Performance (2, 1), BUTTON, true;
    Battery "battery" Battery (2, 1), BUTTON, true;
    OpenApp "open_app" Shortcuts (1, 1), BUTTON, true;
    RunShortcut "run_shortcut" Shortcuts (2, 1), BUTTON, false;
    MenuBarCollection "menu_bar_collection" Shortcuts (1, 1), BUTTON, false;
    LockScreen "lock_screen" Lock (1, 1), BUTTON, true;
    ScreenSaver "screen_saver" Lock (1, 1), BUTTON, false;
    SleepDisplays "sleep_displays" Lock (1, 1), BUTTON, true;
    FastUserSwitching "fast_user_switching" FastUser (1, 1), BUTTON, true;
    CaptureToolbar "capture_toolbar" Capture (1, 1), BUTTON, true;
    CaptureCustom "capture_custom" Capture (1, 1), BUTTON, true;
    CaptureScreen "capture_screen" Capture (1, 1), BUTTON, true;
    CaptureSelection "capture_selection" Capture (1, 1), BUTTON, true;
    RecordCustom "record_custom" Capture (1, 1), BUTTON, true;
    RecordScreen "record_screen" Capture (1, 1), BUTTON, true;
    RecordSelection "record_selection" Capture (1, 1), BUTTON, true;
    HomeScene "home_scene" Home (2, 2), SQUARE, false;
    Home "home" Home (1, 1), BUTTON, false;
    TileLeftRight "tile_left_right" Desktop (2, 1), BUTTON, true;
    TileLeftQuarters "tile_left_quarters" Desktop (2, 1), BUTTON, true;
    TileQuarters "tile_quarters" Desktop (2, 1), BUTTON, true;
    MissionControl "mission_control" Desktop (1, 1), BUTTON, true;
    ShowDesktop "show_desktop" Desktop (1, 1), BUTTON, true;
    DockAutoHide "dock_auto_hide" Desktop (1, 1), BUTTON, true;
    AppWindows "app_windows" Desktop (1, 1), BUTTON, true;
    QuickNote "quick_note" Notes (1, 1), BUTTON, true;
    VoiceNote "voice_note" VoiceNotes (1, 1), BUTTON, true;
    NightShift "night_shift" Display (1, 1), BUTTON, true;
    TrueTone "true_tone" Display (1, 1), BUTTON, false;
    Alarm "alarm" Clock (1, 1), BUTTON, true;
    Stopwatch "stopwatch" Clock (1, 1), BUTTON, true;
    Timer "timer" Clock (1, 1), BUTTON, true;
    IdentifyMusic "identify_music" Sound (2, 1), BUTTON, false;
    KeyboardBrightness "keyboard_brightness" Keyboard (2, 1), SLIDER, true;
    Calculator "calculator" Utilities (1, 1), BUTTON, true;
    PrintCenter "print_center" Utilities (1, 1), BUTTON, true;
    VoiceShortcuts "voice_shortcuts" A11y (1, 1), BUTTON, false;
    A11yShortcuts "a11y_shortcuts" A11y (1, 1), BUTTON, true;
    LiveSpeech "live_speech" A11y (1, 1), BUTTON, true;
    BackgroundSounds "background_sounds" A11yHearing (1, 1), BUTTON, true;
    Hearing "hearing" A11yHearing (1, 1), BUTTON, true;
    LiveCaptions "live_captions" A11yHearing (1, 1), BUTTON, false;
    FullKeyboardAccess "full_keyboard_access" A11yMotor (1, 1), BUTTON, false;
    VoiceControl "voice_control" A11yMotor (1, 1), BUTTON, false;
    HeadPointer "head_pointer" A11yMotor (1, 1), BUTTON, false;
    OnScreenKeyboard "on_screen_keyboard" A11yMotor (1, 1), BUTTON, false;
    SlowKeys "slow_keys" A11yMotor (1, 1), BUTTON, false;
    MouseKeys "mouse_keys" A11yMotor (1, 1), BUTTON, false;
    StickyKeys "sticky_keys" A11yMotor (1, 1), BUTTON, false;
    ColorFilters "color_filters" A11yVision (1, 1), BUTTON, false;
    HoverText "hover_text" A11yVision (1, 1), BUTTON, false;
    DimFlashing "dim_flashing" A11yVision (1, 1), BUTTON, false;
    IncreaseContrast "increase_contrast" A11yVision (1, 1), BUTTON, true;
    HoverTyping "hover_typing" A11yVision (1, 1), BUTTON, false;
    SmartInvert "smart_invert" A11yVision (1, 1), BUTTON, false;
    InvertColors "invert_colors" A11yVision (1, 1), BUTTON, true;
    ShowBorders "show_borders" A11yVision (1, 1), BUTTON, false;
    ReduceMotion "reduce_motion" A11yVision (1, 1), BUTTON, true;
    ReduceTransparency "reduce_transparency" A11yVision (1, 1), BUTTON, true;
    ScreenReader "screen_reader" A11yVision (1, 1), BUTTON, true;
    Zoom "zoom" A11yVision (1, 1), BUTTON, false;
}

impl ControlWidgetKind {
    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "airdrop" => Some(Self::AirDrop),
            "window_tiling" => Some(Self::StageManager),
            id => Self::ALL.iter().copied().find(|kind| kind.id() == id),
        }
    }

    /// Los controles de siempre están en un solo sitio: en la barra o en el Centro de Control. Los
    /// demás pueden estar en los dos, como en macOS.
    pub fn lives_in_one_place(self) -> bool {
        use ControlWidgetKind::*;
        matches!(
            self,
            Wifi | Bluetooth | AirDrop | NowPlaying | StageManager | ScreenMirroring | DarkMode
                | DesktopFinder | Focus | Display | Sound | Clipboard
        )
    }

    /// Nombre que cabe dentro de la pastilla: el corto si lo tiene y, si no, el normal.
    pub fn tile_name(self, es: bool) -> &'static str {
        let key = match self {
            Self::PowerProfile => "config_ui.widget_short_power_profile",
            Self::RunShortcut => "config_ui.widget_short_run_shortcut",
            Self::MenuBarCollection => "config_ui.widget_short_menu_bar_collection",
            Self::ScreenSaver => "config_ui.widget_short_screen_saver",
            Self::SleepDisplays => "config_ui.widget_short_sleep_displays",
            Self::FastUserSwitching => "config_ui.widget_short_fast_user_switching",
            Self::CaptureToolbar => "config_ui.widget_short_capture_toolbar",
            Self::TileLeftRight => "config_ui.widget_short_tile_left_right",
            Self::TileLeftQuarters => "config_ui.widget_short_tile_left_quarters",
            Self::TileQuarters => "config_ui.widget_short_tile_quarters",
            Self::DockAutoHide => "config_ui.widget_short_dock_auto_hide",
            Self::AppWindows => "config_ui.widget_short_app_windows",
            Self::VoiceShortcuts => "config_ui.widget_short_voice_shortcuts",
            Self::A11yShortcuts => "config_ui.widget_short_a11y_shortcuts",
            Self::BackgroundSounds => "config_ui.widget_short_background_sounds",
            Self::HeadPointer => "config_ui.widget_short_head_pointer",
            Self::ColorFilters => "config_ui.widget_short_color_filters",
            Self::HoverText => "config_ui.widget_short_hover_text",
            Self::DimFlashing => "config_ui.widget_short_dim_flashing",
            _ => return self.display_name(es),
        };
        t_for(if es { Language::Es } else { Language::En }, key)
    }
}

/// Lo que la galería propone bajo «Sugerencias», en tres columnas: dos redondos seguidos comparten una.
pub const SUGGESTED_CONTROLS: &[ControlWidgetKind] = &[
    ControlWidgetKind::PowerProfile,
    ControlWidgetKind::Alarm,
    ControlWidgetKind::Stopwatch,
    ControlWidgetKind::TileLeftRight,
    ControlWidgetKind::VoiceNote,
    ControlWidgetKind::QuickNote,
    ControlWidgetKind::NightShift,
    ControlWidgetKind::SleepDisplays,
    ControlWidgetKind::TileQuarters,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_has_names_sizes_and_a_stable_id() {
        let mut ids = std::collections::HashSet::new();
        for &kind in ControlWidgetKind::ALL {
            assert!(ids.insert(kind.id()), "identificador repetido: {}", kind.id());
            assert_eq!(ControlWidgetKind::from_id(kind.id()), Some(kind));
            assert!(kind.sizes().contains(&kind.default_span()), "{kind:?}");
            for es in [true, false] {
                for name in [kind.display_name(es), kind.tile_name(es)] {
                    assert!(!name.is_empty() && !name.contains("config_ui."), "{kind:?}: {name}");
                }
            }
            let raw = toml::Value::try_from(kind).expect("serializar");
            assert_eq!(raw.as_str(), Some(kind.id()));
        }
    }

    #[test]
    fn every_category_has_a_name_and_some_control() {
        for &category in ControlCategory::ALL {
            assert!(!category.display_name(true).contains("config_ui."), "{category:?}");
            assert!(!category.display_name(false).contains("config_ui."), "{category:?}");
            assert!(ControlWidgetKind::ALL.iter().any(|k| k.category() == category), "{category:?}");
        }
    }

    #[test]
    fn suggestions_can_be_used() {
        assert!(SUGGESTED_CONTROLS.iter().all(|k| k.is_implemented()));
    }
}

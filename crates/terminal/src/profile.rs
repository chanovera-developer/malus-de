//! Perfiles de color, temas del sistema y configuración persistente (`~/.config/malus-de/terminal.toml`).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        let s = hex.trim().trim_start_matches('#');
        if s.len() != 6 {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    pub fn as_f64(self) -> (f64, f64, f64) {
        (
            self.r as f64 / 255.0,
            self.g as f64 / 255.0,
            self.b as f64 / 255.0,
        )
    }

    pub fn is_dark(self) -> bool {
        let luma = 0.2126 * (self.r as f64) + 0.7152 * (self.g as f64) + 0.0722 * (self.b as f64);
        luma < 128.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TabTitleMode {
    FolderName,
    ShortPath,
    #[default]
    FolderAndProcess,
    ProcessOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    #[default]
    Block,
    Bar,
    Underline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorPalette {
    pub id: &'static str,
    pub label: &'static str,
    pub is_dark: bool,
    pub bg: Rgb,
    pub fg: Rgb,
    pub cursor: Rgb,
    pub selection_bg: Rgb,
    pub ansi: [Rgb; 16],
    pub syntax_valid_cmd: Rgb,
    pub syntax_invalid_cmd: Rgb,
    pub syntax_flag: Rgb,
    pub syntax_string: Rgb,
    pub syntax_variable: Rgb,
    pub syntax_operator: Rgb,
    pub syntax_comment: Rgb,
    pub ghost_text: Rgb,
}

#[derive(Debug, Clone)]
pub struct ResolvedTheme {
    pub palette: ColorPalette,
    pub bg_alpha: f64,
    pub blur_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalConfig {
    pub theme_mode: ThemeMode,
    /// `"auto"` sigue Malus Glass Claro/Oscuro; cualquier otro ID aplica un perfil independiente.
    pub profile_id: String,
    pub custom_bg: Option<String>,
    pub custom_fg: Option<String>,
    pub custom_cursor: Option<String>,
    pub opacity: f64,
    pub blur_enabled: bool,
    pub font_family: String,
    pub font_size: f64,
    pub cursor_style: CursorStyle,
    pub tab_title_mode: TabTitleMode,
    pub marquee_enabled: bool,
    pub autosuggestions_enabled: bool,
    pub syntax_highlighting_enabled: bool,
    pub notify_long_commands_secs: u64,
    pub scrollback_lines: usize,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::Dark,
            profile_id: "auto".to_string(),
            custom_bg: None,
            custom_fg: None,
            custom_cursor: None,
            opacity: 0.68,
            blur_enabled: true,
            font_family: "JetBrains Mono".to_string(),
            font_size: 13.0,
            cursor_style: CursorStyle::Block,
            tab_title_mode: TabTitleMode::FolderAndProcess,
            marquee_enabled: true,
            autosuggestions_enabled: true,
            syntax_highlighting_enabled: true,
            notify_long_commands_secs: 3,
            scrollback_lines: 10_000,
        }
    }
}

impl TerminalConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("malus-de").join("terminal.toml")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cfg: Self = toml::from_str(&raw).unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&Self::config_path())
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut copy = self.clone();
        copy.sanitize();
        let data = toml::to_string_pretty(&copy)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(path, data)
    }

    pub fn sanitize(&mut self) {
        self.opacity = self.opacity.clamp(0.45, 1.0);
        self.font_size = self.font_size.clamp(9.0, 28.0);
        self.scrollback_lines = self.scrollback_lines.clamp(500, 100_000);
        if self.font_family.trim().is_empty() {
            self.font_family = "Monospace".to_string();
        }
    }

    /// Resuelve la paleta efectiva combinando el tema del sistema, el perfil independiente
    /// elegido por el usuario, colores personalizados y la accesibilidad del escritorio.
    pub fn resolve_theme(&self, system_dark: bool, reduce_transparency: bool) -> ResolvedTheme {
        let prefer_dark = match self.theme_mode {
            ThemeMode::System => system_dark,
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        };

        let mut palette = if self.profile_id == "auto" {
            if prefer_dark {
                palette_malus_glass_dark()
            } else {
                palette_malus_glass_light()
            }
        } else {
            builtin_palettes()
                .into_iter()
                .find(|p| p.id == self.profile_id)
                .unwrap_or_else(|| {
                    if prefer_dark {
                        palette_malus_glass_dark()
                    } else {
                        palette_malus_glass_light()
                    }
                })
        };

        if let Some(bg) = self.custom_bg.as_deref().and_then(Rgb::from_hex) {
            palette.bg = bg;
            palette.is_dark = bg.is_dark();
        }
        if let Some(fg) = self.custom_fg.as_deref().and_then(Rgb::from_hex) {
            palette.fg = fg;
        }
        if let Some(cur) = self.custom_cursor.as_deref().and_then(Rgb::from_hex) {
            palette.cursor = cur;
        }

        let blur_active = self.blur_enabled && !reduce_transparency;
        let bg_alpha = if reduce_transparency {
            1.0
        } else {
            self.opacity.clamp(0.45, 1.0)
        };

        ResolvedTheme {
            palette,
            bg_alpha,
            blur_active,
        }
    }
}

pub fn builtin_palettes() -> Vec<ColorPalette> {
    vec![
        palette_malus_glass_dark(),
        palette_malus_glass_light(),
        palette_obsidian(),
        palette_basic_light(),
        palette_tokyo_night(),
        palette_catppuccin_mocha(),
        palette_solarized_dark(),
        palette_solarized_light(),
    ]
}

pub fn palette_malus_glass_dark() -> ColorPalette {
    ColorPalette {
        id: "malus_glass_dark",
        label: "Malus Glass (Oscuro)",
        is_dark: true,
        bg: Rgb::new(30, 30, 34),
        fg: Rgb::new(236, 240, 248),
        cursor: Rgb::new(72, 168, 255),
        selection_bg: Rgb::new(41, 130, 235),
        ansi: [
            Rgb::new(30, 33, 42),
            Rgb::new(255, 95, 87),
            Rgb::new(52, 211, 121),
            Rgb::new(255, 206, 92),
            Rgb::new(76, 166, 255),
            Rgb::new(196, 132, 255),
            Rgb::new(90, 216, 245),
            Rgb::new(212, 218, 228),
            Rgb::new(112, 120, 138),
            Rgb::new(255, 122, 114),
            Rgb::new(94, 232, 154),
            Rgb::new(255, 222, 130),
            Rgb::new(116, 190, 255),
            Rgb::new(216, 166, 255),
            Rgb::new(134, 232, 255),
            Rgb::new(250, 252, 255),
        ],
        syntax_valid_cmd: Rgb::new(66, 218, 132),
        syntax_invalid_cmd: Rgb::new(255, 102, 94),
        syntax_flag: Rgb::new(102, 196, 255),
        syntax_string: Rgb::new(255, 208, 104),
        syntax_variable: Rgb::new(204, 146, 255),
        syntax_operator: Rgb::new(244, 142, 196),
        syntax_comment: Rgb::new(126, 136, 154),
        ghost_text: Rgb::new(132, 144, 166),
    }
}

pub fn palette_malus_glass_light() -> ColorPalette {
    ColorPalette {
        id: "malus_glass_light",
        label: "Malus Glass (Claro)",
        is_dark: false,
        bg: Rgb::new(246, 246, 248),
        fg: Rgb::new(28, 30, 36),
        cursor: Rgb::new(0, 113, 227),
        selection_bg: Rgb::new(178, 215, 255),
        ansi: [
            Rgb::new(28, 30, 36),
            Rgb::new(215, 48, 42),
            Rgb::new(22, 142, 72),
            Rgb::new(176, 116, 0),
            Rgb::new(0, 102, 204),
            Rgb::new(146, 64, 216),
            Rgb::new(14, 132, 160),
            Rgb::new(110, 116, 128),
            Rgb::new(142, 148, 162),
            Rgb::new(236, 70, 62),
            Rgb::new(34, 168, 90),
            Rgb::new(204, 136, 0),
            Rgb::new(26, 126, 234),
            Rgb::new(168, 88, 236),
            Rgb::new(28, 156, 186),
            Rgb::new(16, 18, 22),
        ],
        syntax_valid_cmd: Rgb::new(18, 136, 68),
        syntax_invalid_cmd: Rgb::new(212, 42, 38),
        syntax_flag: Rgb::new(0, 98, 204),
        syntax_string: Rgb::new(174, 106, 0),
        syntax_variable: Rgb::new(134, 52, 208),
        syntax_operator: Rgb::new(182, 54, 128),
        syntax_comment: Rgb::new(120, 126, 140),
        ghost_text: Rgb::new(134, 140, 154),
    }
}

pub fn palette_obsidian() -> ColorPalette {
    let mut p = palette_malus_glass_dark();
    p.id = "obsidian";
    p.label = "Obsidian (Pro)";
    p.bg = Rgb::new(8, 9, 12);
    p.fg = Rgb::new(242, 244, 248);
    p
}

pub fn palette_basic_light() -> ColorPalette {
    let mut p = palette_malus_glass_light();
    p.id = "basic_light";
    p.label = "Basic (Claro)";
    p.bg = Rgb::new(255, 255, 255);
    p
}

pub fn palette_tokyo_night() -> ColorPalette {
    ColorPalette {
        id: "tokyo_night",
        label: "Tokyo Night",
        is_dark: true,
        bg: Rgb::new(26, 27, 38),
        fg: Rgb::new(192, 202, 245),
        cursor: Rgb::new(122, 162, 247),
        selection_bg: Rgb::new(51, 70, 124),
        ansi: [
            Rgb::new(21, 22, 30),
            Rgb::new(247, 118, 142),
            Rgb::new(158, 206, 106),
            Rgb::new(224, 175, 104),
            Rgb::new(122, 162, 247),
            Rgb::new(187, 154, 247),
            Rgb::new(125, 207, 255),
            Rgb::new(169, 177, 214),
            Rgb::new(65, 72, 104),
            Rgb::new(247, 118, 142),
            Rgb::new(158, 206, 106),
            Rgb::new(224, 175, 104),
            Rgb::new(122, 162, 247),
            Rgb::new(187, 154, 247),
            Rgb::new(125, 207, 255),
            Rgb::new(192, 202, 245),
        ],
        syntax_valid_cmd: Rgb::new(158, 206, 106),
        syntax_invalid_cmd: Rgb::new(247, 118, 142),
        syntax_flag: Rgb::new(125, 207, 255),
        syntax_string: Rgb::new(224, 175, 104),
        syntax_variable: Rgb::new(187, 154, 247),
        syntax_operator: Rgb::new(137, 221, 255),
        syntax_comment: Rgb::new(86, 95, 137),
        ghost_text: Rgb::new(98, 108, 148),
    }
}

pub fn palette_catppuccin_mocha() -> ColorPalette {
    ColorPalette {
        id: "catppuccin_mocha",
        label: "Catppuccin Mocha",
        is_dark: true,
        bg: Rgb::new(30, 30, 46),
        fg: Rgb::new(205, 214, 244),
        cursor: Rgb::new(245, 224, 220),
        selection_bg: Rgb::new(88, 91, 112),
        ansi: [
            Rgb::new(69, 71, 90),
            Rgb::new(243, 139, 168),
            Rgb::new(166, 227, 161),
            Rgb::new(249, 226, 175),
            Rgb::new(137, 180, 250),
            Rgb::new(245, 194, 231),
            Rgb::new(148, 226, 213),
            Rgb::new(186, 194, 222),
            Rgb::new(88, 91, 112),
            Rgb::new(243, 139, 168),
            Rgb::new(166, 227, 161),
            Rgb::new(249, 226, 175),
            Rgb::new(137, 180, 250),
            Rgb::new(245, 194, 231),
            Rgb::new(148, 226, 213),
            Rgb::new(166, 173, 200),
        ],
        syntax_valid_cmd: Rgb::new(166, 227, 161),
        syntax_invalid_cmd: Rgb::new(243, 139, 168),
        syntax_flag: Rgb::new(137, 220, 235),
        syntax_string: Rgb::new(249, 226, 175),
        syntax_variable: Rgb::new(203, 166, 247),
        syntax_operator: Rgb::new(245, 194, 231),
        syntax_comment: Rgb::new(108, 112, 134),
        ghost_text: Rgb::new(127, 132, 156),
    }
}

pub fn palette_solarized_dark() -> ColorPalette {
    ColorPalette {
        id: "solarized_dark",
        label: "Solarized Dark",
        is_dark: true,
        bg: Rgb::new(0, 43, 54),
        fg: Rgb::new(131, 148, 150),
        cursor: Rgb::new(147, 161, 161),
        selection_bg: Rgb::new(7, 54, 66),
        ansi: [
            Rgb::new(7, 54, 66),
            Rgb::new(220, 50, 47),
            Rgb::new(133, 153, 0),
            Rgb::new(181, 137, 0),
            Rgb::new(38, 139, 210),
            Rgb::new(211, 54, 130),
            Rgb::new(42, 161, 152),
            Rgb::new(238, 232, 213),
            Rgb::new(0, 43, 54),
            Rgb::new(203, 75, 22),
            Rgb::new(88, 110, 117),
            Rgb::new(101, 123, 131),
            Rgb::new(131, 148, 150),
            Rgb::new(108, 113, 196),
            Rgb::new(147, 161, 161),
            Rgb::new(253, 246, 227),
        ],
        syntax_valid_cmd: Rgb::new(133, 153, 0),
        syntax_invalid_cmd: Rgb::new(220, 50, 47),
        syntax_flag: Rgb::new(42, 161, 152),
        syntax_string: Rgb::new(181, 137, 0),
        syntax_variable: Rgb::new(108, 113, 196),
        syntax_operator: Rgb::new(211, 54, 130),
        syntax_comment: Rgb::new(88, 110, 117),
        ghost_text: Rgb::new(101, 123, 131),
    }
}

pub fn palette_solarized_light() -> ColorPalette {
    let mut p = palette_solarized_dark();
    p.id = "solarized_light";
    p.label = "Solarized Light";
    p.is_dark = false;
    p.bg = Rgb::new(253, 246, 227);
    p.fg = Rgb::new(101, 123, 131);
    p.selection_bg = Rgb::new(238, 232, 213);
    p.ghost_text = Rgb::new(147, 161, 161);
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_system_theme_and_independent_override() {
        let mut cfg = TerminalConfig::default();
        let dark = cfg.resolve_theme(false, false);
        assert_eq!(dark.palette.id, "malus_glass_dark");
        assert!((dark.bg_alpha - 0.68).abs() < 1e-6);
        assert!(dark.blur_active);

        // En modo Automático sigue el tema claro/oscuro del entorno
        cfg.theme_mode = ThemeMode::System;
        let light = cfg.resolve_theme(false, false);
        assert_eq!(light.palette.id, "malus_glass_light");

        // Perfil independiente + color personalizado prevalece sobre el tema del sistema
        cfg.profile_id = "tokyo_night".to_string();
        cfg.custom_bg = Some("#102030".to_string());
        let custom = cfg.resolve_theme(false, false);
        assert_eq!(custom.palette.id, "tokyo_night");
        assert_eq!(custom.palette.bg, Rgb::new(0x10, 0x20, 0x30));

        // Reducir transparencia fuerza opacidad total y apaga blur
        let opaque = cfg.resolve_theme(true, true);
        assert_eq!(opaque.bg_alpha, 1.0);
        assert!(!opaque.blur_active);
    }

    #[test]
    fn roundtrips_config_file() {
        let dir = std::env::temp_dir().join(format!("malus-term-cfg-{}", std::process::id()));
        let path = dir.join("terminal.toml");
        let mut cfg = TerminalConfig::default();
        cfg.profile_id = "catppuccin_mocha".into();
        cfg.opacity = 0.85;
        cfg.custom_bg = Some("#111318".into());
        cfg.save_to(&path).unwrap();
        let loaded = TerminalConfig::load_from(&path);
        assert_eq!(loaded.profile_id, "catppuccin_mocha");
        assert!((loaded.opacity - 0.85).abs() < 1e-6);
        assert_eq!(loaded.custom_bg.as_deref(), Some("#111318"));
        let _ = fs::remove_dir_all(&dir);
    }
}

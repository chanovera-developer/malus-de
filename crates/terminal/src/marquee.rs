//! Formateo inteligente del título de pestaña (`carpeta | ruta | proceso`) y máquina de estados
//! de la marquesina con pausa y `0 % GPU en reposo`.

use crate::profile::TabTitleMode;
use std::path::Path;

const PAUSE_START_SECS: f64 = 1.5;
const PAUSE_END_SECS: f64 = 1.3;
const SCROLL_SPEED_PX_PER_SEC: f64 = 32.0;

/// Abrevia una ruta usando `~` para `$HOME` y compactando directorios intermedios si supera `max_chars`.
pub fn format_short_path(cwd: &Path, home: Option<&Path>) -> String {
    let raw = if let Some(h) = home {
        if cwd == h {
            "~".to_string()
        } else if let Ok(rel) = cwd.strip_prefix(h) {
            format!("~/{}", rel.display())
        } else {
            cwd.display().to_string()
        }
    } else {
        cwd.display().to_string()
    };

    if raw.chars().count() <= 34 {
        return raw;
    }
    let parts: Vec<&str> = raw.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return raw;
    }
    let prefix = if raw.starts_with('/') { "/" } else { "" };
    let mut out = String::from(prefix);
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            out.push('/');
        }
        if idx == 0 || idx + 1 == parts.len() {
            out.push_str(part);
        } else if let Some(first) = part.chars().next() {
            out.push(first);
        }
    }
    out
}

fn folder_name(cwd: &Path, home: Option<&Path>) -> String {
    if home.is_some_and(|h| h == cwd) {
        return "~".to_string();
    }
    cwd.file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "/".to_string())
}

fn is_idle_shell(proc_name: &str) -> bool {
    matches!(
        proc_name.trim_start_matches('-'),
        "bash" | "zsh" | "fish" | "sh" | "dash" | "nu"
    )
}

/// Construye el texto visible de la pestaña según el modo configurado.
pub fn format_tab_title(
    cwd: &Path,
    home: Option<&Path>,
    fg_process: Option<&str>,
    osc_title: Option<&str>,
    mode: TabTitleMode,
) -> String {
    let folder = folder_name(cwd, home);
    let short_path = format_short_path(cwd, home);
    let proc_clean = fg_process
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match mode {
        TabTitleMode::FolderName => folder,
        TabTitleMode::ShortPath => short_path,
        TabTitleMode::ProcessOnly => {
            if let Some(p) = proc_clean {
                p.to_string()
            } else if let Some(t) = osc_title.map(str::trim).filter(|s| !s.is_empty()) {
                t.to_string()
            } else {
                folder
            }
        }
        TabTitleMode::FolderAndProcess => {
            if let Some(p) = proc_clean {
                if !is_idle_shell(p) {
                    return format!("{folder} — {p}");
                }
            }
            if let Some(t) = osc_title.map(str::trim).filter(|s| !s.is_empty()) {
                // Si el programa fijó un título OSC útil distinto a la ruta cruda, mostrarlo
                if !t.contains(&short_path) && t != folder {
                    return format!("{folder} — {t}");
                }
            }
            short_path
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    PauseStart,
    Scrolling,
    PauseEnd,
}

/// Máquina de estados para el desplazamiento suave en marquesina de pestañas largas.
#[derive(Debug, Clone)]
pub struct MarqueeState {
    phase: Phase,
    elapsed_in_phase: f64,
    offset_px: f64,
}

impl Default for MarqueeState {
    fn default() -> Self {
        Self {
            phase: Phase::PauseStart,
            elapsed_in_phase: 0.0,
            offset_px: 0.0,
        }
    }
}

impl MarqueeState {
    pub fn reset(&mut self) {
        self.phase = Phase::PauseStart;
        self.elapsed_in_phase = 0.0;
        self.offset_px = 0.0;
    }

    pub fn offset(&self) -> f64 {
        self.offset_px
    }

    /// Avanza la marquesina `dt_secs`. Devuelve `(offset_px, needs_next_frame)`.
    /// Si el texto cabe, la marquesina está apagada o la ventana perdió el foco, devuelve `(0.0, false)`
    /// para mantener `0 % GPU en reposo`.
    pub fn step(
        &mut self,
        dt_secs: f64,
        text_width: f64,
        viewport_width: f64,
        active_or_hovered: bool,
        window_focused: bool,
        enabled: bool,
    ) -> (f64, bool) {
        let max_offset = (text_width - viewport_width).max(0.0);
        if !enabled || !window_focused || !active_or_hovered || max_offset <= 1.0 {
            self.reset();
            return (0.0, false);
        }

        let dt = dt_secs.clamp(0.0, 0.1);
        match self.phase {
            Phase::PauseStart => {
                self.offset_px = 0.0;
                self.elapsed_in_phase += dt;
                if self.elapsed_in_phase >= PAUSE_START_SECS {
                    self.phase = Phase::Scrolling;
                    self.elapsed_in_phase = 0.0;
                }
            }
            Phase::Scrolling => {
                self.offset_px = (self.offset_px + SCROLL_SPEED_PX_PER_SEC * dt).min(max_offset);
                if self.offset_px >= max_offset - 0.1 {
                    self.offset_px = max_offset;
                    self.phase = Phase::PauseEnd;
                    self.elapsed_in_phase = 0.0;
                }
            }
            Phase::PauseEnd => {
                self.offset_px = max_offset;
                self.elapsed_in_phase += dt;
                if self.elapsed_in_phase >= PAUSE_END_SECS {
                    self.reset();
                }
            }
        }
        (self.offset_px, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tab_title_modes_and_abbreviates_long_paths() {
        let home = Path::new("/home/cristian");
        let deep = Path::new("/home/cristian/Proyectos/malus-de/crates/terminal");
        assert_eq!(
            format_tab_title(deep, Some(home), Some("cargo"), None, TabTitleMode::FolderAndProcess),
            "terminal — cargo"
        );
        assert_eq!(
            format_tab_title(deep, Some(home), Some("bash"), None, TabTitleMode::FolderName),
            "terminal"
        );
        assert_eq!(
            format_tab_title(deep, Some(home), Some("bash"), None, TabTitleMode::ShortPath),
            "~/P/m/c/terminal"
        );
    }

    #[test]
    fn marquee_idles_when_fits_or_unfocused_and_scrolls_when_overflowing() {
        let mut m = MarqueeState::default();
        assert_eq!(m.step(0.05, 80.0, 120.0, true, true, true), (0.0, false));
        assert_eq!(m.step(0.05, 220.0, 120.0, true, false, true), (0.0, false));

        // Pausa inicial de 1.5s y luego desplazamiento suave
        for _ in 0..16 {
            let (_, keep) = m.step(0.1, 220.0, 120.0, true, true, true);
            assert!(keep);
        }
        let (off, keep) = m.step(0.1, 220.0, 120.0, true, true, true);
        assert!(keep);
        assert!(off > 0.0 && off <= 100.0);
    }
}

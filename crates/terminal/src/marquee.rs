//! Formateo inteligente del título de pestaña (`carpeta | ruta | proceso`) y máquina de estados
//! de la marquesina con pausa y `0 % GPU en reposo`.

use crate::profile::TabTitleMode;
use std::path::Path;
use std::time::Duration;

const PAUSE_START_SECS: f64 = 1.5;
const PAUSE_END_SECS: f64 = 1.3;
const SCROLL_SPEED_PX_PER_SEC: f64 = 32.0;
/// Paso del desplazamiento: 30 por segundo, cerca de un píxel cada uno.
const SCROLL_STEP: Duration = Duration::from_millis(33);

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

    /// Avanza la marquesina `dt_secs` y devuelve cuánto esperar hasta el paso siguiente: en las
    /// pausas, de una vez lo que queda. `None` si no hay nada que mover: el texto cabe, la
    /// marquesina está apagada o la ventana no tiene el foco.
    pub fn step(
        &mut self,
        dt_secs: f64,
        text_width: f64,
        viewport_width: f64,
        active_or_hovered: bool,
        window_focused: bool,
        enabled: bool,
    ) -> Option<Duration> {
        let max_offset = (text_width - viewport_width).max(0.0);
        if !enabled || !window_focused || !active_or_hovered || max_offset <= 1.0 {
            self.reset();
            return None;
        }

        let dt = dt_secs.max(0.0);
        match self.phase {
            Phase::PauseStart => {
                self.elapsed_in_phase += dt;
                if self.elapsed_in_phase >= PAUSE_START_SECS {
                    self.phase = Phase::Scrolling;
                    self.elapsed_in_phase = 0.0;
                }
            }
            Phase::Scrolling => {
                // Tras un parón largo sigue desde donde iba, sin saltar.
                let advance = SCROLL_SPEED_PX_PER_SEC * dt.min(0.1);
                self.offset_px = (self.offset_px + advance).min(max_offset);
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
        let pause_left = |total: f64| Duration::from_secs_f64((total - self.elapsed_in_phase).max(0.001));
        Some(match self.phase {
            Phase::PauseStart => pause_left(PAUSE_START_SECS),
            Phase::Scrolling => SCROLL_STEP,
            Phase::PauseEnd => pause_left(PAUSE_END_SECS),
        })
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
    fn marquee_stops_when_it_fits_is_off_or_unfocused() {
        let mut m = MarqueeState::default();
        assert_eq!(m.step(0.05, 80.0, 120.0, true, true, true), None);
        assert_eq!(m.step(0.05, 220.0, 120.0, false, true, true), None);
        assert_eq!(m.step(0.05, 220.0, 120.0, true, false, true), None);
        assert_eq!(m.step(0.05, 220.0, 120.0, true, true, false), None);
        assert_eq!(m.offset(), 0.0);
    }

    #[test]
    fn marquee_waits_out_each_pause_in_one_go_and_scrolls_at_30_steps_per_second() {
        let mut m = MarqueeState::default();
        let mut step = |dt: f64| {
            let wait = m.step(dt, 220.0, 120.0, true, true, true).unwrap();
            (wait, m.offset())
        };
        // Una sola espera para toda la pausa inicial; si algo la interrumpe, solo el resto.
        assert_eq!(step(0.0), (Duration::from_secs_f64(PAUSE_START_SECS), 0.0));
        assert_eq!(step(0.5), (Duration::from_secs_f64(PAUSE_START_SECS - 0.5), 0.0));
        assert_eq!(step(1.0), (SCROLL_STEP, 0.0));

        // 100 px a 32 px/s son unos 3,1 s.
        let mut steps = 0;
        let end_pause = loop {
            steps += 1;
            let (wait, offset) = step(SCROLL_STEP.as_secs_f64());
            if offset >= 100.0 {
                break wait;
            }
            assert_eq!(wait, SCROLL_STEP);
        };
        assert!((90..=100).contains(&steps), "{steps} pasos");
        assert_eq!(end_pause, Duration::from_secs_f64(PAUSE_END_SECS));

        // Al acabar la pausa final vuelve al principio.
        assert_eq!(step(PAUSE_END_SECS), (Duration::from_secs_f64(PAUSE_START_SECS), 0.0));
    }
}

//! Retroiluminación de la pantalla integrada. La lectura y la escritura deben usar
//! el mismo controlador, incluso si el firmware también publica otra interfaz.
use super::{is_builtin_connector_name, write_sysfs_or_logind_brightness, DisplaysConfig};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const SOFTWARE_BRIGHTNESS_MIN: f64 = 5.0;

pub fn brightness_label(pct: f64) -> String {
    if pct > 0.0 && pct < 1.0 {
        "<1%".to_string()
    } else {
        format!("{pct:.0}%")
    }
}

struct Panel {
    path: PathBuf,
    max: u64,
}

fn number(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

impl Panel {
    fn find(root: &Path) -> Option<Self> {
        let candidates = std::fs::read_dir(root).ok()?.flatten().filter_map(|entry| {
            let path = entry.path();
            let max = number(&path.join("max_brightness"))?;
            if max < 2 || entry.file_name().to_string_lossy().starts_with("ddcci") {
                return None;
            }
            number(&path.join("brightness"))?;
            let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
            let rank = match kind.trim() {
                "raw" => 0,
                "platform" => 1,
                "firmware" => 2,
                _ => 3,
            };
            Some((rank, Self { path, max }))
        });
        candidates
            .min_by(|(a, left), (b, right)| a.cmp(b).then_with(|| left.path.cmp(&right.path)))
            .map(|(_, panel)| panel)
    }

    // El paso 0 puede apagar el panel. Un mínimo fijo del 5 % desperdicia los
    // primeros 20 pasos de un panel con 420 niveles.
    fn minimum(&self) -> f64 {
        100.0 / self.max as f64
    }

    fn read(&self) -> Option<f64> {
        let value = number(&self.path.join("brightness"))?;
        Some(value.clamp(1, self.max) as f64 * 100.0 / self.max as f64)
    }

    fn apply(&self, pct: f64) -> bool {
        let raw = ((pct * self.max as f64 / 100.0).round() as u64).clamp(1, self.max);
        let Some(name) = self.path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        write_sysfs_or_logind_brightness("backlight", name, &self.path.join("brightness"), raw)
            || std::process::Command::new("brightnessctl")
                .args(["-c", "backlight", "-d", name, "set", &raw.to_string()])
                .output()
                .is_ok_and(|out| out.status.success())
    }
}

// El compositor consulta la presencia del controlador durante el renderizado.
// Solo se guarda el dispositivo, nunca su nivel de brillo.
fn panel() -> Option<Arc<Panel>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, Option<Arc<Panel>>)>>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((at, panel)) = &*cache {
        if at.elapsed() < Duration::from_secs(30) {
            return panel.clone();
        }
    }
    let panel = Panel::find(Path::new("/sys/class/backlight")).map(Arc::new);
    *cache = Some((Instant::now(), panel.clone()));
    panel
}

pub fn system_has_sysfs_backlight() -> bool {
    panel().is_some()
}

pub fn connector_has_hardware_backlight(connector: &str) -> bool {
    is_builtin_connector_name(connector) && system_has_sysfs_backlight()
}

pub fn panel_brightness_min_pct() -> f64 {
    panel().map_or(SOFTWARE_BRIGHTNESS_MIN, |p| p.minimum())
}

pub fn read_sysfs_backlight_pct() -> Option<f64> {
    panel()?.read()
}

pub fn apply_hardware_backlight_pct(pct: f64) {
    if let Some(panel) = panel() {
        if !panel.apply(pct) {
            tracing::warn!("No se pudo ajustar el brillo de {}", panel.path.display());
        }
    }
}

impl DisplaysConfig {
    pub fn has_builtin_panel(&self) -> bool {
        self.outputs.iter().any(|out| is_builtin_connector_name(&out.connector))
    }

    pub fn brightness_min_pct(&self) -> f64 {
        if self.has_builtin_panel() {
            panel_brightness_min_pct()
        } else {
            SOFTWARE_BRIGHTNESS_MIN
        }
    }

    pub fn current_brightness_pct(&self) -> f64 {
        if self.has_builtin_panel() {
            if let Some(level) = read_sysfs_backlight_pct() {
                return level;
            }
        }
        self.brightness.clamp(SOFTWARE_BRIGHTNESS_MIN, 100.0)
    }

    // El control del portátil deja intacto el brillo configurado en cada monitor externo.
    fn set_brightness(&mut self, pct: f64, panel: Option<&Panel>) -> f64 {
        let level = pct.clamp(panel.map_or(SOFTWARE_BRIGHTNESS_MIN, Panel::minimum), 100.0);
        self.brightness = level;
        for out in &mut self.outputs {
            if panel.is_none() || is_builtin_connector_name(&out.connector) {
                out.brightness = level;
            }
        }
        level
    }
}

pub fn read_hardware_or_config_brightness() -> f64 {
    DisplaysConfig::load().current_brightness_pct()
}

/// Las teclas y el Centro de Control comparten el destino y los límites del brillo.
pub fn set_global_and_outputs_brightness(pct: f64) -> f64 {
    let mut cfg = DisplaysConfig::load();
    let panel = if cfg.has_builtin_panel() { panel() } else { None };
    let level = cfg.set_brightness(pct, panel.as_deref());
    let _ = cfg.save();
    if panel.is_some() {
        schedule_panel_brightness(level);
    }
    level
}

/// Una ráfaga de teclas o un arrastre no debe dejar una escritura antigua al final.
pub fn schedule_panel_brightness(level: f64) {
    static SENDER: OnceLock<mpsc::Sender<f64>> = OnceLock::new();
    let sender = SENDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                apply_hardware_backlight_pct(rx.try_iter().last().unwrap_or(first));
            }
        });
        tx
    });
    let _ = sender.send(level);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DisplayOutputConfig;

    #[test]
    fn panel_reaches_the_first_step_and_only_writes_the_selected_device() {
        let root = std::env::temp_dir().join(format!("malus-backlight-{}", std::process::id()));
        for (name, kind) in [("apple-panel-bl", "platform"), ("acpi_video0", "firmware"), ("ddcci1", "raw")] {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("max_brightness"), "420\n").unwrap();
            std::fs::write(dir.join("brightness"), "210\n").unwrap();
            std::fs::write(dir.join("type"), kind).unwrap();
        }
        let panel = Panel::find(&root).unwrap();
        assert_eq!(panel.path, root.join("apple-panel-bl"));
        assert_eq!(panel.read(), Some(50.0));
        for (pct, raw) in [(5.0, 21), (1.0, 4), (panel.minimum(), 1), (0.0, 1), (110.0, 420)] {
            assert!(panel.apply(pct));
            assert_eq!(number(&panel.path.join("brightness")), Some(raw));
            assert_eq!(panel.read(), Some(raw as f64 * 100.0 / 420.0));
        }
        assert_eq!(brightness_label(panel.minimum()), "<1%");
        assert_eq!(number(&root.join("acpi_video0/brightness")), Some(210));
        assert_eq!(number(&root.join("ddcci1/brightness")), Some(210));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn laptop_brightness_keeps_external_levels_and_desktops_keep_their_floor() {
        let panel = Panel { path: PathBuf::new(), max: 420 };
        let mut cfg = DisplaysConfig::default();
        for connector in ["HDMI-A-1", "card0-eDP-1"] {
            cfg.outputs.push(DisplayOutputConfig {
                connector: connector.into(),
                brightness: 80.0,
                ..Default::default()
            });
        }
        assert!(cfg.has_builtin_panel());
        assert_eq!(cfg.set_brightness(0.0, Some(&panel)), panel.minimum());
        assert_eq!(cfg.outputs[0].brightness, 80.0);
        assert_eq!(cfg.outputs[1].brightness, panel.minimum());
        cfg.outputs.pop();
        assert!(!cfg.has_builtin_panel());
        assert_eq!(cfg.brightness_min_pct(), 5.0);
        assert_eq!(cfg.set_brightness(0.0, None), 5.0);
        assert_eq!(cfg.outputs[0].brightness, 5.0);
    }
}

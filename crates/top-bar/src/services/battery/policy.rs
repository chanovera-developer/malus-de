//! El hilo de batería mantiene el perfil mientras se cumpla la condición elegida.
use malus_de_common::battery::{settings::BatterySettingsConfig, wake, Battery};
use std::process::Command;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};

const SERVICE: &str = "net.hadess.PowerProfiles";
const PATH: &str = "/net/hadess/PowerProfiles";

enum Saving {
    Hold(Connection, u32),
    Tuned(String),
}

fn tuned_profile() -> Option<String> {
    let result = Command::new("tuned-adm").env("LC_ALL", "C").arg("active").output().ok()?;
    let text = std::str::from_utf8(&result.stdout).ok()?;
    let name = text.trim().strip_prefix("Current active profile: ")?.trim();
    (result.status.success() && !name.is_empty()).then(|| name.to_string())
}

fn set_tuned(name: &str) -> bool {
    Command::new("tuned-adm").args(["profile", name]).output().is_ok_and(|o| o.status.success())
}

impl Saving {
    fn acquire() -> Option<Self> {
        if let Ok(bus) = malus_de_common::dbus::system_blocking() {
            let service = Proxy::new(&bus, SERVICE, PATH, SERVICE).ok()?;
            let args = ("power-saver", "Malus DE", "org.malus_de.Shell");
            match service.call::<_, _, u32>("HoldProfile", &args) {
                Ok(id) => return Some(Self::Hold(bus.clone(), id)),
                Err(err) => tracing::debug!("Perfil temporal no disponible: {err}"),
            }
        }
        let old = tuned_profile()?;
        if old == "powersave" {
            return Some(Self::Tuned(old));
        }
        set_tuned("powersave").then_some(Self::Tuned(old))
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        match self {
            Self::Hold(bus, id) => {
                if let Ok(service) = Proxy::new(bus, SERVICE, PATH, SERVICE) {
                    let _ = service.call::<_, _, ()>("ReleaseProfile", &(*id,));
                }
            }
            Self::Tuned(old) => {
                // Si se eligió otro perfil a mano, conservarlo.
                if old != "powersave" && tuned_profile().as_deref() == Some("powersave") {
                    set_tuned(old);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Policy {
    saving: Option<Saving>,
    last_attempt: Option<Instant>,
    wake: Option<(bool, Vec<wake::Adapter>)>,
    checked: Option<Instant>,
}

impl Policy {
    pub fn update(&mut self, cfg: &BatterySettingsConfig, battery: Option<&Battery>) {
        let plugged = battery.is_none_or(|b| b.plugged);
        let wanted = cfg.low_power.active(plugged, battery.map_or(100, |b| b.level));
        let now = Instant::now();
        let retry = Duration::from_secs(60);
        if !wanted {
            self.last_attempt = None;
        }
        if wanted != self.saving.is_some() && self.last_attempt.is_none_or(|t| now - t >= retry) {
            self.saving = if wanted { Saving::acquire() } else { None };
            if wanted && self.saving.is_none() {
                self.last_attempt = Some(now);
                tracing::warn!("No se pudo aplicar el perfil de ahorro de batería");
            } else {
                self.last_attempt = None;
                glib::idle_add_once(crate::ui::cc_controls::sync_power_mode);
            }
        }

        let enabled = wake::enabled(cfg.wake_for_network, plugged);
        if self.wake.as_ref().is_some_and(|(old, _)| *old == enabled)
            && self.checked.is_some_and(|t| now - t < retry)
        {
            return;
        }
        self.checked = Some(now);
        let adapters = wake::adapters();
        let mut applied = Vec::new();
        for device in adapters {
            if self.wake.as_ref().is_some_and(|(old, devices)| *old == enabled && devices.contains(&device))
                || device.apply(enabled)
            {
                applied.push(device);
            }
        }
        self.wake = Some((enabled, applied));
    }
}

//! Activación por paquete mágico en interfaces físicas gestionadas por NetworkManager.
//! Solo cambia la conexión activa. No modifica la configuración guardada de la red.
use super::settings::WakeForNetworkPolicy;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    name: String,
    wireless: bool,
    carrier: String,
}

fn supports_magic(text: &str, wireless: bool) -> bool {
    text.lines().any(|line| {
        if wireless {
            line.to_ascii_lowercase().contains("wake up on magic packet")
        } else {
            line.trim().strip_prefix("Supports Wake-on:").is_some_and(|s| s.contains('g'))
        }
    })
}

fn output(tool: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(tool).args(args).env("LC_ALL", "C").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn adapters() -> Vec<Adapter> {
    let mut found = Vec::new();
    let Ok(devices) = std::fs::read_dir("/sys/class/net") else { return found };
    for item in devices.flatten() {
        let path = item.path();
        if !path.join("device").exists() { continue }
        let name = item.file_name().to_string_lossy().into_owned();
        let wireless = path.join("phy80211").exists();
        let caps = if wireless {
            let Ok(index) = std::fs::read_to_string(path.join("phy80211/index")) else { continue };
            output("iw", &["phy", &format!("phy{}", index.trim()), "info"])
        } else {
            output("ethtool", &[&name])
        };
        if caps.is_some_and(|caps| supports_magic(&caps, wireless)) {
            let carrier = std::fs::read_to_string(path.join("carrier_changes")).unwrap_or_default();
            found.push(Adapter { name, wireless, carrier });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

pub fn enabled(policy: WakeForNetworkPolicy, plugged: bool) -> bool {
    match policy {
        WakeForNetworkPolicy::Always => true,
        WakeForNetworkPolicy::PowerAdapterOnly => plugged,
        WakeForNetworkPolicy::Never => false,
    }
}

impl Adapter {
    pub fn apply(&self, enable: bool) -> bool {
        let carrier = Path::new("/sys/class/net").join(&self.name).join("carrier");
        if !std::fs::read_to_string(carrier).is_ok_and(|s| s.trim() == "1") {
            return false;
        }
        let field = if self.wireless { "802-11-wireless.wake-on-wlan" } else { "802-3-ethernet.wake-on-lan" };
        let value = if enable { "magic" } else { "0" };
        output("nmcli", &["--wait", "5", "device", "modify", &self.name, field, value]).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_magic_packet_modes() {
        assert!(supports_magic("Supports Wake-on: pumbg\nWake-on: d", false));
        assert!(!supports_magic("Supports Wake-on: d\nWake-on: g", false));
        assert!(supports_magic("  * wake up on magic packet", true));
        assert!(!supports_magic("  * wake up on disconnect", true));
        assert!(!enabled(WakeForNetworkPolicy::PowerAdapterOnly, false));
        assert!(enabled(WakeForNetworkPolicy::PowerAdapterOnly, true));
        assert!(!enabled(WakeForNetworkPolicy::Never, true));
    }
}

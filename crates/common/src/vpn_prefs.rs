//! Preferencias de cada VPN que NetworkManager no guarda: desconectarse al cambiar de cuenta o
//! al cerrar la sesión, y los proxies que se aplican al sistema mientras la VPN está conectada
//! (como en macOS, donde los proxies son del servicio VPN).
//!
//! - Ajustes las edita en el modal de la VPN (`~/.config/malus-de/vpn-settings.toml`; las
//!   contraseñas de los proxies van al llavero).
//! - La barra superior llama a `sync_vpn_proxy` cuando cambian las conexiones activas o este
//!   archivo: guarda la configuración de proxy del sistema, aplica la de la VPN y la restaura al
//!   desconectarse (la copia vive en disco, así que también se restaura tras un cierre brusco).
//! - `malus-de-ctl vpn session-end` desconecta al cerrar la sesión las VPN marcadas.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::system_proxy::{read_keyring_credentials, write_keyring_credentials, ProxySettings};

/// Servicio del llavero para las credenciales de los proxies de una VPN.
pub const VPN_PROXY_SECRET_SERVICE: &str = "malus-de-vpn-proxy";

/// Preferencias de una VPN (clave: UUID de la conexión de NetworkManager).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VpnProfilePrefs {
    pub disconnect_on_user_switch: bool,
    pub disconnect_on_logout: bool,
    pub proxy: ProxySettings,
    /// Configuraciones de la VPN («Predeterminado» y las añadidas), como el selector
    /// «Configuración» de macOS. La activa es la que está guardada en NetworkManager.
    pub configurations: Vec<VpnConfiguration>,
    pub active_configuration: usize,
}

/// Una configuración de la VPN: lo que cambia al elegir otra en «Configuración». Los secretos
/// de las configuraciones inactivas van al llavero (`read_vpn_config_secret`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VpnConfiguration {
    /// Vacío en «Predeterminado» (la primera), que se muestra traducido.
    pub name: String,
    pub gateway: String,
    pub user: String,
    /// `password`, `securid`, `certificate`, `kerberos` o `cryptocard`.
    pub user_auth: String,
    pub user_cert: String,
    /// `psk` o `certificate`.
    pub machine_auth: String,
    pub machine_cert: String,
    pub group_name: String,
}

impl Default for VpnProfilePrefs {
    /// Valores de una VPN nueva, como en macOS.
    fn default() -> Self {
        Self {
            disconnect_on_user_switch: true,
            disconnect_on_logout: true,
            proxy: ProxySettings::default(),
            configurations: Vec::new(),
            active_configuration: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VpnPreferences {
    pub profiles: BTreeMap<String, VpnProfilePrefs>,
}

fn config_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config/malus-de")
}

impl VpnPreferences {
    pub fn path() -> PathBuf {
        config_dir().join("vpn-settings.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|raw| toml::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let raw = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_private(&Self::path(), &raw)
    }
}

/// Escribe `content` con permisos `0600` mediante un archivo temporal y un renombrado.
fn write_private(path: &std::path::Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(content.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// `true` si la VPN tiene algún proxy activado (si no, se deja el del sistema).
pub fn proxy_is_configured(p: &ProxySettings) -> bool {
    p.auto_discovery || p.auto_config || p.http.enabled || p.https.enabled || p.socks.enabled
}

/// Usuario y contraseña de un proxy (`http`, `https`, `socks`) de la VPN `uuid`.
pub fn read_vpn_proxy_secret(uuid: &str, protocol: &str) -> Option<(String, String)> {
    read_keyring_credentials(&[
        ("service", VPN_PROXY_SECRET_SERVICE),
        ("connection", uuid),
        ("protocol", protocol),
    ])
}

pub fn write_vpn_proxy_secret(
    uuid: &str,
    protocol: &str,
    cred: Option<&(String, String)>,
) -> Result<(), String> {
    let label = format!("Malus DE VPN proxy ({})", protocol.to_ascii_uppercase());
    write_keyring_credentials(
        &label,
        &[
            ("service", VPN_PROXY_SECRET_SERVICE),
            ("connection", uuid),
            ("protocol", protocol),
        ],
        cred,
    )
}

pub const VPN_CONFIG_SECRET_SERVICE: &str = "malus-de-vpn-config";

/// Secreto (`password` o `psk`) de la configuración `index` de la VPN `uuid`.
pub fn read_vpn_config_secret(uuid: &str, index: usize, kind: &str) -> Option<String> {
    let index = index.to_string();
    read_keyring_credentials(&[
        ("service", VPN_CONFIG_SECRET_SERVICE),
        ("connection", uuid),
        ("configuration", &index),
        ("secret", kind),
    ])
    .map(|(_, secret)| secret)
}

/// Guarda (o borra, si está vacío) el secreto de una configuración inactiva.
pub fn write_vpn_config_secret(uuid: &str, index: usize, kind: &str, secret: &str) -> Result<(), String> {
    let index_s = index.to_string();
    let cred = (!secret.is_empty()).then(|| (String::new(), secret.to_string()));
    write_keyring_credentials(
        &format!("Malus DE VPN configuration {index} ({kind})"),
        &[
            ("service", VPN_CONFIG_SECRET_SERVICE),
            ("connection", uuid),
            ("configuration", &index_s),
            ("secret", kind),
        ],
        cred.as_ref(),
    )
}

/// Borra del llavero los secretos de todas las configuraciones de la VPN `uuid`.
pub fn clear_vpn_config_secrets(uuid: &str) -> Result<(), String> {
    write_keyring_credentials(
        "",
        &[("service", VPN_CONFIG_SECRET_SERVICE), ("connection", uuid)],
        None,
    )
}

/// UUID de las VPN activas (o activándose) en `nmcli -t -f UUID,TYPE connection show --active`.
pub fn parse_active_vpn_uuids(raw: &str) -> Vec<String> {
    raw.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(_, ty)| matches!(ty.trim(), "vpn" | "wireguard"))
        .map(|(uuid, _)| uuid.trim().to_string())
        .filter(|uuid| !uuid.is_empty())
        .collect()
}

pub fn active_vpn_uuids() -> Vec<String> {
    std::process::Command::new("nmcli")
        .args(["-t", "-f", "UUID,TYPE", "connection", "show", "--active"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_active_vpn_uuids(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// VPN activas que deben desconectarse al terminar la sesión. Sólo las que tienen
/// preferencias (las configuradas en Ajustes): las demás siguen como en NetworkManager.
pub fn vpns_to_disconnect_on_session_end(prefs: &VpnPreferences, active: &[String]) -> Vec<String> {
    active
        .iter()
        .filter(|uuid| {
            prefs
                .profiles
                .get(uuid.as_str())
                .is_some_and(|p| p.disconnect_on_logout || p.disconnect_on_user_switch)
        })
        .cloned()
        .collect()
}

/// Copia de la configuración de proxy del sistema antes de aplicar la de una VPN.
#[cfg(feature = "gtk-ui")]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct ProxyBackup {
    /// VPN cuyos proxies están aplicados.
    uuid: String,
    previous: crate::system_proxy::GnomeProxy,
}

#[cfg(feature = "gtk-ui")]
fn backup_path() -> PathBuf {
    config_dir().join("vpn-proxy-backup.toml")
}

/// Aplica los proxies de la VPN conectada (la primera de `active` que los tenga) o, si no hay
/// ninguna, restaura la configuración que había antes. Lee el llavero y escribe en GSettings:
/// conviene llamarla fuera del hilo de la interfaz.
#[cfg(feature = "gtk-ui")]
pub fn sync_vpn_proxy(active: &[String]) -> Result<(), String> {
    use crate::system_proxy::{proxy_settings_to_gnome, GnomeProxy};

    let prefs = VpnPreferences::load();
    let target = active.iter().find_map(|uuid| {
        prefs
            .profiles
            .get(uuid)
            .filter(|p| proxy_is_configured(&p.proxy))
            .map(|p| (uuid.clone(), p.proxy.clone()))
    });
    let backup: Option<ProxyBackup> = std::fs::read_to_string(backup_path())
        .ok()
        .and_then(|raw| toml::from_str(&raw).ok());

    match (target, backup) {
        (Some((uuid, mut proxy)), backup) => {
            if proxy.http.enabled && proxy.http.auth {
                if let Some((user, pass)) = read_vpn_proxy_secret(&uuid, "http") {
                    proxy.http.user = user;
                    proxy.http.password = pass;
                }
            }
            let wanted = proxy_settings_to_gnome(&proxy);
            let current = GnomeProxy::read().ok_or("org.gnome.system.proxy no disponible")?;
            let previous = match backup {
                Some(b) => b.previous,
                None => current.clone(),
            };
            let raw = toml::to_string_pretty(&ProxyBackup { uuid, previous })
                .map_err(|e| e.to_string())?;
            // La copia se guarda antes de tocar nada: si algo falla después, se restaura igual.
            write_private(&backup_path(), &raw)?;
            if current != wanted {
                wanted.write()?;
            }
            Ok(())
        }
        (None, Some(b)) => {
            if GnomeProxy::read().as_ref() != Some(&b.previous) {
                b.previous.write()?;
            }
            std::fs::remove_file(backup_path()).map_err(|e| e.to_string())
        }
        (None, None) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_active_vpn_uuids() {
        let raw = "a1b2:802-11-wireless\nc3d4:vpn\ne5f6:wireguard\nlo:loopback\n";
        assert_eq!(parse_active_vpn_uuids(raw), vec!["c3d4", "e5f6"]);
    }

    #[test]
    fn only_configured_vpns_disconnect_on_session_end() {
        let mut prefs = VpnPreferences::default();
        prefs.profiles.insert("keep".into(), VpnProfilePrefs {
            disconnect_on_user_switch: false,
            disconnect_on_logout: false,
            ..Default::default()
        });
        prefs.profiles.insert("drop".into(), VpnProfilePrefs::default());
        let active = vec!["keep".to_string(), "drop".to_string(), "other".to_string()];
        assert_eq!(vpns_to_disconnect_on_session_end(&prefs, &active), vec!["drop"]);
    }

    #[test]
    fn prefs_round_trip_without_passwords() {
        let mut prefs = VpnPreferences::default();
        let mut p = VpnProfilePrefs::default();
        p.proxy.http.enabled = true;
        p.proxy.http.host = "proxy.lan".into();
        p.proxy.http.port = 3128;
        p.proxy.http.password = "secreto".into();
        prefs.profiles.insert("uuid-1".into(), p);
        let raw = toml::to_string_pretty(&prefs).unwrap();
        assert!(!raw.contains("secreto"));
        let back: VpnPreferences = toml::from_str(&raw).unwrap();
        assert_eq!(back.profiles["uuid-1"].proxy.http.host, "proxy.lan");
        assert!(back.profiles["uuid-1"].proxy.http.password.is_empty());
        assert!(proxy_is_configured(&back.profiles["uuid-1"].proxy));
    }
}

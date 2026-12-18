//! Configuración de proxy del sistema (`org.gnome.system.proxy`), la que leen las apps GIO,
//! Chromium, Firefox («usar proxy del sistema») y libproxy, con la interpretación de los
//! interruptores de macOS. Ese esquema sólo guarda credenciales para HTTP; las de HTTPS y SOCKS
//! van al llavero (Secret Service) mediante `secret-tool`.
//!
//! La usan Ajustes (Wi-Fi > Detalles > Proxies y VPN > Proxies) y la barra superior, que aplica
//! los proxies de una VPN mientras está conectada (ver `vpn_prefs`).

#[cfg(feature = "gtk-ui")]
use gtk4::gio::prelude::*;
use serde::{Deserialize, Serialize};

pub const PROXY_SCHEMA: &str = "org.gnome.system.proxy";
pub const PROXY_SECRET_SERVICE: &str = "malus-de-proxy";
/// Entrada de `ignore-hosts` que Chromium interpreta como «nombres de servidor sin punto».
pub const PROXY_SIMPLE_HOSTS: &str = "<local>";

/// Servidor proxy manual tal como se muestra en el modal.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyServer {
    pub enabled: bool,
    pub host: String,
    pub port: i32,
    pub auth: bool,
    pub user: String,
    /// Nunca se guarda en archivos: va al llavero.
    #[serde(skip)]
    pub password: String,
}

/// Ajustes de la página Proxies.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxySettings {
    pub auto_discovery: bool,
    pub auto_config: bool,
    pub pac_url: String,
    pub http: ProxyServer,
    pub https: ProxyServer,
    pub socks: ProxyServer,
    pub exclude_simple: bool,
    pub bypass: Vec<String>,
}

/// Valores de `org.gnome.system.proxy` y sus subesquemas que usa el modal.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GnomeProxy {
    pub mode: String,
    pub autoconfig_url: String,
    pub ignore_hosts: Vec<String>,
    pub http_host: String,
    pub http_port: i32,
    pub http_enabled: bool,
    pub http_use_auth: bool,
    pub http_user: String,
    pub http_password: String,
    pub https_host: String,
    pub https_port: i32,
    pub socks_host: String,
    pub socks_port: i32,
}

#[cfg(feature = "gtk-ui")]
impl GnomeProxy {
    pub fn available() -> bool {
        let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
            return false;
        };
        ["", ".http", ".https", ".socks"]
            .iter()
            .all(|sub| source.lookup(&format!("{PROXY_SCHEMA}{sub}"), true).is_some())
    }

    pub fn read() -> Option<Self> {
        if !Self::available() {
            return None;
        }
        use gtk4::gio::Settings;
        let root = Settings::new(PROXY_SCHEMA);
        let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
        let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
        let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
        Some(Self {
            mode: root.string("mode").to_string(),
            autoconfig_url: root.string("autoconfig-url").to_string(),
            ignore_hosts: root.strv("ignore-hosts").iter().map(|s| s.to_string()).collect(),
            http_host: http.string("host").to_string(),
            http_port: http.int("port"),
            http_enabled: http.boolean("enabled"),
            http_use_auth: http.boolean("use-authentication"),
            http_user: http.string("authentication-user").to_string(),
            http_password: http.string("authentication-password").to_string(),
            https_host: https.string("host").to_string(),
            https_port: https.int("port"),
            socks_host: socks.string("host").to_string(),
            socks_port: socks.int("port"),
        })
    }

    pub fn write(&self) -> Result<(), String> {
        use gtk4::gio::Settings;
        let root = Settings::new(PROXY_SCHEMA);
        let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
        let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
        let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
        // Los servidores primero y el modo al final: las apps reaccionan al cambio de modo.
        for s in [&http, &https, &socks, &root] {
            s.delay();
        }
        let hosts: Vec<&str> = self.ignore_hosts.iter().map(String::as_str).collect();
        let results = [
            http.set_string("host", &self.http_host),
            http.set_int("port", self.http_port),
            http.set_boolean("enabled", self.http_enabled),
            http.set_boolean("use-authentication", self.http_use_auth),
            http.set_string("authentication-user", &self.http_user),
            http.set_string("authentication-password", &self.http_password),
            https.set_string("host", &self.https_host),
            https.set_int("port", self.https_port),
            socks.set_string("host", &self.socks_host),
            socks.set_int("port", self.socks_port),
            root.set_boolean("use-same-proxy", false),
            root.set_strv("ignore-hosts", hosts.as_slice()),
            root.set_string("autoconfig-url", &self.autoconfig_url),
            root.set_string("mode", &self.mode),
        ];
        let failed = results.iter().find_map(|r| r.as_ref().err().map(|e| e.to_string()));
        if let Some(err) = failed {
            for s in [&http, &https, &socks, &root] {
                s.revert();
            }
            return Err(err);
        }
        for s in [&http, &https, &socks, &root] {
            s.apply();
        }
        Settings::sync();
        Ok(())
    }
}

/// Interpreta la configuración del sistema como los interruptores de macOS.
pub fn proxy_settings_from_gnome(g: &GnomeProxy) -> ProxySettings {
    let manual = g.mode == "manual";
    let auto = g.mode == "auto";
    let server = |host: &str, port: i32| ProxyServer {
        enabled: manual && !host.is_empty(),
        host: host.to_string(),
        port,
        ..Default::default()
    };
    let mut http = server(&g.http_host, g.http_port);
    http.auth = g.http_use_auth;
    http.user = g.http_user.clone();
    http.password = g.http_password.clone();
    ProxySettings {
        auto_discovery: auto && g.autoconfig_url.is_empty(),
        auto_config: auto && !g.autoconfig_url.is_empty(),
        pac_url: g.autoconfig_url.clone(),
        http,
        https: server(&g.https_host, g.https_port),
        socks: server(&g.socks_host, g.socks_port),
        exclude_simple: g.ignore_hosts.iter().any(|h| h == PROXY_SIMPLE_HOSTS),
        bypass: g
            .ignore_hosts
            .iter()
            .filter(|h| *h != PROXY_SIMPLE_HOSTS)
            .cloned()
            .collect(),
    }
}

/// Lleva los interruptores a la configuración del sistema. GNOME tiene un solo modo: la
/// configuración automática (PAC) gana a la detección (WPAD), y ambas a los proxies manuales.
pub fn proxy_settings_to_gnome(s: &ProxySettings) -> GnomeProxy {
    let any_manual = [&s.http, &s.https, &s.socks].iter().any(|p| p.enabled);
    let mode = if s.auto_config || s.auto_discovery {
        "auto"
    } else if any_manual {
        "manual"
    } else {
        "none"
    };
    let host = |p: &ProxyServer| if p.enabled { p.host.clone() } else { String::new() };
    let mut ignore_hosts = s.bypass.clone();
    if s.exclude_simple {
        ignore_hosts.push(PROXY_SIMPLE_HOSTS.to_string());
    }
    GnomeProxy {
        mode: mode.to_string(),
        // Solo con la detección: la URL vacía es lo que hace que libproxy use WPAD.
        autoconfig_url: if s.auto_discovery && !s.auto_config { String::new() } else { s.pac_url.clone() },
        ignore_hosts,
        http_host: host(&s.http),
        http_port: s.http.port,
        http_enabled: mode == "manual" && s.http.enabled,
        http_use_auth: s.http.auth,
        http_user: s.http.user.clone(),
        http_password: s.http.password.clone(),
        https_host: host(&s.https),
        https_port: s.https.port,
        socks_host: host(&s.socks),
        socks_port: s.socks.port,
    }
}

/// Lista de servidores y dominios excluidos: separados por comas, espacios o saltos de línea.
pub fn parse_proxy_bypass(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != PROXY_SIMPLE_HOSTS)
        .map(String::from)
        .collect()
}

pub fn is_proxy_host(host: &str) -> bool {
    !host.is_empty() && !host.contains(char::is_whitespace) && !host.contains("://")
}

pub fn is_pac_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    !url.contains(char::is_whitespace)
        && ["http://", "https://", "file://"]
            .iter()
            .any(|p| lower.starts_with(p) && lower.len() > p.len())
}

/// Credenciales de HTTPS o SOCKS guardadas en el llavero (`usuario\ncontraseña`).
pub fn read_proxy_secret(protocol: &str) -> Option<(String, String)> {
    read_keyring_credentials(&[("service", PROXY_SECRET_SERVICE), ("protocol", protocol)])
}

pub fn write_proxy_secret(protocol: &str, cred: Option<&(String, String)>) -> Result<(), String> {
    let label = format!("Malus DE proxy ({})", protocol.to_ascii_uppercase());
    write_keyring_credentials(&label, &[("service", PROXY_SECRET_SERVICE), ("protocol", protocol)], cred)
}

/// Usuario y contraseña guardados en el llavero bajo `attrs` (`usuario\ncontraseña`).
pub fn read_keyring_credentials(attrs: &[(&str, &str)]) -> Option<(String, String)> {
    let mut cmd = std::process::Command::new("secret-tool");
    cmd.arg("lookup");
    for (k, v) in attrs {
        cmd.args([k, v]);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let (user, pass) = raw.split_once('\n')?;
    Some((user.to_string(), pass.to_string()))
}

/// Guarda (o borra con `None`) usuario y contraseña en el llavero bajo `attrs`.
pub fn write_keyring_credentials(
    label: &str,
    attrs: &[(&str, &str)],
    cred: Option<&(String, String)>,
) -> Result<(), String> {
    use std::io::Write;
    let mut cmd = std::process::Command::new("secret-tool");
    match cred {
        Some(_) => cmd.args(["store", "--label", label]),
        None => cmd.arg("clear"),
    };
    for (k, v) in attrs {
        cmd.args([k, v]);
    }
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("secret-tool: {e}"))?;
    if let (Some((user, pass)), Some(mut stdin)) = (cred, child.stdin.take()) {
        stdin
            .write_all(format!("{user}\n{pass}").as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    // `clear` sin nada guardado también termina bien; cualquier otro fallo se informa.
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_settings_round_trip_with_gnome_modes() {
        let gnome = GnomeProxy {
            mode: "manual".into(),
            ignore_hosts: vec!["*.local".into(), "169.254/16".into(), "<local>".into()],
            http_host: "proxy.lan".into(),
            http_port: 3128,
            http_enabled: true,
            http_use_auth: true,
            http_user: "ana".into(),
            http_password: "x".into(),
            https_port: 443,
            socks_host: "socks.lan".into(),
            socks_port: 1080,
            ..Default::default()
        };
        let s = proxy_settings_from_gnome(&gnome);
        assert!(s.http.enabled && s.http.auth && s.socks.enabled);
        assert!(!s.https.enabled && !s.auto_config && !s.auto_discovery);
        assert!(s.exclude_simple);
        assert_eq!(s.bypass, vec!["*.local", "169.254/16"]);
        assert_eq!(proxy_settings_to_gnome(&s), gnome);

        // WPAD: modo automático con la URL vacía, aunque haya una URL escrita.
        let mut wpad = s.clone();
        wpad.auto_discovery = true;
        wpad.pac_url = "http://wpad/x.pac".into();
        let g = proxy_settings_to_gnome(&wpad);
        assert_eq!((g.mode.as_str(), g.autoconfig_url.as_str()), ("auto", ""));
        assert!(!g.http_enabled);

        // PAC gana a la detección.
        let mut pac = wpad.clone();
        pac.auto_config = true;
        let g = proxy_settings_to_gnome(&pac);
        assert_eq!((g.mode.as_str(), g.autoconfig_url.as_str()), ("auto", "http://wpad/x.pac"));
        let back = proxy_settings_from_gnome(&g);
        assert!(back.auto_config && !back.auto_discovery && !back.http.enabled);

        // Todo apagado: sin proxy y sin servidores.
        let off = ProxySettings::default();
        let g = proxy_settings_to_gnome(&off);
        assert_eq!(g.mode, "none");
        assert!(g.http_host.is_empty() && g.ignore_hosts.is_empty());
    }

    #[test]
    fn proxy_bypass_and_validators() {
        assert_eq!(
            parse_proxy_bypass("*.local, 169.254/16\nlocalhost,,<local>"),
            vec!["*.local", "169.254/16", "localhost"]
        );
        assert!(is_proxy_host("proxy.example.com") && is_proxy_host("10.0.0.1"));
        assert!(!is_proxy_host("") && !is_proxy_host("http://proxy") && !is_proxy_host("a b"));
        assert!(is_pac_url("http://wpad/proxy.pac") && is_pac_url("FILE:///etc/p.pac"));
        assert!(!is_pac_url("wpad/proxy.pac") && !is_pac_url("https://") && !is_pac_url("http://a b"));
    }
}

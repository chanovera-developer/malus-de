//! Lectura/escritura GSettings de `org.gnome.system.proxy` y sincronización de proxy VPN.
//!
//! Los tipos serializables y conversiones puras viven en [`malus_de_common::system_proxy`]
//! y [`malus_de_common::vpn_prefs`].

use gtk4::gio::prelude::*;
use malus_de_common::system_proxy::{proxy_settings_to_gnome, GnomeProxy, PROXY_SCHEMA};
use malus_de_common::vpn_prefs::{
    load_proxy_backup, proxy_is_configured, read_vpn_proxy_secret, remove_proxy_backup,
    save_proxy_backup, VpnPreferences,
};

pub fn gnome_proxy_available() -> bool {
    let Some(source) = gtk4::gio::SettingsSchemaSource::default() else {
        return false;
    };
    ["", ".http", ".https", ".socks"]
        .iter()
        .all(|sub| source.lookup(&format!("{PROXY_SCHEMA}{sub}"), true).is_some())
}

pub fn read_gnome_proxy() -> Option<GnomeProxy> {
    if !gnome_proxy_available() {
        return None;
    }
    use gtk4::gio::Settings;
    let root = Settings::new(PROXY_SCHEMA);
    let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
    let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
    let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
    Some(GnomeProxy {
        mode: root.string("mode").to_string(),
        autoconfig_url: root.string("autoconfig-url").to_string(),
        ignore_hosts: root
            .strv("ignore-hosts")
            .iter()
            .map(|s| s.to_string())
            .collect(),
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

pub fn write_gnome_proxy(proxy: &GnomeProxy) -> Result<(), String> {
    use gtk4::gio::Settings;
    let root = Settings::new(PROXY_SCHEMA);
    let http = Settings::new(&format!("{PROXY_SCHEMA}.http"));
    let https = Settings::new(&format!("{PROXY_SCHEMA}.https"));
    let socks = Settings::new(&format!("{PROXY_SCHEMA}.socks"));
    for s in [&http, &https, &socks, &root] {
        s.delay();
    }
    let hosts: Vec<&str> = proxy.ignore_hosts.iter().map(String::as_str).collect();
    let results = [
        http.set_string("host", &proxy.http_host),
        http.set_int("port", proxy.http_port),
        http.set_boolean("enabled", proxy.http_enabled),
        http.set_boolean("use-authentication", proxy.http_use_auth),
        http.set_string("authentication-user", &proxy.http_user),
        http.set_string("authentication-password", &proxy.http_password),
        https.set_string("host", &proxy.https_host),
        https.set_int("port", proxy.https_port),
        socks.set_string("host", &proxy.socks_host),
        socks.set_int("port", proxy.socks_port),
        root.set_boolean("use-same-proxy", false),
        root.set_strv("ignore-hosts", hosts.as_slice()),
        root.set_string("autoconfig-url", &proxy.autoconfig_url),
        root.set_string("mode", &proxy.mode),
    ];
    let failed = results
        .iter()
        .find_map(|r| r.as_ref().err().map(|e| e.to_string()));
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

/// Aplica los proxies de la VPN conectada (la primera de `active` que los tenga) o, si no hay
/// ninguna, restaura la configuración que había antes. Lee el llavero y escribe en GSettings:
/// conviene llamarla fuera del hilo de la interfaz.
pub fn sync_vpn_proxy(active: &[String]) -> Result<(), String> {
    let prefs = VpnPreferences::load();
    let target = active.iter().find_map(|uuid| {
        prefs
            .profiles
            .get(uuid)
            .filter(|p| proxy_is_configured(&p.proxy))
            .map(|p| (uuid.clone(), p.proxy.clone()))
    });
    let backup = load_proxy_backup();

    match (target, backup) {
        (Some((uuid, mut proxy)), backup) => {
            if proxy.http.enabled && proxy.http.auth {
                if let Some((user, pass)) = read_vpn_proxy_secret(&uuid, "http") {
                    proxy.http.user = user;
                    proxy.http.password = pass;
                }
            }
            let wanted = proxy_settings_to_gnome(&proxy);
            let current = read_gnome_proxy().ok_or("org.gnome.system.proxy no disponible")?;
            let previous = match backup {
                Some(b) => b.previous,
                None => current.clone(),
            };
            save_proxy_backup(&uuid, &previous)?;
            if current != wanted {
                write_gnome_proxy(&wanted)?;
            }
            Ok(())
        }
        (None, Some(b)) => {
            if read_gnome_proxy().as_ref() != Some(&b.previous) {
                write_gnome_proxy(&b.previous)?;
            }
            remove_proxy_backup()
        }
        (None, None) => Ok(()),
    }
}

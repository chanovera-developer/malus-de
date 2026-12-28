//! Averigua de quién es una dirección de correo y comprueba una cuenta antes de dársela a GOA: si falla ya
//! guardada, GOA avisa con una notificación y la cuenta queda a medias.
//!
//! Las comprobaciones las hace `curl`, que sabe IMAP, SMTP y HTTP. La contraseña le llega por la entrada
//! estándar: en los argumentos la vería cualquiera del equipo.

use crate::goa::{Brand, Problem, Security, Server};
use gio::prelude::*;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

const TIMEOUT: &str = "25";

/// Los servidores de un proveedor conocido.
pub(crate) struct Preset {
    imap: (&'static str, Security),
    smtp: (&'static str, Security),
    /// Calendarios y contactos.
    pub dav: Option<(&'static str, &'static str)>,
    /// Dónde se crea la contraseña de app que pide.
    pub app_passwords: &'static str,
}

pub(crate) fn preset(brand: Brand) -> Option<Preset> {
    let tls = |host| (host, Security::Tls);
    Some(match brand {
        Brand::ICloud => Preset {
            imap: tls("imap.mail.me.com"),
            smtp: ("smtp.mail.me.com", Security::StartTls),
            dav: Some(("https://caldav.icloud.com/", "https://contacts.icloud.com/")),
            app_passwords: "https://account.apple.com/account/manage",
        },
        Brand::Yahoo => Preset {
            imap: tls("imap.mail.yahoo.com"),
            smtp: tls("smtp.mail.yahoo.com"),
            dav: None,
            app_passwords: "https://login.yahoo.com/account/security",
        },
        Brand::Aol => Preset {
            imap: tls("imap.aol.com"),
            smtp: tls("smtp.aol.com"),
            dav: None,
            app_passwords: "https://login.aol.com/account/security",
        },
        Brand::Fastmail => Preset {
            imap: tls("imap.fastmail.com"),
            smtp: tls("smtp.fastmail.com"),
            dav: Some(("https://caldav.fastmail.com/.well-known/caldav", "https://carddav.fastmail.com/.well-known/carddav")),
            app_passwords: "https://app.fastmail.com/settings/security/apps",
        },
        _ => return None,
    })
}

impl Preset {
    pub(crate) fn servers(&self, email: &str) -> (Server, Server) {
        let server = |(host, security): (&str, Security)| Server { address: host.to_string(), security, user: email.to_string() };
        (server(self.imap), server(self.smtp))
    }
}

/// El dominio de una dirección, si lo parece.
pub(crate) fn domain(email: &str) -> Option<String> {
    let email = email.trim();
    let (user, host) = email.rsplit_once('@')?;
    let good = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-');
    let fine = !user.is_empty() && !email.contains(char::is_whitespace) && host.contains('.') && host.chars().all(good);
    (fine && !host.starts_with('.') && !host.ends_with('.')).then(|| host.to_lowercase())
}

/// Por el dominio de la dirección, sin preguntar a nadie.
fn brand_of_domain(domain: &str) -> Option<Brand> {
    // Yahoo, Outlook y Hotmail tienen un dominio por país.
    let family = |name: &str| domain.split('.').next() == Some(name);
    Some(match domain {
        "gmail.com" | "googlemail.com" => Brand::Google,
        "live.com" | "msn.com" => Brand::Microsoft,
        "icloud.com" | "me.com" | "mac.com" => Brand::ICloud,
        "aol.com" => Brand::Aol,
        "fastmail.com" | "fastmail.fm" => Brand::Fastmail,
        "ymail.com" | "rocketmail.com" => Brand::Yahoo,
        _ if family("yahoo") => Brand::Yahoo,
        _ if family("outlook") || family("hotmail") => Brand::Microsoft,
        _ => return None,
    })
}

/// Por el servidor que recibe el correo del dominio: así se reconoce una empresa que lo tiene en Google.
fn brand_of_mail_server(host: &str) -> Option<Brand> {
    let host = host.trim_end_matches('.').to_lowercase();
    let under = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let known = [
        ("google.com", Brand::Google),
        ("googlemail.com", Brand::Google),
        ("mail.protection.outlook.com", Brand::Microsoft),
        ("mx.microsoft", Brand::Microsoft),
        ("mail.icloud.com", Brand::ICloud),
        ("messagingengine.com", Brand::Fastmail),
    ];
    known.into_iter().find(|(domain, _)| under(domain)).map(|(_, brand)| brand)
}

pub(crate) fn brand(domain: &str) -> Brand {
    if let Some(brand) = brand_of_domain(domain) {
        return brand;
    }
    let records = gio::Resolver::default().lookup_records(domain, gio::ResolverRecordType::Mx, gio::Cancellable::NONE).unwrap_or_default();
    let mut servers: Vec<(u16, String)> = records.iter().filter_map(|record| record.get()).collect();
    servers.sort();
    servers.iter().find_map(|(_, host)| brand_of_mail_server(host)).unwrap_or(Brand::Mail)
}

/// Los servidores que anuncia un dominio (RFC 6186) o, si no anuncia, los nombres de siempre.
pub(crate) fn guess_servers(email: &str, domain: &str) -> (Server, Server) {
    let announced = |service: &str, default_port: u16| {
        let found = gio::Resolver::default().lookup_service(service, "tcp", domain, gio::Cancellable::NONE).ok()?;
        let mut target = found.into_iter().next()?;
        let host = target.hostname().trim_end_matches('.').to_string();
        // «.» quiere decir que no hay ese servicio.
        let port = target.port();
        (!host.is_empty()).then(|| if port == default_port { host } else { format!("{host}:{port}") })
    };
    let server = |address, security| Server { address, security, user: email.to_string() };
    let imap = announced("imaps", 993)
        .map(|address| server(address, Security::Tls))
        .or_else(|| announced("imap", 143).map(|address| server(address, Security::StartTls)))
        .unwrap_or_else(|| server(format!("imap.{domain}"), Security::Tls));
    let smtp = announced("submissions", 465)
        .map(|address| server(address, Security::Tls))
        .or_else(|| announced("submission", 587).map(|address| server(address, Security::StartTls)))
        .unwrap_or_else(|| server(format!("smtp.{domain}"), Security::Tls));
    (imap, smtp)
}

/// Un nombre de servidor, con puerto o sin él.
pub(crate) fn is_server(address: &str) -> bool {
    let (host, port) = address.split_once(':').unwrap_or((address, "1"));
    !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-')) && !host.starts_with(['-', '.']) && port.parse::<u16>().is_ok_and(|port| port > 0)
}

/// La dirección de un servidor web como se escribe a mano: `nube.ejemplo.com/nextcloud`. Siempre con cifrado,
/// porque por ella va la contraseña.
pub(crate) fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = text.strip_prefix("https://").unwrap_or(text).trim_end_matches('/');
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let good_path = path.chars().all(|c| c.is_ascii_alphanumeric() || "/._~-%@+".contains(c));
    (is_server(host) && good_path).then(|| format!("https://{rest}"))
}

/// Un valor entre comillas de la configuración de `curl`.
fn quoted(text: &str) -> Option<String> {
    (!text.contains(char::is_control)).then(|| format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// Ejecuta `curl` con `config` por la entrada estándar.
pub(crate) fn curl(args: &[&str], config: &str) -> Result<String, Problem> {
    let mut child = Command::new("curl")
        .args(["-sS", "--max-time", TIMEOUT, "-K", "-"])
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| Problem::Other(format!("curl: {err}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child.wait_with_output().map_err(|err| Problem::Other(format!("curl: {err}")))?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        // Rechazó el usuario o la contraseña.
        Some(67) => Err(Problem::Password),
        Some(5 | 6 | 7 | 28 | 35 | 52 | 56) => Err(Problem::Unreachable),
        Some(51 | 58 | 60 | 77 | 83) => Err(Problem::Certificate),
        // Sin STARTTLS la contraseña iría sin cifrar.
        Some(1 | 8 | 64) => Err(Problem::NotSupported),
        _ => Err(Problem::Other(String::from_utf8_lossy(&out.stderr).trim().to_string())),
    }
}

fn login(user: &str, password: &str) -> Result<String, Problem> {
    // `usuario:contraseña`: los dos puntos del usuario se confundirían con los que separan.
    let both = format!("{}:{password}", user.replace(':', "%3A"));
    quoted(&both).filter(|_| !user.contains(':')).map(|both| format!("user = {both}\n")).ok_or(Problem::Password)
}

/// Entra en un servidor de correo y sale.
fn log_in(server: &Server, protocol: &str, password: &str) -> Result<(), Problem> {
    if !is_server(&server.address) {
        return Err(Problem::Unreachable);
    }
    let config = login(&server.user, password)?;
    let (scheme, port) = match (protocol, server.security) {
        ("imap", Security::Tls) => ("imaps", 993),
        ("imap", Security::StartTls) => ("imap", 143),
        (_, Security::Tls) => ("smtps", 465),
        (_, Security::StartTls) => ("smtp", 587),
    };
    let address = if server.address.contains(':') { server.address.clone() } else { format!("{}:{port}", server.address) };
    curl(&["--ssl-reqd", "-X", "NOOP", &format!("{scheme}://{address}")], &config).map(drop)
}

/// Entra en los dos servidores de correo.
pub(crate) fn mail(imap: &Server, smtp: &Server, password: &str) -> Result<(), Problem> {
    log_in(imap, "imap", password)?;
    log_in(smtp, "smtp", password)
}

/// Como [`mail`], pero si un servidor sin puerto no responde con cifrado desde el principio se prueba con
/// STARTTLS. Devuelve los que sirven.
pub(crate) fn working_mail(imap: Server, smtp: Server, password: &str) -> Result<(Server, Server), Problem> {
    let other = |server: &Server| (!server.address.contains(':')).then(|| Server { security: Security::StartTls, ..server.clone() });
    let pick = |server: Server, protocol: &str| match log_in(&server, protocol, password) {
        Err(Problem::Unreachable) => match other(&server) {
            Some(other) => log_in(&other, protocol, password).map(|()| other),
            None => Err(Problem::Unreachable),
        },
        result => result.map(|()| server),
    };
    Ok((pick(imap, "imap")?, pick(smtp, "smtp")?))
}

/// Lo que responde una dirección web al entrar en ella: el código y a dónde llevó.
fn web(args: &[&str], address: &str, user: &str, password: &str) -> Result<String, Problem> {
    let mut all = vec!["--proto", "=https", "--proto-redir", "=https", "-L", "--max-redirs", "5", "-o", "/dev/null", "-w", "%{http_code} %{url_effective}"];
    all.extend(args);
    all.push(address);
    let reply = curl(&all, &login(user, password)?)?;
    let (code, place) = reply.split_once(' ').ok_or(Problem::NotSupported)?;
    match code {
        "200" | "207" => Ok(place.to_string()),
        "401" | "403" => Err(Problem::Password),
        _ => Err(Problem::NotSupported),
    }
}

/// Dónde están los calendarios o los contactos de `address`.
fn dav_at(address: &str, user: &str, password: &str) -> Result<String, Problem> {
    web(&["-X", "PROPFIND", "-H", "Depth: 0"], address, user, password)
}

/// Busca los calendarios y los contactos de un servidor en sus direcciones de siempre (RFC 6764) y, si no
/// están, en la que se escribió.
pub(crate) fn find_dav(address: &str, user: &str, password: &str) -> Result<(Option<String>, Option<String>), Problem> {
    let host = address.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let look = |name: &str| match dav_at(&format!("{host}/.well-known/{name}"), user, password) {
        Err(Problem::NotSupported) => Ok(None),
        other => other.map(Some),
    };
    let found = (look("caldav")?, look("carddav")?);
    if found != (None, None) {
        return Ok(found);
    }
    let here = dav_at(address, user, password)?;
    Ok((Some(here.clone()), Some(here)))
}

/// Comprueba la contraseña en las direcciones de un proveedor conocido.
pub(crate) fn dav(address: &str, user: &str, password: &str) -> Result<(), Problem> {
    dav_at(address, user, password).map(drop)
}

/// Entra en un servidor de Exchange propio.
pub(crate) fn exchange(host: &str, user: &str, password: &str) -> Result<(), Problem> {
    if !is_server(host) {
        return Err(Problem::Unreachable);
    }
    web(&["--anyauth"], &format!("https://{host}/EWS/Exchange.asmx"), user, password).map(drop)
}

/// Un inicio de sesión de Nextcloud en el navegador (Login Flow v2): el servidor da la página donde entrar y
/// otra donde preguntar si ya está. A Malus solo le llega una contraseña de app.
pub(crate) struct NextcloudLogin {
    pub page: String,
    endpoint: String,
    token: String,
}

pub(crate) struct NextcloudUser {
    pub server: String,
    pub user: String,
    pub password: String,
}

/// Con lo que aparece Malus en la lista de dispositivos de Nextcloud.
const AGENT: &str = "Malus DE";

pub(crate) fn nextcloud_login(server: &str) -> Result<NextcloudLogin, Problem> {
    let page = format!("{server}/index.php/login/v2");
    let reply = curl(&["--proto", "=https", "-f", "-A", AGENT, "-X", "POST", &page], "").map_err(|problem| match problem {
        Problem::Other(_) => Problem::NotSupported,
        problem => problem,
    })?;
    parse_login(&reply).ok_or(Problem::NotSupported)
}

fn parse_login(reply: &str) -> Option<NextcloudLogin> {
    let reply: serde_json::Value = serde_json::from_str(reply).ok()?;
    let web = |value: &serde_json::Value| value.as_str().filter(|address| address.starts_with("https://")).map(str::to_string);
    let token = reply["poll"]["token"].as_str().filter(|token| !token.is_empty())?;
    Some(NextcloudLogin { page: web(&reply["login"])?, endpoint: web(&reply["poll"]["endpoint"])?, token: token.to_string() })
}

/// Espera a que se entre en la página, los 20 minutos que da Nextcloud o hasta que se cancele.
pub(crate) fn wait_for_nextcloud(login: &NextcloudLogin, cancel: &gio::Cancellable) -> Result<NextcloudUser, Problem> {
    let config = format!("data-urlencode = {}\n", quoted(&format!("token={}", login.token)).ok_or(Problem::NotSupported)?);
    for _ in 0..600 {
        std::thread::sleep(Duration::from_secs(2));
        if cancel.is_cancelled() {
            return Err(Problem::Cancelled);
        }
        // Hasta que se entra responde 404. Un corte de red tampoco lo estropea.
        let Ok(reply) = curl(&["--proto", "=https", "-f", "-A", AGENT, &login.endpoint], &config) else { continue };
        return parse_user(&reply).ok_or(Problem::NotSupported);
    }
    Err(Problem::Cancelled)
}

fn parse_user(reply: &str) -> Option<NextcloudUser> {
    let reply: serde_json::Value = serde_json::from_str(reply).ok()?;
    let text = |key: &str| reply[key].as_str().filter(|text| !text.is_empty()).map(str::to_string);
    Some(NextcloudUser { server: web_address(&text("server")?)?, user: text("loginName")?, password: text("appPassword")? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_addresses_say_who_they_are_from() {
        assert_eq!(domain(" ana@Example.com ").as_deref(), Some("example.com"));
        for bad in ["ana", "@example.com", "ana@example", "a na@example.com", "ana@example.com.", "ana@exam/ple.com"] {
            assert_eq!(domain(bad), None, "{bad}");
        }
        for (domain, brand) in [("gmail.com", Brand::Google), ("outlook.es", Brand::Microsoft), ("hotmail.com", Brand::Microsoft), ("me.com", Brand::ICloud), ("yahoo.com.mx", Brand::Yahoo)] {
            assert_eq!(brand_of_domain(domain), Some(brand), "{domain}");
        }
        assert_eq!(brand_of_domain("example.com"), None);
        // Una empresa con el correo en Google o en Microsoft.
        assert_eq!(brand_of_mail_server("ASPMX.L.GOOGLE.COM."), Some(Brand::Google));
        assert_eq!(brand_of_mail_server("example-com.mail.protection.outlook.com"), Some(Brand::Microsoft));
        assert_eq!(brand_of_mail_server("mx.notgoogle.com"), None);
    }

    #[test]
    fn addresses_written_by_hand() {
        assert!(is_server("imap.example.com") && is_server("imap.example.com:993"));
        for bad in ["", "imap example.com", "imap.example.com:", "imap.example.com:0", "-K", "a/b", "user@host"] {
            assert!(!is_server(bad), "{bad}");
        }
        assert_eq!(web_address("nube.example.com/nextcloud/").as_deref(), Some("https://nube.example.com/nextcloud"));
        assert_eq!(web_address("https://nube.example.com:8443").as_deref(), Some("https://nube.example.com:8443"));
        // Sin cifrado no: por ahí va la contraseña.
        for bad in ["http://nube.example.com", "", "https://", "nube example.com", "file:///etc/passwd"] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn passwords_reach_curl_as_they_are() {
        assert_eq!(login("ana", r#"a"b\c:d"#).unwrap(), "user = \"ana:a\\\"b\\\\c:d\"\n");
        // Un salto de línea añadiría opciones, y dos puntos en el usuario cambiarían la contraseña.
        assert_eq!(login("ana", "a\nurl = x"), Err(Problem::Password));
        assert_eq!(login("a:b", "c"), Err(Problem::Password));
    }

    #[test]
    fn nextcloud_answers() {
        let login = parse_login(r#"{"poll":{"token":"abc","endpoint":"https://nube.example.com/login/v2/poll"},"login":"https://nube.example.com/login/v2/flow/x"}"#).unwrap();
        assert_eq!((login.token.as_str(), login.page.as_str()), ("abc", "https://nube.example.com/login/v2/flow/x"));
        // La página se abre en el navegador: tiene que ser web y cifrada.
        assert!(parse_login(r#"{"poll":{"token":"abc","endpoint":"https://a.example"},"login":"file:///etc/passwd"}"#).is_none());
        assert!(parse_login("<html>").is_none());
        let user = parse_user(r#"{"server":"https://nube.example.com/","loginName":"ana","appPassword":"x"}"#).unwrap();
        assert_eq!((user.server.as_str(), user.user.as_str()), ("https://nube.example.com", "ana"));
    }

    #[test]
    fn announced_and_usual_mail_servers() {
        let (imap, smtp) = preset(Brand::ICloud).unwrap().servers("ana@icloud.com");
        assert_eq!((imap.address.as_str(), imap.security), ("imap.mail.me.com", Security::Tls));
        assert_eq!((smtp.user.as_str(), smtp.security), ("ana@icloud.com", Security::StartTls));
        assert!(preset(Brand::Google).is_none());
    }
}

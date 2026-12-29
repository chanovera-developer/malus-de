//! Lo que hay detrás de Ajustes > General > Compartir: el estado real de cada servicio, las
//! carpetas compartidas por Samba y el punto de acceso Wi-Fi de NetworkManager.
//!
//! - Los cambios con privilegios van en un solo script (`scripts/malus-de-sharing.sh`) con una
//!   sola autorización de polkit. Las contraseñas viajan por la entrada estándar, nunca como
//!   argumento, que cualquiera puede leer en `/proc`.
//! - El punto de acceso no necesita root: es un perfil de NetworkManager del propio usuario.
//!
//! Todo aquí es bloqueante: la interfaz (`sharing_pane`) lo llama desde un hilo.

use malus_de_common::accounts::SHARING_GROUP;
use malus_de_common::i18n::{t, tf};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SCRIPT: &str = include_str!("../../../scripts/malus-de-sharing.sh");
const SHARES_FILE: &str = "/etc/samba/malus-de-shares.conf";
/// Perfil del punto de acceso, siempre el mismo.
const HOTSPOT_UUID: &str = "6d616c75-7364-4e5a-9f41-7368617265ab";
const CUPS_PORT: u16 = 631;

// ---- Carpetas compartidas ----------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Share {
    pub name: String,
    pub path: PathBuf,
    pub owner: String,
    pub writable: bool,
    /// También la ve, sin poder cambiarla, quien no tiene cuenta.
    pub guests: bool,
}

pub(crate) fn load_shares() -> Vec<Share> {
    parse_shares(&std::fs::read_to_string(SHARES_FILE).unwrap_or_default())
}

fn render_shares(shares: &[Share]) -> String {
    let mut out = String::from(
        "# Carpetas compartidas de Malus DE. Lo escribe Ajustes > General > Compartir;\n\
         # los cambios hechos a mano se pierden.\n",
    );
    if shares.iter().any(|s| s.guests) {
        // Un nombre que no existe entra como invitado; una contraseña mal escrita sigue sin entrar.
        out.push_str("\n[global]\n   map to guest = Bad User\n");
    }
    for s in shares {
        let (name, path, owner) = (&s.name, s.path.display(), &s.owner);
        // La carpeta de inicio está cerrada para los demás: quien puede entrar la lee como si fuera su dueño, y
        // solo el dueño escribe.
        let who = if s.guests { "guest ok = yes".to_string() } else { format!("valid users = {owner}, @{SHARING_GROUP}") };
        let writers = if s.writable { owner.as_str() } else { "" };
        out.push_str(&format!(
            "\n[{name}]\n   path = {path}\n   {who}\n   force user = {owner}\n   read only = yes\n   write list = {writers}\n   browseable = yes\n"
        ));
    }
    out
}

fn parse_shares(raw: &str) -> Vec<Share> {
    let mut shares: Vec<Share> = Vec::new();
    for line in raw.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            shares.push(Share { name: name.into(), path: PathBuf::new(), owner: String::new(), writable: false, guests: false });
        } else if let (Some(share), Some((key, value))) = (shares.last_mut(), line.split_once('=')) {
            let value = value.trim();
            match key.trim() {
                "path" => share.path = value.into(),
                "valid users" => share.owner = value.split(',').next().unwrap_or_default().trim().into(),
                "force user" => share.owner = value.into(),
                "read only" => share.writable = value == "no",
                "write list" => share.writable = !value.is_empty(),
                "guest ok" => share.guests = value == "yes",
                _ => {}
            }
        }
    }
    // `[homes]` no lleva ruta: lo añade el script para no compartir la carpeta personal entera.
    shares.retain(|s| !s.path.as_os_str().is_empty());
    shares
}

/// Comprueba que `folder` se pueda compartir y le da un nombre que no esté en uso.
///
/// Solo carpetas de dentro de la personal: fuera, SELinux no deja entrar a Samba, y la personal
/// entera incluye claves y configuración.
pub(crate) fn new_share(folder: &Path, home: &Path, owner: &str, existing: &[Share]) -> Result<Share, String> {
    let invalid = |key: &str| Err(tf(key, &[("folder", &folder.to_string_lossy())]));
    let (Ok(path), Ok(home)) = (folder.canonicalize(), home.canonicalize()) else {
        return invalid("settings_general.sharing_files_err_missing");
    };
    if path == home || !path.starts_with(&home) {
        return invalid("settings_general.sharing_files_err_outside");
    }
    // smb.conf sustituye los `%x` y une las líneas que acaban en `\`.
    let safe = path.to_str().is_some_and(|p| {
        !p.chars().any(|c| c.is_control() || matches!(c, '%' | '\\' | '"')) && p.trim() == p
    });
    if !safe {
        return invalid("settings_general.sharing_files_err_chars");
    }
    if existing.iter().any(|s| s.path == path) {
        return invalid("settings_general.sharing_files_err_duplicate");
    }
    let base: String = path
        .file_name()
        .map(|n| n.to_string_lossy().chars().filter(|c| !"%<>*?|/\\+=;:\",[]$#".contains(*c)).take(60).collect())
        .unwrap_or_default();
    let base = base.trim();
    let base = if base.is_empty() { "Malus" } else { base };
    let taken = |name: &str| {
        let name = name.to_lowercase();
        ["global", "homes", "printers", "ipc", "print"].contains(&name.as_str())
            || existing.iter().any(|s| s.name.to_lowercase() == name)
    };
    let name = std::iter::once(base.to_string())
        .chain((2..).map(|n| format!("{base} {n}")))
        .find(|n| !taken(n))
        .unwrap_or_default();
    Ok(Share { name, path, owner: owner.to_string(), writable: true, guests: existing.iter().any(|s| s.guests) })
}

/// La Carpeta Pública, que es lo que macOS comparte de entrada. `None` si no existe.
pub(crate) fn default_share(owner: &str) -> Option<Share> {
    let public = glib::user_special_dir(glib::UserDirectory::PublicShare)?;
    new_share(&public, &glib::home_dir(), owner, &[]).ok()
}

// ---- Estado ------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Service {
    pub active: bool,
    pub installed: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Status {
    pub files: Service,
    pub login: Service,
    pub printers: Service,
    pub internet: bool,
    pub shares: Vec<Share>,
    pub hostname: String,
    /// `equipo.local`, tal como Avahi lo anuncia en la red. Puede llevar un número detrás si otro
    /// equipo ya usa el nombre. `None` si no se anuncia.
    pub local_name: Option<String>,
    /// Con qué entrar desde otro equipo: `local_name` o, si no hay, la IP.
    pub address: String,
}

pub(crate) fn load_status() -> Status {
    let short = hostname().split('.').next().unwrap_or_default().to_string();
    let local_name = announced_name();
    let address = local_name.clone().or_else(local_ip).unwrap_or_else(|| short.clone());
    let tcp = ["/proc/net/tcp", "/proc/net/tcp6"].map(|p| std::fs::read_to_string(p).unwrap_or_default()).concat();
    Status {
        files: Service { active: files_active(), installed: installed("smbd") },
        login: Service {
            active: unit_active(&["sshd.service", "ssh.service", "sshd.socket", "ssh.socket"]),
            installed: installed("sshd"),
        },
        // CUPS solo escucha fuera de este equipo cuando comparte sus impresoras, y su
        // configuración no se puede leer sin ser administrador.
        printers: Service { active: listens_outside(&tcp, CUPS_PORT), installed: installed("cupsd") },
        internet: nmcli(&["-g", "UUID", "connection", "show", "--active"])
            .is_ok_and(|out| out.lines().any(|l| l.trim() == HOTSPOT_UUID)),
        shares: load_shares(),
        hostname: short,
        local_name,
        address,
    }
}

/// El nombre del equipo ahora mismo. `glib::host_name` no vale: guarda el primero que lee.
pub(crate) fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_string())
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| glib::host_name().to_string())
}

fn announced_name() -> Option<String> {
    // Preguntar por D-Bus arrancaría Avahi si está parado.
    if !unit_active(&["avahi-daemon.service"]) {
        return None;
    }
    let args = ["--system", "call", "org.freedesktop.Avahi", "/", "org.freedesktop.Avahi.Server", "GetHostNameFqdn"];
    let out = Command::new("busctl").args(args).output().ok().filter(|out| out.status.success())?;
    parse_busctl_string(&String::from_utf8_lossy(&out.stdout))
}

/// `s "equipo.local"` → `equipo.local`.
fn parse_busctl_string(reply: &str) -> Option<String> {
    let name = reply.trim().strip_prefix("s \"")?.strip_suffix('"')?;
    (!name.is_empty()).then(|| name.to_string())
}

/// Se comparten carpetas ahora mismo.
pub(crate) fn files_active() -> bool {
    unit_active(&["smb.service", "smbd.service"])
}

/// Alguna de las unidades está en marcha (`is-active` acepta varias y basta con una).
pub(crate) fn unit_active(units: &[&str]) -> bool {
    Command::new("systemctl").args(["is-active", "--quiet"]).args(units).status().is_ok_and(|s| s.success())
}

pub(crate) fn installed(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/usr/bin", "/sbin"].map(PathBuf::from))
        .any(|dir| dir.join(program).is_file())
}

/// Hay un socket TCP a la escucha en `port` que no es solo de este equipo.
/// `table` es el contenido de `/proc/net/tcp` y `tcp6` (direcciones en hexadecimal).
fn listens_outside(table: &str, port: u16) -> bool {
    const LISTEN: &str = "0A";
    table.lines().any(|line| {
        let mut fields = line.split_whitespace().skip(1);
        let (Some(local), Some(_), Some(state)) = (fields.next(), fields.next(), fields.next()) else { return false };
        let Some((addr, p)) = local.split_once(':') else { return false };
        // 127.x.x.x acaba en 7F (orden de bytes invertido); ::1 es todo ceros salvo el último grupo.
        let loopback = (addr.len() == 8 && addr.ends_with("7F")) || addr == "00000000000000000000000001000000";
        state == LISTEN && !loopback && u16::from_str_radix(p, 16) == Ok(port)
    })
}

/// La IP de este equipo en la red. Conectar un socket UDP no envía nada: solo elige la ruta.
fn local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// Las colas de impresión de este equipo.
pub(crate) fn printers() -> Vec<String> {
    let out = Command::new("lpstat").env("LC_ALL", "C").arg("-v").output();
    let out = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_prefix("device for ")?.split_once(':'))
        .map(|(name, _)| name.replace('_', " "))
        .collect()
}

// ---- Cambios con privilegios -------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Se cerró la petición de contraseña de administrador: no hay nada que avisar.
    Cancelled,
    /// Samba aún no tiene contraseña para este usuario.
    NeedsPassword,
    /// El nombre cambió, pero `nombre.local` no responde en la red.
    NotAnnounced,
    Message(String),
}

impl Failure {
    /// Códigos de `malus-de-sharing.sh` y de pkexec (126 y 127: cancelado o denegado).
    fn from_exit(code: Option<i32>, stderr: &str) -> Self {
        let last = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("?");
        match code {
            Some(126) | Some(127) => Self::Cancelled,
            Some(10) => Self::NeedsPassword,
            Some(11) => Self::Message(tf("settings_general.sharing_err_package", &[("package", last)])),
            Some(12) => Self::NotAnnounced,
            _ => Self::Message(last.to_string()),
        }
    }
}

pub(crate) type Outcome = Result<(), Failure>;

pub(crate) fn pkexec(args: &[&str], stdin: &str) -> Outcome {
    pkexec_output(args, stdin).map(drop)
}

/// Como [`pkexec`], con lo que el programa escriba.
pub(crate) fn pkexec_output(args: &[&str], stdin: &str) -> Result<String, Failure> {
    let fail = |e: std::io::Error| Failure::Message(format!("pkexec: {e}"));
    let mut child = Command::new("pkexec")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(fail)?;
    if let Some(mut pipe) = child.stdin.take() {
        // Si se cancela la autorización nadie lee la entrada; el motivo lo da el código de salida.
        let _ = pipe.write_all(stdin.as_bytes());
    }
    let out = child.wait_with_output().map_err(fail)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(Failure::from_exit(out.status.code(), &String::from_utf8_lossy(&out.stderr)))
}

pub(crate) fn run_script(args: &[&str], stdin: &str) -> Outcome {
    let mut all = vec!["sh", "-c", SCRIPT, "malus-de-sharing"];
    all.extend(args);
    pkexec(&all, stdin)
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

pub(crate) fn set_login(on: bool) -> Outcome {
    run_script(&["ssh", on_off(on)], "")
}

pub(crate) fn set_printers(on: bool) -> Outcome {
    run_script(&["printers", on_off(on)], "")
}

/// Instala GNOME Online Accounts, para las cuentas de Internet.
pub(crate) fn install_accounts() -> Outcome {
    run_script(&["accounts", "on"], "")?;
    // Para que el bus de la sesión lo encuentre sin volver a entrar.
    if let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        let dbus = "org.freedesktop.DBus";
        let _ = bus.call_sync(Some(dbus), "/org/freedesktop/DBus", dbus, "ReloadConfig", None, None, gio::DBusCallFlags::NONE, 5_000, gio::Cancellable::NONE);
    }
    Ok(())
}

pub(crate) fn stop_files() -> Outcome {
    run_script(&["files", "off"], "")
}

/// Deja ver las carpetas compartidas, sin cambiarlas, a quien no tiene cuenta en este equipo.
pub(crate) fn set_guest_access(on: bool) -> Outcome {
    let shares: Vec<Share> = load_shares().into_iter().map(|share| Share { guests: on, ..share }).collect();
    let Some(owner) = shares.first().map(|share| share.owner.clone()) else { return Ok(()) };
    start_files(&shares, &owner, None)
}

/// Comparte `shares` por Samba. `password` solo hace falta la primera vez o para cambiarla.
pub(crate) fn start_files(shares: &[Share], user: &str, password: Option<&str>) -> Outcome {
    let stdin = format!("{}\n{}", password.unwrap_or_default(), render_shares(shares));
    run_script(&["files", "on", user], &stdin)
}

pub(crate) fn valid_hostname(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// Cambia el nombre del equipo y hace que `nombre.local` responda en la red.
pub(crate) fn set_hostname(name: &str) -> Outcome {
    if !valid_hostname(name) {
        return Err(Failure::Message(name.to_string()));
    }
    run_script(&["hostname", "set", name], "")
}

/// Cumple lo que pide Samba en una línea de la entrada estándar y un mínimo razonable: con ella
/// se entra desde la red.
pub(crate) fn valid_password(password: &str) -> bool {
    password.chars().count() >= 8 && !password.chars().any(char::is_control)
}

// ---- Internet (punto de acceso) ----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HotspotBlock {
    NoWifi,
    NoAccessPointMode,
    NoInternet,
    /// La conexión a Internet llega por la misma tarjeta Wi-Fi que haría de punto de acceso.
    InternetIsWifi,
    NoDnsmasq,
}

impl HotspotBlock {
    /// Clave del texto que lo explica.
    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::NoWifi => "settings_general.sharing_internet_no_wifi",
            Self::NoAccessPointMode => "settings_general.sharing_internet_no_ap",
            Self::NoInternet => "settings_general.sharing_internet_no_uplink",
            Self::InternetIsWifi => "settings_general.sharing_internet_is_wifi",
            Self::NoDnsmasq => "settings_general.sharing_internet_no_dnsmasq",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Hotspot {
    pub ssid: String,
    pub password: String,
    /// Nombre de la conexión que se comparte.
    pub uplink: String,
    pub wifi: String,
    /// Las tarjetas de red por cable que no traen la conexión que se comparte.
    pub wired: Vec<String>,
    pub block: Option<HotspotBlock>,
}

/// Un dispositivo de `nmcli device` (nombre, tipo y conexión activa).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Device {
    name: String,
    kind: String,
    connection: String,
}

fn parse_devices(raw: &str) -> Vec<Device> {
    raw.lines()
        .filter_map(|line| {
            // El nombre de la conexión va al final porque puede llevar «:».
            let mut parts = line.splitn(3, ':');
            Some(Device {
                name: parts.next()?.to_string(),
                kind: parts.next()?.to_string(),
                connection: parts.next()?.to_string(),
            })
        })
        .collect()
}

/// Tarjeta Wi-Fi que haría de punto de acceso y conexión que compartiría, o por qué no se puede.
/// `default` son las interfaces con ruta por defecto, de más a menos prioritaria.
fn plan_hotspot(devices: &[Device], default: &[String]) -> Result<(String, String), HotspotBlock> {
    let wifi = devices.iter().find(|d| d.kind == "wifi").ok_or(HotspotBlock::NoWifi)?;
    // Una VPN sale por otra interfaz: compartir la de debajo es lo que hace NetworkManager.
    let uplinks: Vec<&Device> =
        default.iter().filter_map(|name| devices.iter().find(|d| &d.name == name)).collect();
    match uplinks.iter().find(|d| d.kind != "wifi") {
        Some(up) => Ok((wifi.name.clone(), up.connection.clone())),
        None if uplinks.is_empty() => Err(HotspotBlock::NoInternet),
        None => Err(HotspotBlock::InternetIsWifi),
    }
}

/// Interfaces con ruta por defecto en `/proc/net/route`, por métrica.
fn default_interfaces(routes: &str) -> Vec<String> {
    let mut found: Vec<(u32, String)> = routes
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            (f.get(1) == Some(&"00000000")).then(|| (f.get(6).and_then(|m| m.parse().ok()).unwrap_or(0), f[0].to_string()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, name)| name).collect()
}

fn nmcli(args: &[&str]) -> Result<String, String> {
    crate::vpn_pane::run_nmcli(&[&["-e", "no"], args].concat())
}

pub(crate) fn load_hotspot() -> Hotspot {
    let profile = |field: &str| {
        nmcli(&["-s", "-g", field, "connection", "show", "uuid", HOTSPOT_UUID])
            .map(|v| v.trim_end_matches('\n').to_string())
            .unwrap_or_default()
    };
    let mut hotspot = Hotspot {
        ssid: profile("802-11-wireless.ssid"),
        password: profile("802-11-wireless-security.psk"),
        ..Default::default()
    };
    if hotspot.ssid.is_empty() {
        hotspot.ssid = hostname().chars().take(32).collect();
    }
    if hotspot.password.is_empty() {
        hotspot.password = random_password();
    }
    let devices = parse_devices(&nmcli(&["-g", "DEVICE,TYPE,CONNECTION", "device"]).unwrap_or_default());
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    match plan_hotspot(&devices, &default_interfaces(&routes)) {
        Ok((wifi, uplink)) => {
            if !supports_access_point(&wifi) {
                hotspot.block = Some(HotspotBlock::NoAccessPointMode);
            } else if !installed("dnsmasq") {
                hotspot.block = Some(HotspotBlock::NoDnsmasq);
            }
            (hotspot.wifi, hotspot.uplink) = (wifi, uplink);
        }
        Err(block) => hotspot.block = Some(block),
    }
    hotspot.wired = devices
        .into_iter()
        .filter(|d| d.kind == "ethernet" && (d.connection.is_empty() || d.connection != hotspot.uplink))
        .map(|d| d.name)
        .collect();
    hotspot
}

/// Aparte de [`nmcli`] porque el «yes»/«no» sale traducido al idioma de la sesión.
fn supports_access_point(wifi: &str) -> bool {
    let out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-g", "WIFI-PROPERTIES.AP", "device", "show", wifi])
        .output();
    // Sin respuesta se deja probar: el error real lo dará NetworkManager al activarlo.
    out.map_or(true, |o| String::from_utf8_lossy(&o.stdout).trim() != "no")
}

/// 12 caracteres sin los que se confunden al leerlos (0/O, 1/l/I).
fn random_password() -> String {
    const CHARS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0u8; 12];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes));
    if read.is_err() {
        return String::new();
    }
    bytes.iter().map(|b| CHARS[(*b % 32) as usize] as char).collect()
}

/// Lo que aceptan las redes WPA: nombre de 1 a 32 bytes y contraseña de 8 a 63 caracteres ASCII.
pub(crate) fn valid_hotspot(ssid: &str, password: &str) -> bool {
    (1..=32).contains(&ssid.len())
        && !ssid.chars().any(char::is_control)
        && (8..=63).contains(&password.len())
        && password.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// Guarda el perfil y lo activa. Por D-Bus para que la contraseña no pase por los argumentos.
pub(crate) fn start_hotspot(hotspot: &Hotspot, user: &str) -> Outcome {
    save_hotspot(hotspot, user).map_err(|e| Failure::Message(e.to_string()))?;
    nmcli(&["--wait", "25", "connection", "up", "uuid", HOTSPOT_UUID]).map(|_| ()).map_err(Failure::Message)
}

pub(crate) fn stop_hotspot() -> Outcome {
    nmcli(&["connection", "down", "uuid", HOTSPOT_UUID]).map(|_| ()).map_err(Failure::Message)
}

fn save_hotspot(hotspot: &Hotspot, user: &str) -> zbus::Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedObjectPath, Value};

    const NM: &str = "org.freedesktop.NetworkManager";
    const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
    const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";

    let ccmp = || Value::from(vec!["ccmp"]);
    let settings: HashMap<&str, HashMap<&str, Value<'_>>> = HashMap::from([
        (
            "connection",
            HashMap::from([
                ("id", Value::from(t("settings_general.sharing_internet_profile"))),
                ("uuid", Value::from(HOTSPOT_UUID)),
                ("type", Value::from("802-11-wireless")),
                ("interface-name", Value::from(hotspot.wifi.as_str())),
                ("autoconnect", Value::from(false)),
                // Solo de este usuario: así NetworkManager no pide la contraseña de administrador.
                ("permissions", Value::from(vec![format!("user:{user}:")])),
            ]),
        ),
        (
            "802-11-wireless",
            HashMap::from([
                ("ssid", Value::from(hotspot.ssid.as_bytes().to_vec())),
                ("mode", Value::from("ap")),
                // 2,4 GHz: la ven todos los equipos y no depende de los canales de radar.
                ("band", Value::from("bg")),
            ]),
        ),
        (
            "802-11-wireless-security",
            HashMap::from([
                ("key-mgmt", Value::from("wpa-psk")),
                ("proto", Value::from(vec!["rsn"])),
                ("pairwise", ccmp()),
                ("group", ccmp()),
                ("psk", Value::from(hotspot.password.as_str())),
            ]),
        ),
        ("ipv4", HashMap::from([("method", Value::from("shared"))])),
        ("ipv6", HashMap::from([("method", Value::from("disabled"))])),
    ]);

    let bus = zbus::blocking::Connection::system()?;
    let existing: Option<OwnedObjectPath> = bus
        .call_method(Some(NM), SETTINGS_PATH, Some(SETTINGS), "GetConnectionByUuid", &(HOTSPOT_UUID,))
        .ok()
        .and_then(|reply| reply.body().deserialize().ok());
    match existing {
        Some(path) => {
            bus.call_method(Some(NM), path.as_str(), Some("org.freedesktop.NetworkManager.Settings.Connection"), "Update", &(settings,))?
        }
        None => bus.call_method(Some(NM), SETTINGS_PATH, Some(SETTINGS), "AddConnection", &(settings,))?,
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("malus-sharing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn share(name: &str, path: &str, writable: bool) -> Share {
        Share { name: name.into(), path: path.into(), owner: "ana".into(), writable, guests: false }
    }

    #[test]
    fn shares_survive_a_round_trip() {
        let shares = vec![share("Público", "/home/ana/Público", true), share("Fotos 2026", "/home/ana/Mis fotos", false)];
        let mut raw = render_shares(&shares);
        assert_eq!(parse_shares(&raw), shares);
        // Lo que añade el script no es una carpeta de la lista.
        raw.push_str("\n[homes]\n   available = no\n");
        assert_eq!(parse_shares(&raw), shares);
        assert!(parse_shares("").is_empty());
        // Lo que escribían las versiones anteriores.
        let old = "[Público]\n   path = /home/ana/Público\n   valid users = ana\n   read only = no\n";
        assert_eq!(parse_shares(old), [share("Público", "/home/ana/Público", true)]);
    }

    #[test]
    fn guests_only_read() {
        let shares = [Share { guests: true, ..share("Público", "/home/ana/Público", true) }];
        let conf = render_shares(&shares);
        assert_eq!(parse_shares(&conf), shares);
        for line in ["map to guest = Bad User", "guest ok = yes", "read only = yes", "write list = ana"] {
            assert!(conf.contains(line), "{line}");
        }
        assert!(!conf.contains("valid users"));
        assert!(!render_shares(&[share("Público", "/home/ana/Público", true)]).contains("guest"));
    }

    #[test]
    fn only_safe_folders_inside_home_can_be_shared() {
        let root = temp_dir("carpetas");
        let home = root.join("ana");
        for dir in ["ana/Fotos", "ana/otra/Fotos", "ana/100%u", "ana/[global]", "ana/homes", "beto"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(root.join("beto"), home.join("enlace")).unwrap();
        let add = |dir: &str, existing: &[Share]| new_share(&root.join(dir), &home, "ana", existing);

        let photos = add("ana/Fotos", &[]).unwrap();
        assert_eq!((photos.name.as_str(), photos.writable), ("Fotos", true));
        assert!(add("ana/Fotos", &[photos.clone()]).is_err(), "repetida");
        assert_eq!(add("ana/otra/Fotos", &[photos]).unwrap().name, "Fotos 2");
        // Nombres con significado propio en smb.conf.
        assert_eq!(add("ana/[global]", &[]).unwrap().name, "global 2");
        assert_eq!(add("ana/homes", &[]).unwrap().name, "homes 2");
        for bad in ["ana", "beto", "ana/enlace", "ana/../beto", "ana/no-existe", "ana/100%u", ""] {
            assert!(add(bad, &[]).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_ports_open_to_the_network() {
        let head = "  sl  local_address rem_address   st\n";
        let line = |addr: &str, state: &str| format!("{head}   0: {addr}:0277 00000000:0000 {state} 0 0\n");
        assert!(listens_outside(&line("00000000", "0A"), 631));
        assert!(listens_outside(&line("00000000000000000000000000000000", "0A"), 631));
        assert!(!listens_outside(&line("00000000", "0A"), 632));
        assert!(!listens_outside(&line("00000000", "01"), 631), "conexión, no escucha");
        assert!(!listens_outside(&line("0100007F", "0A"), 631), "127.0.0.1");
        assert!(!listens_outside(&line("00000000000000000000000001000000", "0A"), 631), "::1");
    }

    #[test]
    fn hotspot_needs_internet_from_another_card() {
        let devices = parse_devices("wlan0:wifi:Casa: planta 2\neth0:ethernet:Cable\nusb0:ethernet:Teléfono\nlo:loopback:lo\n");
        assert_eq!(devices[0].connection, "Casa: planta 2");
        let plan = |names: &[&str]| plan_hotspot(&devices, &names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(plan(&["eth0", "wlan0"]), Ok(("wlan0".into(), "Cable".into())));
        // La Wi-Fi puede ser la preferida y haber además un cable.
        assert_eq!(plan(&["wlan0", "usb0"]), Ok(("wlan0".into(), "Teléfono".into())));
        assert_eq!(plan(&["wlan0"]), Err(HotspotBlock::InternetIsWifi));
        assert_eq!(plan(&[]), Err(HotspotBlock::NoInternet));
        assert_eq!(plan_hotspot(&devices[1..], &["eth0".into()]), Err(HotspotBlock::NoWifi));
    }

    #[test]
    fn default_routes_go_by_metric() {
        let routes = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
                      wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\n\
                      eth0\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\n\
                      eth0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\n";
        assert_eq!(default_interfaces(routes), ["eth0", "wlan0"]);
    }

    #[test]
    fn validates_names_and_passwords() {
        assert!(valid_hostname("mi-equipo2") && valid_hostname(&"a".repeat(63)));
        for bad in ["", "-a", "a-", "mi equipo", "año", "a.b", &"a".repeat(64)] {
            assert!(!valid_hostname(bad), "{bad}");
        }
        assert!(valid_password("contraseña larga") && !valid_password("1234567") && !valid_password("1234567\n8"));
        assert!(valid_hotspot("Mi equipo", "12345678"));
        assert!(!valid_hotspot("", "12345678") && !valid_hotspot(&"ñ".repeat(17), "12345678"));
        assert!(!valid_hotspot("Red", "1234567") && !valid_hotspot("Red", "contraseña"));
        let password = random_password();
        assert!(valid_hotspot("Red", &password) && password != random_password());
    }

    #[test]
    fn exit_codes_say_what_happened() {
        assert_eq!(Failure::from_exit(Some(126), ""), Failure::Cancelled);
        assert_eq!(Failure::from_exit(Some(10), "smbpasswd"), Failure::NeedsPassword);
        assert_eq!(Failure::from_exit(Some(12), "avahi"), Failure::NotAnnounced);
        assert_eq!(Failure::from_exit(Some(1), "uno\ndos\n\n"), Failure::Message("dos".into()));
    }

    #[test]
    fn reads_the_name_announced_by_avahi() {
        assert_eq!(parse_busctl_string("s \"ana-2.local\"\n").as_deref(), Some("ana-2.local"));
        assert_eq!(parse_busctl_string("s \"\"\n"), None);
        assert_eq!(parse_busctl_string(""), None);
        assert!(!hostname().is_empty() && !hostname().contains('\n'));
    }

    /// El script con programas simulados: cada uno apunta en `log` cómo lo llamaron.
    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(name: &str) -> Self {
            let sandbox = Self { root: temp_dir(name) };
            for dir in ["bin", "etc/samba", "state"] {
                std::fs::create_dir_all(sandbox.root.join(dir)).unwrap();
            }
            // Los de verdad que usa el script; los demás no existen aquí.
            for real in ["sh", "cat", "cp", "rm", "mkdir", "mktemp", "chmod", "grep", "sed", "id"] {
                let path = std::env::split_paths(&std::env::var_os("PATH").unwrap())
                    .map(|d| d.join(real))
                    .find(|p| p.is_file())
                    .unwrap();
                std::os::unix::fs::symlink(path, sandbox.root.join("bin").join(real)).unwrap();
            }
            sandbox.fake("systemctl", r#"case "$1 $2" in "cat ssh.service"|"cat smbd.service") exit 1;; "is-active"*|"is-enabled"*) exit 1;; esac"#);
            sandbox.fake("ip", "");
            sandbox.fake("firewall-cmd", r#"case "$*" in *get-default-zone*) echo public;; *query-service*) grep -q abierto "$ROOT/fw" 2>/dev/null;; esac"#);
            sandbox
        }

        fn fake(&self, name: &str, body: &str) {
            let path = self.root.join("bin").join(name);
            let root = self.root.display();
            std::fs::write(&path, format!("#!/bin/sh\nROOT='{root}'\necho \"{name} $*\" >>\"$ROOT/log\"\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn fake_samba(&self) {
            self.fake("smbd", "");
            self.fake("testparm", r#"[ ! -f "$ROOT/invalida" ]"#);
            self.fake("smbpasswd", r#"case "$1" in -s) cat >"$ROOT/clave";; esac"#);
            self.fake("pdbedit", r#"[ -f "$ROOT/clave" ]"#);
        }

        /// Ejecuta el script y devuelve su código de salida y lo que llamó.
        fn run(&self, args: &[&str], stdin: &str) -> (i32, String) {
            let _ = std::fs::remove_file(self.root.join("log"));
            let mut child = Command::new(self.root.join("bin/sh"))
                .args(["-c", SCRIPT, "malus-de-sharing"])
                .args(args)
                .env_clear()
                .env("PATH", self.root.join("bin"))
                .env("MALUS_TEST_ETC", self.root.join("etc"))
                .env("MALUS_TEST_STATE", self.root.join("state"))
                .stdin(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
            let code = child.wait().unwrap().code().unwrap();
            (code, std::fs::read_to_string(self.root.join("log")).unwrap_or_default())
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.root.join(file)).unwrap_or_default()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn script_closes_only_the_firewall_rules_it_opened() {
        let sandbox = Sandbox::new("ssh");
        sandbox.fake("sshd", "");
        let (code, log) = sandbox.run(&["ssh", "on"], "");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("systemctl enable --now sshd.service"), "{log}");
        assert!(log.contains("firewall-cmd --permanent --zone=public --add-service=ssh"), "{log}");
        let (code, log) = sandbox.run(&["ssh", "off"], "");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("systemctl disable --now sshd.service"), "{log}");
        assert!(log.contains("--permanent --zone=public --remove-service=ssh"), "{log}");

        // Si ya estaba abierto, ni lo abre ni lo cierra.
        std::fs::write(sandbox.root.join("fw"), "abierto").unwrap();
        let (_, on) = sandbox.run(&["ssh", "on"], "");
        let (_, off) = sandbox.run(&["ssh", "off"], "");
        assert!(!on.contains("add-service") && !off.contains("remove-service"), "{on}{off}");
    }

    #[test]
    fn script_shares_folders_and_keeps_the_password_out_of_arguments() {
        let sandbox = Sandbox::new("smb");
        sandbox.fake_samba();
        let user = String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap();
        let user = user.trim();
        let original = "[global]\n   workgroup = CASA\n[homes]\n   read only = no\n";
        std::fs::write(sandbox.root.join("etc/samba/smb.conf"), original).unwrap();
        let shares = [share("Público", "/home/ana/Público", true)];
        let stdin = |password: &str| format!("{password}\n{}", render_shares(&shares));

        // Sin contraseña guardada no toca nada.
        assert_eq!(sandbox.run(&["files", "on", user], &stdin("")).0, 10);
        assert_eq!(sandbox.read("etc/samba/smb.conf"), original);

        // Una configuración que Samba rechaza se deshace.
        std::fs::write(sandbox.root.join("invalida"), "").unwrap();
        assert_eq!(sandbox.run(&["files", "on", user], &stdin("Mi clave 1")).0, 1);
        assert_eq!(sandbox.read("etc/samba/smb.conf"), original);
        assert_eq!(sandbox.read("etc/samba/malus-de-shares.conf"), "");
        std::fs::remove_file(sandbox.root.join("invalida")).unwrap();

        let (code, log) = sandbox.run(&["files", "on", user], &stdin("Mi clave 1"));
        assert_eq!(code, 0, "{log}");
        assert!(!log.contains("Mi clave 1"), "{log}");
        assert_eq!(sandbox.read("clave"), "Mi clave 1\nMi clave 1\n");
        let conf = sandbox.read("etc/samba/malus-de-shares.conf");
        assert_eq!(parse_shares(&conf), shares);
        // La carpeta personal entera, que smb.conf comparte de fábrica, queda fuera.
        assert!(conf.contains("[homes]\n   available = no"), "{conf}");

        // Repetirlo, ya sin contraseña, no duplica la línea de smb.conf ni pierde [homes].
        assert_eq!(sandbox.run(&["files", "on", user], &stdin("")).0, 0);
        let smb = sandbox.read("etc/samba/smb.conf");
        assert!(smb.starts_with(original) && smb.matches("include = ").count() == 1, "{smb}");
        assert_eq!(sandbox.read("etc/samba/malus-de-shares.conf"), conf);
        assert!(sandbox.run(&["files", "off"], "").1.contains("systemctl disable --now smb.service"));
    }

    #[test]
    fn script_gets_ready_to_print_without_sharing_anything() {
        let sandbox = Sandbox::new("print");
        // Sin gestor de paquetes no se pueden instalar los escáneres, pero la impresión se activa igual.
        for program in ["cupsd", "cupsctl", "smbclient"] {
            sandbox.fake(program, "");
        }
        let (code, log) = sandbox.run(&["printing", "on"], "");
        assert!(code == 0 && log.contains("systemctl enable --now cups.service"), "{log}");
        sandbox.fake("dnf", "");
        let (code, log) = sandbox.run(&["printing", "on"], "");
        assert!(code == 0 && log.contains("dnf install -y sane-airscan"), "{log}");
        assert!(!log.contains("cupsctl") && !log.contains("firewall"), "{log}");
        assert_eq!(sandbox.run(&["printing", "windows"], ""), (0, String::new()));
    }

    #[test]
    fn script_installs_the_accounts_service() {
        let sandbox = Sandbox::new("accounts");
        assert_eq!(sandbox.run(&["accounts", "on"], "").0, 11);
        sandbox.fake("dnf", "");
        let (code, log) = sandbox.run(&["accounts", "on"], "");
        assert!(code == 0 && log.contains("dnf install -y gnome-online-accounts") && log.contains("gvfs-goa"), "{log}");
        assert!(!log.contains("systemctl") && !log.contains("firewall"), "{log}");
    }

    #[test]
    fn script_shares_the_printers_that_already_existed() {
        let sandbox = Sandbox::new("cups");
        for program in ["cupsd", "cupsctl", "lpadmin"] {
            sandbox.fake(program, "");
        }
        sandbox.fake("lpstat", "echo 'device for HP_Laser: ipp://impresora/ipp'");
        let (code, log) = sandbox.run(&["printers", "on"], "");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("cupsctl --share-printers"), "{log}");
        assert!(log.contains("lpadmin -p HP_Laser -o printer-is-shared=true"), "{log}");
        let (_, log) = sandbox.run(&["printers", "off"], "");
        assert!(log.contains("cupsctl --no-share-printers") && !log.contains("disable"), "{log}");
    }

    /// Avahi simulado: anuncia lo que haya en `anunciado` y acepta otro nombre salvo que exista `terco`.
    fn fake_avahi(sandbox: &Sandbox, announced: &str) {
        sandbox.fake("hostnamectl", "");
        sandbox.fake("avahi-daemon", "");
        std::fs::write(sandbox.root.join("anunciado"), announced).unwrap();
        sandbox.fake(
            "busctl",
            r#"case "$6" in GetHostName) printf 's "%s"\n' "$(cat "$ROOT/anunciado")";; SetHostName) [ ! -f "$ROOT/terco" ] && echo "$8" >"$ROOT/anunciado";; esac"#,
        );
    }

    #[test]
    fn script_changes_the_name_and_announces_it() {
        let sandbox = Sandbox::new("nombre");
        fake_avahi(&sandbox, "viejo");
        let (code, log) = sandbox.run(&["hostname", "set", "nuevo"], "");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("hostnamectl set-hostname nuevo\n"), "{log}");
        assert!(log.contains("systemctl enable --now avahi-daemon.service"), "{log}");
        assert_eq!(sandbox.read("anunciado").trim(), "nuevo");
        assert!(!log.contains("restart"), "{log}");
        assert!(log.contains("--add-service=mdns"), "{log}");

        // Si ya lo anuncia no se le dice nada; si no acepta el nombre, se reinicia.
        let (_, log) = sandbox.run(&["hostname", "set", "nuevo"], "");
        assert!(!log.contains("SetHostName") && !log.contains("restart"), "{log}");
        std::fs::write(sandbox.root.join("terco"), "").unwrap();
        let (code, log) = sandbox.run(&["hostname", "set", "otro"], "");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("systemctl restart avahi-daemon.service"), "{log}");
    }

    #[test]
    fn script_says_when_the_new_name_is_not_announced() {
        let sandbox = Sandbox::new("nombre-sin-avahi");
        sandbox.fake("hostnamectl", "");
        let (code, log) = sandbox.run(&["hostname", "set", "nuevo"], "");
        assert_eq!(code, 12, "{log}");
        assert!(log.contains("hostnamectl set-hostname nuevo\n"), "{log}");

        // Un nombre no válido, o un fallo al cambiarlo, no llega a Avahi.
        for bad in ["", "-a", "a-", "a b", "a;b", "a.b", "ñ"] {
            let (code, log) = sandbox.run(&["hostname", "set", bad], "");
            assert!(code != 0 && !log.contains("hostnamectl"), "{bad}: {code} {log}");
        }
        fake_avahi(&sandbox, "viejo");
        sandbox.fake("hostnamectl", "exit 1");
        let (code, log) = sandbox.run(&["hostname", "set", "nuevo"], "");
        assert!(code != 0 && code != 12 && !log.contains("busctl"), "{code} {log}");
    }

    #[test]
    fn script_says_which_package_it_cannot_install() {
        let sandbox = Sandbox::new("sin-gestor");
        assert_eq!(sandbox.run(&["printers", "on"], "").0, 11);
    }
}

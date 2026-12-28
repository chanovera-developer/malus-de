//! Impresoras (CUPS), escáneres (SANE) e impresoras compartidas por Windows (Samba): qué hay y cómo se
//! cambia. Aquí no hay nada de GTK; casi todo tarda y se llama desde un hilo.
//!
//! Los cambios se piden primero sin contraseña, que CUPS admite a quien administra el equipo, y solo si
//! dice que no se pasa por `pkexec`.

use crate::sharing::{installed, pkexec, run_script, Failure, Outcome};
use malus_de_common::config::{LAST_USED_PRINTER, PAPER_SIZES};
use malus_de_common::i18n::t;
use std::collections::HashMap;
use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    /// CUPS no está instalado.
    Missing,
    Stopped,
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Idle,
    Printing,
    Paused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Printer {
    /// Nombre de la cola: el que usan las órdenes.
    pub queue: String,
    /// Nombre que se enseña.
    pub name: String,
    pub location: String,
    pub uri: String,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Scanner {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub printers: Vec<Printer>,
    pub scanners: Vec<Scanner>,
    /// Cola predeterminada ahora mismo.
    pub default: Option<String>,
    /// Cola del último trabajo de esta cuenta.
    pub last_used: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeviceKind {
    Usb,
    Bonjour,
    Network,
}

/// Una impresora encontrada que aún no se ha agregado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Device {
    pub kind: DeviceKind,
    pub uri: String,
    pub name: String,
    pub model: String,
    pub location: String,
}

/// Controlador de CUPS (`lpinfo -m`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Driver {
    pub id: String,
    pub name: String,
}

/// Impresión sin controlador (IPP Everywhere, que es lo que usa AirPrint).
pub(crate) const DRIVERLESS: &str = "everywhere";
pub(crate) const GENERIC_POSTSCRIPT: &str = "drv:///sample.drv/generic.ppd";
pub(crate) const GENERIC_PCL: &str = "drv:///sample.drv/generpcl.ppd";

// ---- Órdenes -----------------------------------------------------------------------------

/// `program` con mensajes en inglés y sin perder los acentos de los nombres. Varias órdenes de CUPS están
/// en `sbin`, que en algunas distribuciones no está en el `PATH` de una cuenta normal.
fn tool(program: &str) -> Command {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = Command::new(program);
    command.env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE").env("PATH", format!("{path}:/usr/sbin:/sbin")).stdin(Stdio::null());
    command
}

fn stdout_of(command: &mut Command) -> String {
    command.output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default()
}

/// Un nombre o una dirección que se puede pasar a una orden sin que parezca una opción.
fn is_safe_arg(arg: &str) -> bool {
    !arg.is_empty() && !arg.starts_with('-') && !arg.chars().any(char::is_control)
}

/// La última línea que dice qué falló: CUPS avisa en todas las altas de que los controladores se retirarán.
fn error_line(stderr: &str) -> String {
    let line = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.contains("deprecated")).unwrap_or("?");
    line.split_once(": ").map_or(line, |(program, rest)| if program.contains(' ') { line } else { rest }).to_string()
}

fn is_refused(stderr: &str) -> bool {
    let text = stderr.to_ascii_lowercase();
    ["unauthorized", "forbidden", "not authorized", "authentication", "password"].iter().any(|w| text.contains(w))
}

/// Un cambio en CUPS. En una sesión aparte: sin terminal no puede quedarse esperando una contraseña.
fn admin(program: &str, args: &[&str]) -> Outcome {
    let out = tool("setsid").args(["-w", program]).args(args).output().map_err(|e| Failure::Message(format!("{program}: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !is_refused(&stderr) {
        return Err(Failure::Message(error_line(&stderr)));
    }
    let mut all = vec![program];
    all.extend(args);
    pkexec(&all, "").map_err(|failure| match failure {
        Failure::Message(text) => Failure::Message(error_line(&text)),
        other => other,
    })
}

// ---- Lo que hay --------------------------------------------------------------------------

pub(crate) fn service() -> Service {
    if !installed("cupsd") {
        Service::Missing
    } else if stdout_of(tool("lpstat").arg("-r")).contains("is running") {
        Service::Running
    } else {
        Service::Stopped
    }
}

pub(crate) fn snapshot() -> Snapshot {
    let scanners = std::thread::spawn(|| parse_scanimage(&stdout_of(tool("scanimage").arg("-L"))));
    let mut snap = Snapshot::default();
    if service() == Service::Running {
        (snap.printers, snap.default) = parse_lpstat(&stdout_of(tool("lpstat").args(["-l", "-p", "-d", "-v"])));
        let user = glib::user_name().to_string_lossy().into_owned();
        // «completed» son los que ya no esperan. Uno que se está imprimiendo también cuenta.
        let jobs = stdout_of(tool("lpstat").args(["-W", "completed", "-o"])) + &stdout_of(tool("lpstat").arg("-o"));
        snap.last_used = last_used(&jobs, &user, &snap.printers);
    }
    snap.scanners = scanners.join().unwrap_or_default();
    snap
}

/// `lpstat -l -p -d -v`.
fn parse_lpstat(raw: &str) -> (Vec<Printer>, Option<String>) {
    let mut printers: Vec<Printer> = Vec::new();
    let mut uris: HashMap<&str, &str> = HashMap::new();
    let mut default = None;
    for line in raw.lines() {
        if let Some(name) = line.strip_prefix("system default destination:") {
            default = Some(name.trim().to_string());
        } else if let Some((queue, uri)) = line.strip_prefix("device for ").and_then(|rest| rest.split_once(": ")) {
            uris.insert(queue, uri.trim());
        } else if let Some((queue, about)) = line.strip_prefix("printer ").and_then(|rest| rest.split_once(' ')) {
            let state = if about.starts_with("disabled") {
                State::Paused
            } else if about.starts_with("now printing") {
                State::Printing
            } else {
                State::Idle
            };
            printers.push(Printer { queue: queue.into(), name: queue.replace('_', " "), location: String::new(), uri: String::new(), state });
        } else if let (Some(printer), Some((key, value))) = (printers.last_mut(), line.trim().split_once(':')) {
            match (key, value.trim()) {
                (_, "") => {}
                ("Description", value) => printer.name = value.to_string(),
                ("Location", value) => printer.location = value.to_string(),
                _ => {}
            }
        }
    }
    for printer in &mut printers {
        printer.uri = uris.get(printer.queue.as_str()).map(|uri| uri.to_string()).unwrap_or_default();
    }
    (printers, default)
}

/// Cola del trabajo más reciente de `user` entre las que siguen existiendo.
fn last_used(jobs: &str, user: &str, printers: &[Printer]) -> Option<String> {
    jobs.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (queue, id) = words.next()?.rsplit_once('-')?;
            let id: u64 = id.parse().ok()?;
            (words.next()? == user && printers.iter().any(|p| p.queue == queue)).then_some((id, queue))
        })
        .max()
        .map(|(_, queue)| queue.to_string())
}

/// `scanimage -L`.
fn parse_scanimage(raw: &str) -> Vec<Scanner> {
    raw.lines()
        .filter_map(|line| {
            let (id, name) = line.trim().strip_prefix("device `")?.split_once("' is a ")?;
            Some(Scanner { id: id.to_string(), name: if name.is_empty() { id } else { name }.to_string() })
        })
        .collect()
}

/// Impresoras conectadas por USB o que se anuncian en la red. Tarda unos segundos.
pub(crate) fn devices() -> Vec<Device> {
    // Sin una sesión aparte pediría la contraseña en la terminal desde la que se abrió Ajustes.
    let out = tool("setsid").args(["-w", "lpinfo", "-l", "-v"]).output();
    match out {
        Ok(Output { status, stdout, .. }) if status.success() => parse_devices(&String::from_utf8_lossy(&stdout)),
        // A quien no administra el equipo CUPS no le enseña los dispositivos; esto encuentra las de red.
        _ => parse_driverless(&stdout_of(&mut tool("driverless"))),
    }
}

/// `lpinfo -l -v`. Los protocolos sin dirección (`uri = ipp`) no son impresoras.
fn parse_devices(raw: &str) -> Vec<Device> {
    let mut found = Vec::new();
    for block in raw.split("Device: ").skip(1) {
        let field = |name: &str| {
            let value = block.lines().find_map(|l| l.trim().strip_prefix(name)?.trim_start().strip_prefix('='));
            value.map(str::trim).unwrap_or_default().to_string()
        };
        let (uri, class) = (field("uri"), field("class"));
        if uri.contains(":/") && class != "file" && is_safe_arg(&uri) {
            let model = field("make-and-model");
            let model = if model == "Unknown" { String::new() } else { model };
            found.push(device(uri, &class, &field("info"), model, field("location")));
        }
    }
    unique(found)
}

/// `driverless`: una dirección por línea.
fn parse_driverless(raw: &str) -> Vec<Device> {
    let uris = raw.lines().map(str::trim).filter(|l| l.contains("://") && is_safe_arg(l));
    unique(uris.map(|uri| device(uri.to_string(), "network", "", String::new(), String::new())).collect())
}

fn device(uri: String, class: &str, info: &str, model: String, location: String) -> Device {
    let instance = service_instance(&uri);
    let kind = match (&instance, class) {
        (Some(_), _) => DeviceKind::Bonjour,
        (None, "direct") => DeviceKind::Usb,
        _ => DeviceKind::Network,
    };
    let info = info.trim_end_matches(" (driverless)");
    let name = instance.or_else(|| [info, model.as_str()].into_iter().find(|s| !s.is_empty()).map(str::to_string));
    let name = name.unwrap_or_else(|| host_of(&uri).to_string());
    Device { kind, uri, name, model, location }
}

/// `ipps://Mi%20impresora._ipps._tcp.local/` → `Mi impresora`.
fn service_instance(uri: &str) -> Option<String> {
    let host = host_of(uri);
    let end = host.find("._ipp").or_else(|| host.find("._printer._tcp")).or_else(|| host.find("._pdl-datastream._tcp"))?;
    Some(percent_decode(&host[..end]))
}

/// Lo que hay entre `://` y la siguiente barra.
fn host_of(uri: &str) -> &str {
    uri.split_once("://").map_or(uri, |(_, rest)| rest.split(['/', '?']).next().unwrap_or(rest))
}

/// La misma impresora se anuncia por varios protocolos: se queda el cifrado y, si no, el que no necesita
/// controlador.
fn unique(mut found: Vec<Device>) -> Vec<Device> {
    let rank = |d: &Device| if d.uri.contains("ipps") { 0 } else if is_ipp(&d.uri) { 1 } else { 2 };
    found.sort_by_key(rank);
    let mut out: Vec<Device> = Vec::new();
    for device in found {
        match out.iter_mut().find(|d| d.uri == device.uri || (d.kind == DeviceKind::Bonjour && d.kind == device.kind && d.name == device.name)) {
            Some(known) => {
                for (mine, other) in [(&mut known.model, device.model), (&mut known.location, device.location)] {
                    if mine.is_empty() {
                        *mine = other;
                    }
                }
            }
            None => out.push(device),
        }
    }
    out
}

/// Habla IPP: puede imprimir sin controlador.
pub(crate) fn is_ipp(uri: &str) -> bool {
    uri.starts_with("ipp://") || uri.starts_with("ipps://") || (uri.starts_with("dnssd://") && uri.contains("._ipp"))
}

/// La misma dirección sin cifrar, para las impresoras cuyo cifrado no funciona.
pub(crate) fn without_encryption(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("ipps://")?;
    Some(format!("ipp://{}", rest.replacen("._ipps._tcp", "._ipp._tcp", 1)))
}

/// La impresora está ahí, pero la conexión cifrada no llega a hacerse.
pub(crate) fn is_encryption_failure(error: &str) -> bool {
    let away = ["name resolution", "not known", "Host is down", "No route", "timed out", "unreachable"];
    error.contains("Unable to connect") && !away.iter().any(|reason| error.contains(reason))
}

fn percent_decode(text: &str) -> String {
    glib::Uri::unescape_string(text, None::<&str>).map_or_else(|| text.to_string(), |s| s.to_string())
}

// ---- Controladores -----------------------------------------------------------------------

pub(crate) fn drivers() -> Vec<Driver> {
    parse_drivers(&stdout_of(tool("lpinfo").arg("-m")))
}

/// `lpinfo -m`, sin las entradas que no son un controlador.
fn parse_drivers(raw: &str) -> Vec<Driver> {
    raw.lines()
        .filter_map(|line| line.trim().split_once(' '))
        .filter(|(id, _)| *id != DRIVERLESS && *id != "raw" && !id.starts_with("driverless") && is_safe_arg(id))
        .map(|(id, name)| Driver { id: id.to_string(), name: name.trim().to_string() })
        .collect()
}

/// El controlador hecho para `model`, si hay uno: su nombre empieza por el del modelo.
pub(crate) fn best_driver<'a>(model: &str, drivers: &'a [Driver]) -> Option<&'a Driver> {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
    };
    let model = words(model);
    // Con una sola palabra solo se sabe el fabricante.
    if model.len() < 2 {
        return None;
    }
    // Tras la coma va la versión; antes, lo que sobre del modelo es otra variante.
    let extra = |d: &Driver| words(d.name.split(',').next().unwrap_or_default()).len();
    drivers.iter().filter(|d| words(&d.name).starts_with(&model)).min_by_key(|d| (extra(d), d.name.len()))
}

// ---- Dirección escrita a mano ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Protocol {
    AirPrint,
    Ipp,
    Lpd,
    Socket,
}

impl Protocol {
    pub(crate) const ALL: [Self; 4] = [Self::AirPrint, Self::Ipp, Self::Lpd, Self::Socket];
}

fn is_host(host: &str) -> bool {
    let plain = !host.is_empty() && host.len() <= 253 && !host.starts_with(['-', '.']) && host.chars().all(|c| c.is_alphanumeric() || "-._".contains(c));
    // Solo cifras y puntos: tiene que ser una dirección completa.
    let complete = !host.chars().all(|c| c.is_ascii_digit() || c == '.') || host.parse::<std::net::Ipv4Addr>().is_ok();
    plain && complete
}

/// Separa `equipo`, `equipo:puerto` o `[ipv6]:puerto`, comprobando las dos partes.
fn split_address(address: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = address.strip_prefix('[') {
        let (host, port) = rest.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if port.is_empty() { None } else { Some(port.strip_prefix(':')?.parse().ok()?) };
        return Some((format!("[{host}]"), port));
    }
    if address.parse::<std::net::Ipv6Addr>().is_ok() {
        return Some((format!("[{address}]"), None));
    }
    let (host, port) = match address.split_once(':') {
        Some((host, port)) => (host, Some(port.parse().ok()?)),
        None => (address, None),
    };
    is_host(host).then(|| (host.to_string(), port))
}

/// Dirección de CUPS para lo escrito en la pestaña IP; `None` si no vale. Una dirección completa
/// (`ipps://…`) se deja como está.
pub(crate) fn ip_uri(address: &str, protocol: Protocol, queue: &str) -> Option<String> {
    let address = address.trim();
    if let Some((scheme, rest)) = address.split_once("://") {
        let known = ["ipp", "ipps", "lpd", "socket", "http", "https"].contains(&scheme);
        let host = rest.split('/').next().unwrap_or_default();
        return (known && !address.contains(char::is_whitespace) && split_address(host).is_some()).then(|| address.to_string());
    }
    let (host, port) = split_address(address)?;
    let at = |default: Option<u16>| port.or(default).map_or_else(|| host.clone(), |port| format!("{host}:{port}"));
    let queue = queue.trim().trim_matches('/');
    let path = glib::Uri::escape_string(queue, Some("/"), false);
    Some(match protocol {
        Protocol::AirPrint => format!("ipp://{}/ipp/print", at(None)),
        Protocol::Ipp if queue.is_empty() => format!("ipp://{}/ipp/print", at(None)),
        Protocol::Ipp => format!("ipp://{}/{path}", at(None)),
        Protocol::Lpd => format!("lpd://{}/{path}", at(None)),
        Protocol::Socket => format!("socket://{}", at(Some(9100))),
    })
}

/// Hay algo escuchando en la dirección de `uri`.
pub(crate) fn responds(uri: &str) -> bool {
    let port = match uri.split_once("://").map_or("", |(scheme, _)| scheme) {
        "lpd" => 515,
        "socket" => 9100,
        "http" => 80,
        "https" => 443,
        _ => 631,
    };
    let Some((host, given)) = split_address(host_of(uri)) else { return false };
    let host = host.trim_matches(['[', ']']);
    let Ok(found) = (host, given.unwrap_or(port)).to_socket_addrs() else { return false };
    found.take(3).any(|at| TcpStream::connect_timeout(&at, Duration::from_secs(2)).is_ok())
}

// ---- Agregar, quitar y preferencias ------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct NewPrinter {
    pub name: String,
    pub location: String,
    pub uri: String,
    /// Controlador: [`DRIVERLESS`] o el `id` de un [`Driver`].
    pub driver: String,
    /// Pide usuario y contraseña al imprimir: la contraseña no se guarda con la impresora.
    pub asks_password: bool,
    /// Clave de [`PAPER_SIZES`].
    pub paper: String,
}

/// Nombre de cola para `name` que no usa ninguna otra. CUPS no admite espacios ni `/`, `#` o comillas, y
/// dar de alta un nombre repetido cambiaría la impresora que ya lo tiene.
fn free_queue(name: &str, taken: &[String]) -> String {
    let plain = |c: char| match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => c,
    };
    let mut base = String::new();
    for c in name.trim().chars().map(plain) {
        if c.is_ascii_alphanumeric() || c == '-' {
            base.push(c);
        } else if !base.ends_with('_') {
            base.push('_');
        }
    }
    let base: String = base.trim_matches(['_', '-']).chars().take(100).collect();
    let base = if base.is_empty() { "Impresora".to_string() } else { base };
    let free = |queue: &String| !taken.iter().any(|t| t.eq_ignore_ascii_case(queue));
    std::iter::once(base.clone()).chain((2..).map(|n| format!("{base}_{n}"))).find(free).unwrap_or(base)
}

pub(crate) fn add(new: &NewPrinter) -> Outcome {
    let printers = parse_lpstat(&stdout_of(tool("lpstat").args(["-l", "-p"]))).0;
    let queue = free_queue(&new.name, &printers.into_iter().map(|p| p.queue).collect::<Vec<_>>());
    let clean = |text: &str| text.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string();
    let (name, location) = (clean(&new.name), clean(&new.location));
    if !is_safe_arg(&new.uri) || !is_safe_arg(&new.driver) {
        return Err(Failure::Message(t("settings_printers.add_error").to_string()));
    }
    // El valor de -D y de -L puede empezar por un guion: lpadmin lo toma tal cual.
    let mut args = vec!["-p", &queue, "-E", "-v", &new.uri, "-m", &new.driver, "-D", &name, "-L", &location];
    if new.asks_password {
        args.extend(["-o", "auth-info-required=username,password"]);
    }
    admin("lpadmin", &args)?;
    set_paper(&new.paper, &[queue]);
    Ok(())
}

pub(crate) fn remove(queue: &str) -> Outcome {
    admin("lpadmin", &["-x", queue])
}

pub(crate) fn set_paused(queue: &str, paused: bool) -> Outcome {
    // Estas dos no entienden `--`: el nombre tiene que venir ya comprobado.
    if !is_safe_arg(queue) {
        return Err(Failure::Message(queue.to_string()));
    }
    admin(if paused { "cupsdisable" } else { "cupsenable" }, &[queue])
}

/// Deja predeterminada `queue` para esta cuenta.
pub(crate) fn set_default(queue: &str) {
    if is_safe_arg(queue) {
        let _ = tool("lpoptions").args(["-d", queue]).stdout(Stdio::null()).status();
    }
}

/// Con «Última impresora utilizada», la predeterminada va detrás de la última que se usó.
pub(crate) fn follow_last_used(preference: &str, snap: &mut Snapshot) {
    if let (LAST_USED_PRINTER, Some(last)) = (preference, &snap.last_used) {
        if snap.default.as_ref() != Some(last) {
            set_default(last);
            snap.default = Some(last.clone());
        }
    }
}

/// Los tamaños que admite una impresora, de la línea `PageSize/…` de `lpoptions -l`.
fn supports_paper(options: &str, key: &str) -> bool {
    let Some(sizes) = options.lines().find_map(|l| l.strip_prefix("PageSize/")?.split_once(':')) else { return false };
    sizes.1.split_whitespace().any(|size| size.trim_start_matches('*').split('.').next().is_some_and(|s| s.eq_ignore_ascii_case(key)))
}

/// Papel predeterminado de cada cola. Las que no lo admiten se quedan con el suyo.
pub(crate) fn set_paper(key: &str, queues: &[String]) {
    let Some((key, media)) = PAPER_SIZES.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) else { return };
    for queue in queues.iter().filter(|q| is_safe_arg(q)) {
        let options = stdout_of(tool("lpoptions").args(["-p", queue, "-l"]));
        let change = if supports_paper(&options, key) { ["-o".to_string(), format!("media={media}")] } else { ["-r".to_string(), "media".to_string()] };
        let _ = tool("lpoptions").args(["-p", queue]).args(change).stdout(Stdio::null()).status();
    }
}

/// Instala lo que falte de CUPS y SANE y pone en marcha la impresión.
pub(crate) fn install() -> Outcome {
    run_script(&["printing", "on"], "")
}

// ---- Cola de trabajos --------------------------------------------------------------------

/// Trabajos que esperan, como los cuenta `lpq`; vacío si no hay ninguno.
pub(crate) fn jobs(queue: &str) -> String {
    if !is_safe_arg(queue) {
        return String::new();
    }
    let text = stdout_of(tool("lpq").args(["-P", queue]));
    queue_lines(&text)
}

/// De «active  ana  12  Informe final  1024 bytes» a «Informe final · ana», un trabajo por línea.
fn queue_lines(lpq: &str) -> String {
    let jobs: Vec<String> = lpq
        .lines()
        .skip_while(|line| !line.starts_with("Rank"))
        .skip(1)
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let title = words.get(3..words.len().checked_sub(2)?)?.join(" ");
            Some(if title.is_empty() { words[1].to_string() } else { format!("{title} · {}", words[1]) })
        })
        .collect();
    jobs.join("\n")
}

pub(crate) fn cancel_jobs(queue: &str) -> bool {
    is_safe_arg(queue) && tool("cancel").args(["-a", queue]).status().is_ok_and(|s| s.success())
}

/// Imprime la página de prueba de CUPS o, si no está, unas líneas de texto.
pub(crate) fn print_test_page(queue: &str) -> bool {
    const PAGE: &str = "/usr/share/cups/data/testprint";
    if !is_safe_arg(queue) {
        return false;
    }
    if std::path::Path::new(PAGE).exists() {
        return tool("lp").args(["-d", queue, "--", PAGE]).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
    }
    let Ok(mut child) = tool("lp").args(["-d", queue]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(t("settings_printers.test_page_content").as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

// ---- Windows -----------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Share {
    pub name: String,
    pub comment: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SharesError {
    /// El equipo pide usuario y contraseña, o los que se dieron no valen.
    NeedsPassword,
    Unreachable,
    Message(String),
}

pub(crate) fn has_windows_client() -> bool {
    installed("smbclient")
}

pub(crate) fn install_windows_client() -> Outcome {
    run_script(&["printing", "windows"], "")
}

/// Un nombre de equipo que se puede poner en `//equipo`.
pub(crate) fn is_computer(name: &str) -> bool {
    is_host(name)
}

/// Impresoras que comparte `computer`. La contraseña va por la entrada de `smbclient`: en los argumentos la
/// vería cualquiera del equipo.
pub(crate) fn windows_printers(computer: &str, login: Option<(&str, &str)>) -> Result<Vec<Share>, SharesError> {
    if !is_computer(computer) {
        return Err(SharesError::Unreachable);
    }
    let mut command = tool("smbclient");
    command.args(["-g", "-t", "8", "-L", &format!("//{computer}")]);
    let mut stdin = String::new();
    match login {
        Some((user, password)) if !user.contains(['\n', '\r']) && !password.contains(['\n', '\r']) => {
            command.args(["-A", "/dev/stdin"]);
            stdin = format!("username = {user}\npassword = {password}\n");
        }
        Some(_) => return Err(SharesError::NeedsPassword),
        None => {
            command.arg("-N");
        }
    }
    let fail = |e: std::io::Error| SharesError::Message(format!("smbclient: {e}"));
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(fail)?;
    if let Some(mut pipe) = child.stdin.take() {
        let _ = pipe.write_all(stdin.as_bytes());
    }
    let out = child.wait_with_output().map_err(fail)?;
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    if out.status.success() { Ok(parse_shares(&text)) } else { Err(shares_error(&text)) }
}

/// `smbclient -g -L`: `Printer|HP|Láser de la oficina`.
fn parse_shares(raw: &str) -> Vec<Share> {
    raw.lines()
        .filter_map(|line| line.strip_prefix("Printer|"))
        .map(|rest| rest.split_once('|').unwrap_or((rest, "")))
        .map(|(name, comment)| Share { name: name.to_string(), comment: comment.trim().to_string() })
        .collect()
}

fn shares_error(text: &str) -> SharesError {
    let has = |codes: &[&str]| codes.iter().any(|code| text.contains(code));
    if has(&["ACCESS_DENIED", "LOGON_FAILURE", "ACCOUNT_RESTRICTION", "WRONG_PASSWORD", "NO_SUCH_USER"]) {
        SharesError::NeedsPassword
    } else if has(&["UNREACHABLE", "TIMEOUT", "CONNECTION_REFUSED", "NOT_FOUND", "BAD_NETWORK_NAME", "UNSUCCESSFUL"]) {
        SharesError::Unreachable
    } else {
        SharesError::Message(error_line(text))
    }
}

pub(crate) fn windows_uri(computer: &str, share: &str) -> String {
    format!("smb://{computer}/{}", glib::Uri::escape_string(share, None, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LPSTAT: &str = "\
printer Oficina is idle.  enabled since Mon Dec 28 10:56:12 2026
\tForm mounted:
\tDescription: Impresora del señor Núñez
\tAlerts: none
\tLocation: Despacho
\tConnection: direct
printer Canon_Pixma disabled since Mon Dec 28 10:56:12 2026 -
\tPaused
\tLocation:
printer Otra now printing Otra-1.  enabled since Mon Dec 28 10:58:06 2026
\tDescription: Otra
system default destination: Oficina
device for Oficina: ipp://prueba.local:8631/ipp/print
device for Canon_Pixma: usb://Canon/PIXMA?serial=1234
";

    #[test]
    fn lpstat_gives_names_places_and_states() {
        let (printers, default) = parse_lpstat(LPSTAT);
        assert_eq!(default.as_deref(), Some("Oficina"));
        let seen: Vec<_> = printers.iter().map(|p| (p.name.as_str(), p.location.as_str(), p.state)).collect();
        assert_eq!(seen, [("Impresora del señor Núñez", "Despacho", State::Idle), ("Canon Pixma", "", State::Paused), ("Otra", "", State::Printing)]);
        assert_eq!(printers[0].uri, "ipp://prueba.local:8631/ipp/print");
        assert_eq!(parse_lpstat("no system default destination\n"), (vec![], None));
    }

    #[test]
    fn the_last_used_printer_is_the_one_of_the_newest_own_job() {
        let printers = parse_lpstat(LPSTAT).0;
        let lpq = "Oficina is ready and printing\nRank    Owner   Job     File(s)                         Total Size\nactive  ana     12      Informe final                   1024 bytes\n1st     luis    13      a.pdf                           9 bytes\n";
        assert_eq!(queue_lines(lpq), "Informe final · ana\na.pdf · luis");
        assert_eq!(queue_lines("Oficina is ready\nno entries\n"), "");
        let jobs = "Oficina-9    ana   1024   Mon\nOtra-10   ana  1024 Mon\nBorrada-12 ana 1 Mon\nOficina-13 luis 1 Mon\n";
        assert_eq!(last_used(jobs, "ana", &printers).as_deref(), Some("Otra"));
        assert_eq!(last_used("", "ana", &printers), None);
    }

    #[test]
    fn devices_are_listed_once_and_without_bare_protocols() {
        let raw = "\
Device: uri = socket
        class = network
        info = AppSocket/HP JetDirect
        make-and-model = Unknown
        device-id =
        location =
Device: uri = cups-brf:/
        class = file
        info = CUPS-BRF
        make-and-model = Virtual Braille BRF Printer
Device: uri = dnssd://Oficina%20grande._ipp._tcp.local/?uuid=1
        class = network
        info = Malus LaserJet 9
        make-and-model = Malus LaserJet 9
        location = Despacho
Device: uri = ipps://Oficina%20grande._ipps._tcp.local/
        class = network
        info = Malus LaserJet 9 (driverless)
        make-and-model = Malus LaserJet 9
        location =
Device: uri = usb://HP/LaserJet%20Pro?serial=XYZ
        class = direct
        info = HP LaserJet Pro
        make-and-model = HP LaserJet Pro
        location =
";
        let found = parse_devices(raw);
        let seen: Vec<_> = found.iter().map(|d| (d.kind, d.name.as_str(), d.location.as_str())).collect();
        assert_eq!(seen, [(DeviceKind::Bonjour, "Oficina grande", "Despacho"), (DeviceKind::Usb, "HP LaserJet Pro", "")]);
        assert!(found[0].uri.starts_with("ipps://") && is_ipp(&found[0].uri) && !is_ipp(&found[1].uri));
        assert_eq!(without_encryption(&found[0].uri).as_deref(), Some("ipp://Oficina%20grande._ipp._tcp.local/"));
        assert_eq!(without_encryption("ipp://a/ipp/print"), None);
        assert!(is_encryption_failure("Unable to connect to prueba.local:8631: Error in the pull function."));
        assert!(!is_encryption_failure("Unable to connect to prueba.local:8631: Temporary failure in name resolution"));
        assert_eq!(parse_driverless("ipps://Oficina._ipps._tcp.local/\n")[0].name, "Oficina");
    }

    #[test]
    fn the_driver_of_a_model_is_recognised() {
        let raw = "\
drv:///sample.drv/generic.ppd Generic PostScript Printer
driverless:ipps://x/ Malus LaserJet 9, driverless
everywhere IPP Everywhere
raw Raw Queue
lsb/usr/hp-laserjet_pro-ps.ppd HP LaserJet Pro Postscript
lsb/usr/hp-laserjet_pro.ppd HP LaserJet Pro, hpcups 3.23
";
        let drivers = parse_drivers(raw);
        assert_eq!(drivers.len(), 3);
        assert_eq!(best_driver("HP LaserJet-Pro", &drivers).unwrap().id, "lsb/usr/hp-laserjet_pro.ppd");
        assert_eq!(best_driver("HP", &drivers), None);
        assert_eq!(best_driver("Canon Pixma", &drivers), None);
    }

    #[test]
    fn typed_addresses_become_cups_addresses() {
        use Protocol::*;
        let uri = |address, protocol, queue| ip_uri(address, protocol, queue);
        assert_eq!(uri(" 192.168.1.50 ", AirPrint, "x").as_deref(), Some("ipp://192.168.1.50/ipp/print"));
        assert_eq!(uri("hp.local:8631", Ipp, "").as_deref(), Some("ipp://hp.local:8631/ipp/print"));
        assert_eq!(uri("hp.local", Ipp, "/printers/Mi cola").as_deref(), Some("ipp://hp.local/printers/Mi%20cola"));
        assert_eq!(uri("hp", Lpd, "lp").as_deref(), Some("lpd://hp/lp"));
        assert_eq!(uri("hp", Socket, "lp").as_deref(), Some("socket://hp:9100"));
        assert_eq!(uri("fe80::1", Socket, "").as_deref(), Some("socket://[fe80::1]:9100"));
        assert_eq!(uri("ipps://hp/ipp/print", Lpd, "").as_deref(), Some("ipps://hp/ipp/print"));
        for bad in ["", "-x", "192.168.1", "a b", "hp:puerto", "file:///etc/passwd", "ipp://"] {
            assert_eq!(uri(bad, Ipp, ""), None, "{bad}");
        }
    }

    #[test]
    fn a_new_printer_never_takes_the_name_of_another() {
        let taken = ["HP_LaserJet".to_string(), "hp_laserjet_2".to_string()];
        assert_eq!(free_queue("HP LaserJet", &taken), "HP_LaserJet_3");
        assert_eq!(free_queue("Impresora del señor Núñez", &[]), "Impresora_del_senor_Nunez");
        assert_eq!(free_queue("--x", &[]), "x");
        assert_eq!(free_queue("///", &[]), "Impresora");
    }

    #[test]
    fn paper_is_only_set_where_it_fits() {
        let options = "PageSize/Media Size: 4x6.Borderless A4 A6.Borderless Env10 *Letter\nInputSlot/Media Source: Auto A3\n";
        assert!(supports_paper(options, "A4") && supports_paper(options, "Letter") && supports_paper(options, "A6"));
        assert!(!supports_paper(options, "A3") && !supports_paper("", "A4"));
    }

    #[test]
    fn windows_answers_are_understood() {
        let raw = "Printer|HP|Láser de la oficina\nDisk|docs|\nIPC|IPC$|IPC Service\nPrinter|Mi impresora|\n";
        let shares = parse_shares(raw);
        assert_eq!(shares.len(), 2);
        assert_eq!(shares[0], Share { name: "HP".into(), comment: "Láser de la oficina".into() });
        assert_eq!(windows_uri("pc", &shares[1].name), "smb://pc/Mi%20impresora");
        assert_eq!(shares_error("tree connect failed: NT_STATUS_ACCESS_DENIED"), SharesError::NeedsPassword);
        assert_eq!(shares_error("do_connect: failed (Error NT_STATUS_HOST_UNREACHABLE)"), SharesError::Unreachable);
        assert!(is_computer("PC-DE-ANA") && !is_computer("-L") && !is_computer("a/b"));
    }

    #[test]
    fn errors_say_what_happened_and_when_to_ask_for_the_password() {
        let raw = "lpadmin: Printer drivers are deprecated and will stop working in a future version of CUPS.\nlpadmin: Bad device-uri scheme \"smb\".\n";
        assert_eq!(error_line(raw), "Bad device-uri scheme \"smb\".");
        assert!(is_refused("lpadmin: Unauthorized") && is_refused("cupsdisable: Operation failed: cups-authentication-canceled"));
        assert!(!is_refused("lpadmin: Unable to connect to hp:631: Host is down"));
        assert_eq!(parse_scanimage("device `escl:http://a:80' is a HP LaserJet flatbed scanner\n")[0].name, "HP LaserJet flatbed scanner");
    }
}

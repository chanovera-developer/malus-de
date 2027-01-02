//! Aviso de cortafuegos: con el puerto de LocalSend cerrado, los demás equipos nos ven pero no
//! pueden enviarnos nada, y aquí no llega ni el intento. Al activar la recepción se comprueba el
//! puerto (sin contraseña) y, si está cerrado, se ofrece abrirlo con `pkexec`.

use crate::airdrop::{ask_airdrop, notify_airdrop, AirDropMode};
use crate::localsend::{LocalSendEngine, LOCALSEND_DEFAULT_PORT};
use malus_de_common::i18n::{t, tf};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};
use zbus::blocking::{fdo::DBusProxy, Connection};
use zbus::zvariant::{OwnedValue, Value};

/// El mismo script que usa el instalador; acepta la zona de firewalld como argumento.
const OPEN_PORT_SCRIPT: &str = include_str!("../../../scripts/malus-de-link-firewall.sh");
/// Lo deja el script al abrir el puerto en ufw, cuyas reglas solo puede leer root.
const UFW_MARKER: &str = "/var/lib/malus-de/link-ufw-allowed";
/// También del script: las zonas de firewalld con el puerto abierto, una por línea. Con la política
/// «server» de firewalld, leer las reglas pide la contraseña.
const FIREWALLD_MARKER: &str = "/var/lib/malus-de/link-firewalld-zones";
const PROMPT_TIMEOUT: Duration = Duration::from_secs(60);
const FIREWALLD: &str = "org.fedoraproject.FirewallD1";
/// La acción de polkit de las consultas de `zone_blocks`.
const READ_RULES_ACTION: &str = "org.fedoraproject.FirewallD1.config.info";
/// `pkexec` sale con 126 si el usuario cierra el diálogo de la contraseña.
const PKEXEC_DISMISSED: i32 = 126;

/// Hay un aviso en pantalla: cambiar de modo entre tanto no abre otro.
static PROMPT_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq)]
enum Blocked {
    /// firewalld, con la zona de la red en uso.
    Firewalld(String),
    Ufw,
}

/// Comprueba el puerto en segundo plano y, si está cerrado, avisa con «Permitir». Llamar al
/// activar la recepción.
pub fn check_when_receiving(localsend: Arc<LocalSendEngine>) {
    // El script solo abre el puerto estándar.
    if localsend.port() != LOCALSEND_DEFAULT_PORT {
        return;
    }
    std::thread::spawn(move || {
        let Some(blocked) = blocked() else {
            return;
        };
        if localsend.mode() == AirDropMode::Off {
            return;
        }
        warn!("🧱 [LocalSend] El cortafuegos cierra el puerto {LOCALSEND_DEFAULT_PORT}: {blocked:?}");
        // Queda en el menú de PollenDrop aunque se cierre la notificación.
        localsend.set_last_error(Some(t("link.firewall_status").to_string()));
        if PROMPT_ACTIVE.swap(true, Ordering::SeqCst) {
            return;
        }
        offer_to_open(&localsend, &blocked);
        PROMPT_ACTIVE.store(false, Ordering::SeqCst);
    });
}

fn offer_to_open(localsend: &LocalSendEngine, blocked: &Blocked) {
    let port = LOCALSEND_DEFAULT_PORT.to_string();
    let body = match blocked {
        Blocked::Firewalld(zone) => {
            tf("link.firewall_ask_body_zone", &[("port", &port), ("zone", zone)])
        }
        Blocked::Ufw => tf("link.firewall_ask_body", &[("port", &port)]),
    };
    let allowed = ask_airdrop(
        t("link.firewall_ask_title"),
        &body,
        t("link.firewall_allow"),
        t("link.firewall_not_now"),
        PROMPT_TIMEOUT,
    );
    if !allowed {
        return;
    }
    match open_port(blocked) {
        Ok(true) => {
            info!("🧱 [LocalSend] Puerto {LOCALSEND_DEFAULT_PORT} abierto en el cortafuegos");
            localsend.set_last_error(None);
            notify_airdrop(t("link.firewall_opened_title"), t("link.firewall_opened_body"));
        }
        // Contraseña cancelada: el usuario ya lo sabe.
        Ok(false) => {}
        Err(err) => {
            warn!("🧱 [LocalSend] No se pudo abrir el puerto: {err}");
            notify_airdrop(t("link.firewall_error_title"), &err);
        }
    }
}

/// Abre el puerto como administrador. `Ok(false)` si se cancela la contraseña.
fn open_port(blocked: &Blocked) -> Result<bool, String> {
    let mut cmd = Command::new("pkexec");
    cmd.args(["sh", "-c", OPEN_PORT_SCRIPT, "malus-de-link-firewall"]);
    if let Blocked::Firewalld(zone) = blocked {
        cmd.arg(zone);
    }
    let out = cmd.output().map_err(|e| format!("pkexec: {e}"))?;
    if out.status.code() == Some(PKEXEC_DISMISSED) {
        return Ok(false);
    }
    if out.status.success() && self::blocked().is_none() {
        return Ok(true);
    }
    let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if detail.is_empty() { t("link.firewall_error_body").to_string() } else { detail })
}

/// El cortafuegos que cierra el puerto. Ante la duda (no contesta, no se puede leer), `None`: es
/// mejor callar que avisar en falso.
fn blocked() -> Option<Blocked> {
    match firewalld_blocked() {
        Ok(Some(answer)) => return answer.map(Blocked::Firewalld),
        Ok(None) => {}
        Err(err) => {
            warn!("🧱 [LocalSend] No se pudo consultar firewalld: {err}");
            return None;
        }
    }
    let conf = std::fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
    let defaults = std::fs::read_to_string("/etc/default/ufw").unwrap_or_default();
    ufw_blocks(&conf, &defaults, Path::new(UFW_MARKER).exists()).then_some(Blocked::Ufw)
}

/// `None` si firewalld no está en marcha; si lo está, la zona que cierra el puerto, si lo cierra.
/// La zona se puede preguntar siempre (`FirewallD1.info`). Sus reglas, solo si polkit las deja leer
/// sin contraseña: activar la recepción nunca la pide. Si no, decide la marca del script.
fn firewalld_blocked() -> zbus::Result<Option<Option<String>>> {
    let conn = malus_de_common::dbus::system_blocking()?;
    if !DBusProxy::new(&conn)?.name_has_owner(FIREWALLD.try_into()?)? {
        return Ok(None);
    }
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let is_physical = |iface: &str| Path::new("/sys/class/net").join(iface).join("device").exists();
    let mut zone = String::new();
    if let Some(iface) = lan_interface(&routes, is_physical) {
        zone = call(&conn, "org.fedoraproject.FirewallD1.zone", "getZoneOfInterface", &(iface,))?;
    }
    if zone.is_empty() {
        zone = call(&conn, FIREWALLD, "getDefaultZone", &())?;
    }
    let blocks = if can_read_rules(&conn) {
        zone_blocks(&conn, &zone)?
    } else {
        !marked_open(&std::fs::read_to_string(FIREWALLD_MARKER).unwrap_or_default(), &zone)
    };
    Ok(Some(blocks.then_some(zone)))
}

fn marked_open(marker: &str, zone: &str) -> bool {
    marker.lines().any(|line| line.trim() == zone)
}

/// Pregunta a polkit por este proceso, sin permitirle abrir el diálogo de la contraseña.
fn can_read_rules(conn: &Connection) -> bool {
    let Some(name) = conn.unique_name() else {
        return false;
    };
    let subject = ("system-bus-name", HashMap::from([("name", Value::from(name.as_str()))]));
    let no_interaction = 0u32;
    let body = (subject, READ_RULES_ACTION, HashMap::<&str, &str>::new(), no_interaction, "");
    conn.call_method(
        Some("org.freedesktop.PolicyKit1"),
        "/org/freedesktop/PolicyKit1/Authority",
        Some("org.freedesktop.PolicyKit1.Authority"),
        "CheckAuthorization",
        &body,
    )
    .and_then(|reply| reply.body().deserialize::<(bool, bool, HashMap<String, String>)>())
    .is_ok_and(|(authorized, _, _)| authorized)
}

fn zone_blocks(conn: &Connection, zone: &str) -> zbus::Result<bool> {
    let settings: HashMap<String, OwnedValue> =
        call(conn, "org.fedoraproject.FirewallD1.zone", "getZoneSettings2", &(zone,))?;
    if zone_allows(&settings) {
        return Ok(false);
    }
    for service in field::<Vec<String>>(&settings, "services") {
        let service: HashMap<String, OwnedValue> =
            call(conn, FIREWALLD, "getServiceSettings2", &(&service,))?;
        if ports_include(&field::<Vec<(String, String)>>(&service, "ports")) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn call<B, R>(conn: &Connection, iface: &str, method: &str, body: &B) -> zbus::Result<R>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
    R: serde::de::DeserializeOwned + zbus::zvariant::Type,
{
    conn.call_method(Some(FIREWALLD), "/org/fedoraproject/FirewallD1", Some(iface), method, body)?
        .body()
        .deserialize()
}

/// Un campo de los ajustes de firewalld, que omite los vacíos.
fn field<T: TryFrom<OwnedValue> + Default>(settings: &HashMap<String, OwnedValue>, key: &str) -> T {
    settings
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| T::try_from(v).ok())
        .unwrap_or_default()
}

/// La zona deja entrar el puerto por sí misma: lo acepta todo, lo tiene abierto o lo nombra una
/// regla avanzada (en ese caso ya es decisión del administrador).
fn zone_allows(settings: &HashMap<String, OwnedValue>) -> bool {
    field::<String>(settings, "target") == "ACCEPT"
        || ports_include(&field::<Vec<(String, String)>>(settings, "ports"))
        || field::<Vec<String>>(settings, "rules_str")
            .iter()
            .any(|rule| rule.contains(&LOCALSEND_DEFAULT_PORT.to_string()))
}

/// Solo TCP: es por donde llegan los archivos. Sin UDP los equipos se encuentran igualmente.
fn ports_include(ports: &[(String, String)]) -> bool {
    ports.iter().filter(|(_, proto)| proto == "tcp").any(|(range, _)| {
        let (from, to) = range.split_once('-').unwrap_or((range, range));
        matches!(
            (from.trim().parse::<u16>(), to.trim().parse::<u16>()),
            (Ok(from), Ok(to)) if (from..=to).contains(&LOCALSEND_DEFAULT_PORT)
        )
    })
}

/// Interfaz de la red local según `/proc/net/route`: física (no una VPN ni un puente), mejor la
/// de la ruta predeterminada y de menor métrica.
fn lan_interface(routes: &str, is_physical: impl Fn(&str) -> bool) -> Option<String> {
    routes
        .lines()
        .skip(1)
        .filter_map(|line| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            let (iface, dest) = (*cols.first()?, *cols.get(1)?);
            let metric: u32 = cols.get(6)?.parse().ok()?;
            is_physical(iface).then_some((dest != "00000000", metric, iface))
        })
        .min()
        .map(|(_, _, iface)| iface.to_string())
}

/// ufw activo, que rechaza lo entrante y sin constancia de que abriéramos el puerto.
fn ufw_blocks(conf: &str, defaults: &str, marker: bool) -> bool {
    let value = |text: &str, key: &str| {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
            .next_back()
            .map(|v| v.trim().trim_matches(['"', '\'']).to_ascii_lowercase())
    };
    !marker
        && value(conf, "ENABLED").as_deref() == Some("yes")
        && value(defaults, "DEFAULT_INPUT_POLICY").as_deref() != Some("accept")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owned<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        v.into().try_to_owned().unwrap()
    }

    fn port(range: &str, proto: &str) -> (String, String) {
        (range.to_string(), proto.to_string())
    }

    #[test]
    fn only_a_tcp_range_with_the_port_counts_as_open() {
        assert!(ports_include(&[port("53317", "tcp")]));
        assert!(ports_include(&[port("22", "tcp"), port("1025-65535", "tcp")]));
        assert!(!ports_include(&[port("53317", "udp")]));
        assert!(!ports_include(&[port("80-443", "tcp"), port("", "tcp")]));
    }

    #[test]
    fn zone_is_open_by_target_port_or_rich_rule() {
        let zone = |key: &str, v: OwnedValue| HashMap::from([(key.to_string(), v)]);
        assert!(zone_allows(&zone("target", owned("ACCEPT"))));
        assert!(zone_allows(&zone("ports", owned(vec![port("53317", "tcp")]))));
        assert!(zone_allows(&zone(
            "rules_str",
            owned(vec!["rule port port=\"53317\" protocol=\"tcp\" accept".to_string()])
        )));
        assert!(!zone_allows(&zone("target", owned("default"))));
        assert!(!zone_allows(&HashMap::new()));
    }

    #[test]
    fn only_the_zones_the_script_opened_count_as_marked() {
        assert!(marked_open("public\nhome\n", "home"));
        assert!(!marked_open("public\n", "pub"));
        assert!(!marked_open("", "public"));
    }

    #[test]
    fn lan_interface_ignores_vpns_and_prefers_the_default_route() {
        let routes = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n\
            tun0\t00000000\t0100000A\t0003\t0\t0\t50\t00000000\n\
            enp6s0\t0002A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\n\
            wlp4s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\n";
        assert_eq!(lan_interface(routes, |i| i != "tun0").as_deref(), Some("wlp4s0"));
        assert_eq!(lan_interface(routes, |i| i == "enp6s0").as_deref(), Some("enp6s0"));
        assert_eq!(lan_interface(routes, |_| false), None);
    }

    #[test]
    fn ufw_warns_only_when_enabled_filtering_and_not_opened_by_us() {
        let (on, deny) = ("# ENABLED=no\nENABLED=yes\n", "DEFAULT_INPUT_POLICY=\"DROP\"\n");
        assert!(ufw_blocks(on, deny, false));
        assert!(!ufw_blocks(on, deny, true));
        assert!(!ufw_blocks("ENABLED=no\n", deny, false));
        assert!(!ufw_blocks(on, "DEFAULT_INPUT_POLICY=\"ACCEPT\"\n", false));
        assert!(!ufw_blocks("", "", false));
    }

    #[test]
    #[ignore = "consulta el firewalld de este equipo"]
    fn live_firewalld_zones() {
        let conn = Connection::system().unwrap();
        println!("red en uso: {:?}", firewalld_blocked().unwrap());
        println!("reglas legibles sin contraseña: {}", can_read_rules(&conn));
        if !can_read_rules(&conn) {
            return;
        }
        for zone in ["public", "home", "drop", "trusted"] {
            println!("{zone}: cerrada = {}", zone_blocks(&conn, zone).unwrap());
        }
        assert!(zone_blocks(&conn, "drop").unwrap());
        assert!(!zone_blocks(&conn, "trusted").unwrap());
    }
}

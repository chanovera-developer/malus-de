//! Unirse a una red Wi-Fi con NetworkManager, por D-Bus: ni la contraseña sale en la línea de órdenes de
//! `nmcli` ni un nombre de red que empiece por `-` se toma por una opción (ADR 0024, B7).
//!
//! NetworkManager acepta la orden mucho antes de saber si la contraseña vale. [`join`] espera a que la
//! conexión cuaje o falle y, si falla, borra el perfil que creó: si se quedara, la red pasaría por
//! conocida y no se volvería a pedir la contraseña.

use crate::i18n::t;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const SECURITY: &str = "802-11-wireless-security";

/// Lo que se espera a que NetworkManager se asocie y consiga dirección (él se rinde antes).
const PATIENCE: Duration = Duration::from_secs(75);

type Settings = HashMap<String, HashMap<String, OwnedValue>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinError {
    /// La red pide contraseña y no hay ninguna guardada que valga.
    NeedsPassword,
    WrongPassword,
    /// 802.1X o WEP: Malus no sabe crear ese perfil.
    Unsupported,
    NoDevice,
    OutOfRange,
    NoAddress,
    TimedOut,
    Cancelled,
    Failed(String),
}

impl JoinError {
    /// Tiene arreglo escribiendo otra contraseña.
    pub fn asks_password(&self) -> bool {
        matches!(self, Self::NeedsPassword | Self::WrongPassword)
    }

    pub fn message(&self) -> String {
        let key = match self {
            Self::NeedsPassword => "dialogs.wifi_needs_password",
            Self::WrongPassword => "dialogs.wifi_wrong_password",
            Self::Unsupported => "dialogs.wifi_unsupported",
            Self::NoDevice => "dialogs.wifi_no_device",
            Self::OutOfRange => "dialogs.wifi_out_of_range",
            Self::NoAddress => "dialogs.wifi_no_address",
            Self::TimedOut => "dialogs.wifi_timed_out",
            Self::Cancelled => "dialogs.wifi_cancelled",
            Self::Failed(why) => return why.clone(),
        };
        t(key).to_string()
    }
}

impl From<zbus::Error> for JoinError {
    fn from(e: zbus::Error) -> Self {
        Self::Failed(match e {
            zbus::Error::MethodError(name, text, _) => text.unwrap_or_else(|| name.to_string()),
            other => other.to_string(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Security {
    Open,
    /// Abierta, pero cifrada (Enhanced Open).
    Owe,
    Psk,
    /// Solo WPA3.
    Sae,
    Unsupported,
}

impl Security {
    /// De las propiedades `Flags`, `WpaFlags` y `RsnFlags` del punto de acceso.
    fn of(flags: u32, wpa: u32, rsn: u32) -> Self {
        const PRIVACY: u32 = 0x1;
        const PSK: u32 = 0x100;
        const EAP: u32 = 0x200 | 0x2000;
        const SAE: u32 = 0x400;
        const OWE: u32 = 0x800;
        let keys = wpa | rsn;
        if keys & PSK != 0 {
            // Con WPA2 y WPA3 a la vez, NetworkManager ya elige la mejor.
            Self::Psk
        } else if keys & SAE != 0 {
            Self::Sae
        } else if keys & EAP != 0 {
            Self::Unsupported
        } else if keys & OWE != 0 {
            Self::Owe
        } else if flags & PRIVACY != 0 {
            Self::Unsupported
        } else {
            Self::Open
        }
    }

    fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Self::Psk => Some("wpa-psk"),
            Self::Sae => Some("sae"),
            Self::Owe => Some("owe"),
            Self::Open | Self::Unsupported => None,
        }
    }

    fn wants_password(self) -> bool {
        matches!(self, Self::Psk | Self::Sae)
    }
}

/// Se une a la red `ssid` y espera a que funcione. Bloquea: llamar desde un hilo.
///
/// Con `password`, se usa esa aunque la red ya tuviera otra guardada. `hidden`: la red no se anuncia.
/// Si `cancelled` pasa a `true`, se deja de intentar.
pub fn join(ssid: &str, password: Option<&str>, hidden: bool, cancelled: &AtomicBool) -> Result<(), JoinError> {
    // Un bus propio: cerrarlo acaba con el hilo que escucha.
    let conn = Connection::system()?;
    let result = join_on(&conn, ssid, password, hidden, cancelled);
    let _ = conn.close();
    result
}

fn join_on(
    conn: &Connection,
    ssid: &str,
    password: Option<&str>,
    hidden: bool,
    cancelled: &AtomicBool,
) -> Result<(), JoinError> {
    let device = wifi_device(conn)?.ok_or(JoinError::NoDevice)?;
    let security = match access_point(conn, &device, ssid)? {
        Some(security) => security,
        None if hidden && password.is_some() => Security::Psk,
        None if hidden => Security::Open,
        None => return Err(JoinError::OutOfRange),
    };
    let saved = saved_profile(conn, ssid);
    if saved.is_none() {
        if security == Security::Unsupported {
            return Err(JoinError::Unsupported);
        }
        if security.wants_password() && password.is_none() {
            return Err(JoinError::NeedsPassword);
        }
    }

    // Se escucha desde antes de pedirlo, para no perder un fallo inmediato.
    let news = listen(conn)?;
    let root = ObjectPath::from_static_str_unchecked("/");
    let (created, active): (Option<OwnedObjectPath>, OwnedObjectPath) = match saved {
        Some((path, mut settings)) => {
            if let (Some(password), true) = (password, security.wants_password()) {
                settings.insert(SECURITY.into(), security_section(security, Some(password))?);
                conn.call_method(Some(NM), path.as_str(), Some(PROFILE), "Update", &(settings,))?;
            }
            let reply =
                conn.call_method(Some(NM), NM_PATH, Some(NM), "ActivateConnection", &(path, &device, root))?;
            (None, reply.body().deserialize()?)
        }
        None => {
            let settings = new_profile(ssid, security, password, hidden)?;
            let reply =
                conn.call_method(Some(NM), NM_PATH, Some(NM), "AddAndActivateConnection", &(settings, &device, root))?;
            let (path, active) = reply.body().deserialize()?;
            (Some(path), active)
        }
    };

    let result = wait(conn, &news, &device, &active, password.is_some(), cancelled);
    if result.is_err() {
        if matches!(result, Err(JoinError::Cancelled | JoinError::TimedOut)) {
            let _ = conn.call_method(Some(NM), NM_PATH, Some(NM), "DeactivateConnection", &(&active,));
        }
        if let Some(path) = created {
            let _ = conn.call_method(Some(NM), path.as_str(), Some(PROFILE), "Delete", &());
        }
    }
    result
}

/// Un cambio de estado de una conexión o de un dispositivo.
struct News {
    path: String,
    device: bool,
    state: u32,
    reason: u32,
}

fn listen(conn: &Connection) -> Result<mpsc::Receiver<News>, JoinError> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(NM)?
        .member("StateChanged")?
        .build();
    let signals = MessageIterator::for_match_rule(rule, conn, Some(256))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for message in signals.flatten() {
            let header = message.header();
            let (Some(path), Some(interface)) = (header.path(), header.interface()) else { continue };
            let device = interface.as_str() == DEVICE;
            let body = message.body();
            let change = if device {
                body.deserialize::<(u32, u32, u32)>().map(|(new, _, why)| (new, why))
            } else if interface.as_str() == ACTIVE {
                body.deserialize::<(u32, u32)>()
            } else {
                continue;
            };
            let Ok((state, reason)) = change else { continue };
            if tx.send(News { path: path.to_string(), device, state, reason }).is_err() {
                return;
            }
        }
    });
    Ok(rx)
}

fn wait(
    conn: &Connection,
    news: &mpsc::Receiver<News>,
    device: &OwnedObjectPath,
    active: &OwnedObjectPath,
    had_password: bool,
    cancelled: &AtomicBool,
) -> Result<(), JoinError> {
    const ACTIVATED: u32 = 2;
    const DEACTIVATED: u32 = 4;
    const DEVICE_FAILED: u32 = 120;
    let until = Instant::now() + PATIENCE;
    let mut why = None;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(JoinError::Cancelled);
        }
        if Instant::now() > until {
            return Err(JoinError::TimedOut);
        }
        let state = match news.recv_timeout(Duration::from_millis(250)) {
            Ok(n) if n.device && n.path == device.as_str() => {
                // El motivo de verdad lo da el dispositivo; la conexión solo dice que se cortó.
                if n.state == DEVICE_FAILED {
                    why = Some(n.reason);
                }
                continue;
            }
            Ok(n) if !n.device && n.path == active.as_str() => {
                if n.state == DEACTIVATED && why.is_none() && n.reason == 9 {
                    why = Some(NO_SECRETS);
                }
                n.state
            }
            Ok(_) => continue,
            // Por si algún aviso se perdió: al fallar, la conexión desaparece del bus.
            Err(RecvTimeoutError::Timeout) => property(conn, active.as_str(), ACTIVE, "State").unwrap_or(DEACTIVATED),
            Err(RecvTimeoutError::Disconnected) => return Err(JoinError::Failed(t("dialogs.wifi_failed").into())),
        };
        match state {
            ACTIVATED => return Ok(()),
            DEACTIVATED => {
                // El motivo puede llegar justo detrás.
                while let Ok(n) = news.recv_timeout(Duration::from_millis(if why.is_some() { 0 } else { 150 })) {
                    if n.device && n.path == device.as_str() && n.state == DEVICE_FAILED {
                        why = Some(n.reason);
                    }
                }
                return Err(failure(why, had_password));
            }
            _ => {}
        }
    }
}

const NO_SECRETS: u32 = 7;

/// De `NMDeviceStateReason` a lo que se le cuenta a la persona.
fn failure(reason: Option<u32>, had_password: bool) -> JoinError {
    match reason {
        Some(NO_SECRETS) if had_password => JoinError::WrongPassword,
        Some(NO_SECRETS) => JoinError::NeedsPassword,
        Some(5 | 15..=17) => JoinError::NoAddress,
        Some(53) => JoinError::OutOfRange,
        // El punto de acceso echó a la máquina o no contestó: con WPA3 pasa con la contraseña mal.
        Some(8..=11) if had_password => JoinError::Failed(t("dialogs.wifi_refused").into()),
        _ => JoinError::Failed(t("dialogs.wifi_failed").into()),
    }
}

fn property<T: TryFrom<OwnedValue>>(conn: &Connection, path: &str, interface: &str, name: &str) -> Option<T> {
    let reply = conn
        .call_method(Some(NM), path, Some("org.freedesktop.DBus.Properties"), "Get", &(interface, name))
        .ok()?;
    T::try_from(reply.body().deserialize::<OwnedValue>().ok()?).ok()
}

fn wifi_device(conn: &Connection) -> Result<Option<OwnedObjectPath>, JoinError> {
    const WIFI: u32 = 2;
    let reply = conn.call_method(Some(NM), NM_PATH, Some(NM), "GetDevices", &())?;
    let devices: Vec<OwnedObjectPath> = reply.body().deserialize()?;
    Ok(devices.into_iter().find(|d| property::<u32>(conn, d.as_str(), DEVICE, "DeviceType") == Some(WIFI)))
}

/// Seguridad del punto de acceso de `ssid` que mejor llega.
fn access_point(conn: &Connection, device: &OwnedObjectPath, ssid: &str) -> Result<Option<Security>, JoinError> {
    const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
    let wireless = "org.freedesktop.NetworkManager.Device.Wireless";
    let reply = conn.call_method(Some(NM), device.as_str(), Some(wireless), "GetAllAccessPoints", &())?;
    let points: Vec<OwnedObjectPath> = reply.body().deserialize()?;
    let mut best: Option<(u8, Security)> = None;
    for point in points {
        let point = point.as_str();
        let get = |name| property::<u32>(conn, point, AP, name).unwrap_or(0);
        if !property::<Vec<u8>>(conn, point, AP, "Ssid").is_some_and(|s| same_name(&s, ssid)) {
            continue;
        }
        let strength = property::<u8>(conn, point, AP, "Strength").unwrap_or(0);
        if best.is_none_or(|(b, _)| strength > b) {
            best = Some((strength, Security::of(get("Flags"), get("WpaFlags"), get("RsnFlags"))));
        }
    }
    Ok(best.map(|(_, security)| security))
}

/// Las listas enseñan el nombre sin los espacios de los lados.
fn same_name(raw: &[u8], shown: &str) -> bool {
    raw == shown.as_bytes() || String::from_utf8_lossy(raw).trim() == shown.trim()
}

/// Los perfiles Wi-Fi guardados, con el nombre de su red.
fn wifi_profiles(conn: &Connection) -> Vec<(Vec<u8>, OwnedObjectPath, Settings)> {
    let list = "/org/freedesktop/NetworkManager/Settings";
    let reply = conn.call_method(Some(NM), list, Some("org.freedesktop.NetworkManager.Settings"), "ListConnections", &());
    let paths = reply.ok().and_then(|reply| reply.body().deserialize::<Vec<OwnedObjectPath>>().ok()).unwrap_or_default();
    let read = |path: OwnedObjectPath| {
        let reply = conn.call_method(Some(NM), path.as_str(), Some(PROFILE), "GetSettings", &()).ok()?;
        let settings: Settings = reply.body().deserialize().ok()?;
        let name = Vec::<u8>::try_from(settings.get("802-11-wireless")?.get("ssid")?.try_clone().ok()?).ok()?;
        Some((name, path, settings))
    };
    paths.into_iter().filter_map(read).collect()
}

/// Los nombres de las redes guardadas, por orden alfabético.
pub fn saved_networks() -> Vec<String> {
    let Ok(conn) = crate::dbus::system_blocking() else { return Vec::new() };
    let mut names: Vec<String> = wifi_profiles(&conn).into_iter().map(|(name, ..)| String::from_utf8_lossy(&name).trim().to_string()).collect();
    names.retain(|name| !name.is_empty());
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Perfil guardado de `ssid`: el último que se usó, si hay varios.
fn saved_profile(conn: &Connection, ssid: &str) -> Option<(OwnedObjectPath, Settings)> {
    let used = |settings: &Settings| {
        settings.get("connection").and_then(|c| c.get("timestamp")).and_then(|v| u64::try_from(v).ok()).unwrap_or(0)
    };
    let ours = wifi_profiles(conn).into_iter().filter(|(name, ..)| same_name(name, ssid));
    ours.max_by_key(|(.., settings)| used(settings)).map(|(_, path, settings)| (path, settings))
}

fn section<const N: usize>(values: [(&str, Value<'_>); N]) -> Result<HashMap<String, OwnedValue>, JoinError> {
    values
        .into_iter()
        .map(|(k, v)| Ok((k.to_string(), OwnedValue::try_from(v).map_err(zbus::Error::from)?)))
        .collect()
}

fn security_section(security: Security, password: Option<&str>) -> Result<HashMap<String, OwnedValue>, JoinError> {
    let mut out = section([("key-mgmt", security.key_mgmt().unwrap_or("wpa-psk").into())])?;
    if let Some(password) = password {
        out.extend(section([("psk", password.into())])?);
    }
    Ok(out)
}

fn new_profile(ssid: &str, security: Security, password: Option<&str>, hidden: bool) -> Result<Settings, JoinError> {
    let mut settings = Settings::from([
        (
            "connection".to_string(),
            section([("id", ssid.into()), ("type", "802-11-wireless".into()), ("autoconnect", true.into())])?,
        ),
        (
            "802-11-wireless".to_string(),
            section([("ssid", ssid.as_bytes().to_vec().into()), ("mode", "infrastructure".into()), ("hidden", hidden.into())])?,
        ),
        ("ipv4".to_string(), section([("method", "auto".into())])?),
        ("ipv6".to_string(), section([("method", "auto".into())])?),
    ]);
    if security.key_mgmt().is_some() {
        let password = password.filter(|_| security.wants_password());
        settings.insert(SECURITY.into(), security_section(security, password)?);
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_comes_from_what_the_access_point_announces() {
        assert_eq!(Security::of(0, 0, 0), Security::Open);
        assert_eq!(Security::of(1, 0, 0x188), Security::Psk);
        assert_eq!(Security::of(1, 0x144, 0), Security::Psk);
        assert_eq!(Security::of(1, 0, 0x588), Security::Psk, "WPA2 y WPA3 a la vez");
        assert_eq!(Security::of(1, 0, 0x488), Security::Sae);
        assert_eq!(Security::of(1, 0, 0x288), Security::Unsupported, "802.1X");
        assert_eq!(Security::of(1, 0, 0), Security::Unsupported, "WEP");
        assert_eq!(Security::of(0, 0, 0x888), Security::Owe);
    }

    #[test]
    fn a_new_profile_carries_the_password_only_when_it_is_needed() {
        let psk = |security| {
            let settings = new_profile("Casa", security, Some("contraseña"), false).unwrap();
            settings.get(SECURITY).map(|s| (s.contains_key("key-mgmt"), s.contains_key("psk")))
        };
        assert_eq!(psk(Security::Open), None);
        assert_eq!(psk(Security::Owe), Some((true, false)));
        assert_eq!(psk(Security::Psk), Some((true, true)));
        assert_eq!(psk(Security::Sae), Some((true, true)));
    }

    #[test]
    fn missing_secrets_mean_a_wrong_password_only_if_one_was_given() {
        assert_eq!(failure(Some(NO_SECRETS), true), JoinError::WrongPassword);
        assert_eq!(failure(Some(NO_SECRETS), false), JoinError::NeedsPassword);
        assert_eq!(failure(Some(16), true), JoinError::NoAddress);
        assert!(!failure(None, true).asks_password());
    }
}

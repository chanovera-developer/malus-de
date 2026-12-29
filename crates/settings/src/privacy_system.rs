//! El estado de Privacidad y seguridad y sus cambios: los permisos que guarda el portal, y lo que
//! necesita a un administrador, en un solo script (`scripts/malus-de-privacy.sh`).

use crate::sharing::{self, installed, unit_active, Failure, Outcome};
use gio::prelude::*;
use malus_de_common::i18n::{t, tf};
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

const SCRIPT: &str = include_str!("../../../scripts/malus-de-privacy.sh");
const STATE: &str = "/var/lib/malus-de/privacy";
const CAMERA_RULE: &str = "/etc/udev/rules.d/72-malus-de-camera.rules";
const UPDATES_TIMER: &str = "malus-de-security-updates.timer";

// ---- Administrador -----------------------------------------------------------------------

fn run(args: &[&str], stdin: &str) -> Result<String, Failure> {
    let mut all = vec!["sh", "-c", SCRIPT, "malus-de-privacy"];
    all.extend(args);
    sharing::pkexec_output(&all, stdin).map_err(explain)
}

fn explain(failure: Failure) -> Failure {
    let Failure::Message(code) = &failure else { return failure };
    let key = match code.as_str() {
        "@unsupported" => "settings_privacy.err_unsupported",
        "@no_polkit_rules" => "settings_privacy.err_no_polkit_rules",
        "@usb_unreadable" => "settings_privacy.err_usb_unreadable",
        "@no_cryptenroll" => "settings_privacy.err_no_cryptenroll",
        "@not_luks2" => "settings_privacy.err_not_luks2",
        "@bad_passphrase" => "settings_privacy.err_bad_passphrase",
        "@enroll_failed" => "settings_privacy.err_enroll_failed",
        _ => return failure,
    };
    Failure::Message(t(key).to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    Camera,
    Admin,
    Usb,
    Updates,
}

pub(crate) fn set(what: Switch, on: bool) -> Outcome {
    let what = match what {
        Switch::Camera => "camera",
        Switch::Admin => "admin",
        Switch::Usb => "usb",
        Switch::Updates => "updates",
    };
    run(&[what, if on { "on" } else { "off" }], "").map(drop)
}

/// Crea la clave de recuperación de un disco y anula la anterior. Solo se sabe aquí y ahora.
pub(crate) fn new_recovery_key(device: &str, password: &str) -> Result<String, Failure> {
    run(&["recovery-key", device], &format!("{password}\n")).map(|key| key.trim().to_string())
}

pub(crate) fn camera_on() -> bool {
    !Path::new(CAMERA_RULE).exists()
}

pub(crate) fn admin_required() -> bool {
    Path::new(STATE).join("require-admin").exists()
}

pub(crate) fn usb_guarded() -> bool {
    installed("usbguard") && unit_active(&["usbguard-dbus.service"])
}

// ---- Actualizaciones de seguridad --------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Updates {
    pub supported: bool,
    pub on: bool,
    /// Correcciones de seguridad que faltan por instalar, si se sabe.
    pub pending: Option<u32>,
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn updates_on() -> bool {
    if installed("apt-get") {
        let config = output("apt-config", &["dump", "APT::Periodic::Unattended-Upgrade"]).unwrap_or_default();
        return installed("unattended-upgrade") && config.contains('"') && !config.contains("\"0\"");
    }
    Command::new("systemctl").args(["is-enabled", "--quiet", UPDATES_TIMER]).status().is_ok_and(|s| s.success())
}

pub(crate) fn updates() -> Updates {
    let atomic = Path::new("/run/ostree-booted").exists();
    let (dnf, apt) = (installed("dnf5"), installed("apt-get"));
    let pending = (dnf && !atomic)
        .then(|| output("dnf5", &["advisory", "summary", "--security", "--available", "--cacheonly"]))
        .flatten()
        .and_then(|text| pending_fixes(&text));
    Updates { supported: !atomic && (dnf || apt), on: updates_on(), pending }
}

/// `Security    : 6` en el resumen de dnf5.
fn pending_fixes(text: &str) -> Option<u32> {
    text.lines().find_map(|line| line.strip_prefix("Security")?.trim_start().strip_prefix(':')?.trim().parse().ok())
}

// ---- Discos cifrados ---------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Disk {
    /// La partición cifrada.
    pub device: String,
    pub size: String,
    /// Dónde se ve lo que contiene. Vacío si está cerrada.
    pub mounted: Vec<String>,
    /// Las claves de recuperación necesitan LUKS2.
    pub modern: bool,
    /// Malus le creó una clave de recuperación.
    pub recovery: bool,
}

impl Disk {
    pub(crate) fn is_system(&self) -> bool {
        self.mounted.iter().any(|place| place == "/")
    }
}

pub(crate) fn disks() -> Vec<Disk> {
    let text = output("lsblk", &["-J", "-b", "-o", "NAME,PATH,FSTYPE,FSVER,UUID,SIZE,MOUNTPOINTS"]).unwrap_or_default();
    parse_disks(&text, |uuid| Path::new(STATE).join(format!("recovery-{uuid}")).exists())
}

/// Con `-b`, lsblk da los bytes: un número o, según la versión, un texto.
fn size(value: &serde_json::Value) -> String {
    let bytes = value.as_u64().or_else(|| value.as_str()?.parse().ok());
    bytes.map(|bytes| glib::format_size(bytes).to_string()).unwrap_or_default()
}

fn parse_disks(text: &str, recovery: impl Fn(&str) -> bool) -> Vec<Disk> {
    use serde_json::Value;
    fn children(value: &Value) -> impl Iterator<Item = &Value> {
        value["children"].as_array().into_iter().flatten()
    }
    fn mounted(value: &Value, into: &mut Vec<String>) {
        into.extend(value["mountpoints"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(String::from));
        children(value).for_each(|child| mounted(child, into));
    }
    fn walk(value: &Value, into: &mut Vec<Disk>, recovery: &dyn Fn(&str) -> bool) {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_string();
        if text("fstype") == "crypto_LUKS" {
            let mut places = Vec::new();
            mounted(value, &mut places);
            places.sort();
            into.push(Disk {
                device: text("path"),
                size: size(&value["size"]),
                mounted: places,
                modern: text("fsver") == "2",
                recovery: recovery(&text("uuid")),
            });
        } else {
            children(value).for_each(|child| walk(child, into, recovery));
        }
    }
    let all: Value = serde_json::from_str(text).unwrap_or_default();
    let mut found = Vec::new();
    all["blockdevices"].as_array().into_iter().flatten().for_each(|device| walk(device, &mut found, &recovery));
    // El del sistema, el primero.
    found.sort_by_key(|disk| !disk.is_system());
    found
}

// ---- Permisos que guarda el portal -------------------------------------------------------

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

/// Lo que se contesta la primera vez que una app aislada pide algo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Portal {
    Camera,
    Location,
}

impl Portal {
    fn place(self) -> (&'static str, &'static str) {
        match self {
            Self::Camera => ("devices", "camera"),
            Self::Location => ("location", "location"),
        }
    }

    fn call(self, method: &str, arguments: &glib::Variant) -> Result<glib::Variant, glib::Error> {
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
        bus.call_sync(Some(STORE), STORE_PATH, STORE, method, Some(arguments), None, gio::DBusCallFlags::NONE, 5_000, gio::Cancellable::NONE)
    }

    /// Las respuestas, por app. Sin nada apuntado, el portal contesta con un error.
    pub(crate) fn load(self) -> HashMap<String, Vec<String>> {
        type Reply = (HashMap<String, Vec<String>>, glib::Variant);
        let (table, id) = self.place();
        self.call("Lookup", &(table, id).to_variant()).ok().and_then(|reply| reply.get::<Reply>()).map(|r| r.0).unwrap_or_default()
    }

    pub(crate) fn set(self, app: &str, allow: bool) -> Result<(), glib::Error> {
        let answer: Vec<String> = match (self, allow) {
            (Self::Camera, true) => vec!["yes".into()],
            (Self::Camera, false) => vec!["no".into()],
            (Self::Location, true) => vec!["EXACT".into(), "0".into()],
            (Self::Location, false) => vec!["NONE".into(), "0".into()],
        };
        let (table, id) = self.place();
        self.call("SetPermission", &(table, true, id, app, answer).to_variant()).map(drop)
    }
}

pub(crate) fn portal_allows(answer: &[String]) -> bool {
    answer.first().is_some_and(|first| !matches!(first.as_str(), "no" | "NONE" | ""))
}

/// Si la usó en las últimas 24 horas. Según la versión, el portal apunta segundos o microsegundos
/// desde 1970, o un reloj que empieza con el equipo, que no dice nada.
pub(crate) fn used_lately(answer: &[String], now: u64) -> bool {
    let at: u64 = answer.get(1).and_then(|text| text.parse().ok()).unwrap_or(0);
    [at, at / 1_000_000].iter().any(|at| *at <= now + 60 && now.saturating_sub(*at) < 24 * 3600)
}

fn location_settings() -> Option<gio::Settings> {
    let schema = gio::SettingsSchemaSource::default()?.lookup("org.gnome.system.location", true)?;
    schema.has_key("enabled").then(|| gio::Settings::new("org.gnome.system.location"))
}

/// `None` si en este equipo no hay servicio de localización.
pub(crate) fn location_on() -> Option<bool> {
    location_settings().map(|settings| settings.boolean("enabled"))
}

pub(crate) fn set_location(on: bool) {
    if let Some(settings) = location_settings() {
        let _ = settings.set_boolean("enabled", on);
        gio::Settings::sync();
    }
}

/// «6 correcciones» o «1 corrección».
pub(crate) fn fixes_text(count: u32) -> String {
    if count == 1 { t("settings_privacy.updates_one").to_string() } else { tf("settings_privacy.updates_many", &[("n", &count.to_string())]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_disks_know_what_they_hold() {
        let text = r#"{"blockdevices":[
            {"path":"/dev/sda","fstype":null,"children":[{"path":"/dev/sda1","fstype":"crypto_LUKS","fsver":"1","uuid":"b","size":1000000000000,"mountpoints":[]}]},
            {"path":"/dev/nvme0n1","fstype":null,"children":[
                {"path":"/dev/nvme0n1p1","fstype":"vfat","mountpoints":["/boot/efi"]},
                {"path":"/dev/nvme0n1p3","fstype":"crypto_LUKS","fsver":"2","uuid":"a","size":"474000000000","mountpoints":[null],
                 "children":[{"path":"/dev/mapper/luks-a","fstype":"btrfs","mountpoints":["/home","/"]}]}]}]}"#;
        let disks = parse_disks(text, |uuid| uuid == "a");
        assert_eq!(disks.iter().map(|d| d.device.as_str()).collect::<Vec<_>>(), ["/dev/nvme0n1p3", "/dev/sda1"]);
        assert!(disks[0].is_system() && disks[0].modern && disks[0].recovery);
        assert_eq!(disks[0].mounted, ["/", "/home"]);
        assert!(!disks[1].is_system() && !disks[1].modern && !disks[1].recovery && disks[1].mounted.is_empty());
        assert!(parse_disks("", |_| false).is_empty());
    }

    #[test]
    fn pending_fixes_are_counted() {
        assert_eq!(pending_fixes("Available advisory information summary:\nSecurity    : 6\n  Critical  : 0\n"), Some(6));
        assert_eq!(pending_fixes("algo inesperado"), None);
    }

    #[test]
    fn portal_answers_are_understood() {
        let answer = |a: &str, at: &str| vec![a.to_string(), at.to_string()];
        assert!(portal_allows(&answer("EXACT", "0")) && portal_allows(&["yes".into()]));
        assert!(!portal_allows(&answer("NONE", "0")) && !portal_allows(&["no".into()]) && !portal_allows(&[]));
        let now = 1_800_000_000;
        assert!(used_lately(&answer("EXACT", "1799990000"), now));
        assert!(used_lately(&answer("EXACT", "1799990000000000"), now));
        // Hace dos días, nunca, y un reloj que cuenta desde el arranque.
        for at in ["1799800000", "0", "123456789012"] {
            assert!(!used_lately(&answer("EXACT", at), now), "{at}");
        }
    }

    /// Cada código de error del script tiene su explicación.
    #[test]
    fn script_errors_are_explained() {
        let codes = SCRIPT.split("die '@").skip(1).map(|rest| format!("@{}", rest.split('\'').next().unwrap()));
        for code in codes {
            let explained = explain(Failure::Message(code.clone()));
            assert!(matches!(explained, Failure::Message(text) if !text.starts_with('@') && !text.contains("settings_privacy")), "{code}");
        }
    }
}

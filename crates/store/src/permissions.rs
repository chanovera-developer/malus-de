//! Lo que una app de Flatpak puede tocar fuera de su aislamiento, en términos que se entiendan.

use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    High,
    Some,
    None,
}

/// `key`: identificador del texto que lo explica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permission {
    pub key: &'static str,
    pub risk: Risk,
}

#[derive(Default)]
struct Access {
    shared: BTreeSet<String>,
    sockets: BTreeSet<String>,
    devices: BTreeSet<String>,
    filesystems: BTreeSet<String>,
    session: BTreeSet<String>,
    system: BTreeSet<String>,
}

fn explain(a: &Access) -> Vec<Permission> {
    let mut out = Vec::new();
    let mut add = |on: bool, key, risk| {
        if on {
            out.push(Permission { key, risk });
        }
    };
    let base = |f: &String| f.split(':').next().unwrap_or("").to_string();
    let files: BTreeSet<String> = a.filesystems.iter().filter(|f| !f.starts_with('!')).map(base).collect();
    let all = ["host", "home", "/", "~"].iter().any(|f| files.contains(*f));
    let some = files.iter().any(|f| !f.starts_with("xdg-run") && !f.starts_with("xdg-config") && !f.starts_with("xdg-data") && !f.starts_with("xdg-cache"));
    add(a.session.contains("org.freedesktop.Flatpak"), "escape", Risk::High);
    add(a.sockets.contains("session-bus") || a.sockets.contains("system-bus"), "bus", Risk::High);
    add(all, "files", Risk::High);
    add(!all && some, "folders", Risk::Some);
    add(a.devices.contains("all"), "devices", Risk::Some);
    add(a.sockets.contains("x11") && !a.sockets.contains("fallback-x11"), "x11", Risk::Some);
    add(a.shared.contains("network"), "network", Risk::Some);
    add(a.session.iter().chain(&a.system).any(|n| n.starts_with("org.freedesktop.secrets")), "secrets", Risk::Some);
    add(a.sockets.contains("pulseaudio"), "audio", Risk::None);
    if out.is_empty() {
        out.push(Permission { key: "sandboxed", risk: Risk::None });
    }
    out.sort_by_key(|p| p.risk);
    out
}

/// Del archivo de metadatos de una app (`flatpak info --show-metadata`). `None` si no lo es: sin
/// saber qué pide, no se puede decir que esté aislada.
pub fn from_metadata(text: &str) -> Option<Vec<Permission>> {
    if !text.lines().any(|l| matches!(l.trim(), "[Application]" | "[Runtime]" | "[ExtensionOf]")) {
        return None;
    }
    let mut access = Access::default();
    let mut section = "";
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let list = || value.split(';').filter(|v| !v.is_empty()).map(String::from);
        match (section, key) {
            ("[Context]", "shared") => access.shared.extend(list()),
            ("[Context]", "sockets") => access.sockets.extend(list()),
            ("[Context]", "devices") => access.devices.extend(list()),
            ("[Context]", "filesystems") => access.filesystems.extend(list()),
            ("[Session Bus Policy]", name) if matches!(value, "talk" | "own") => drop(access.session.insert(name.into())),
            ("[System Bus Policy]", name) if matches!(value, "talk" | "own") => drop(access.system.insert(name.into())),
            _ => {}
        }
    }
    Some(explain(&access))
}

/// De la ficha que publica Flathub, para cuando no hay Flatpak.
pub fn from_flathub(summary: &Value) -> Option<Vec<Permission>> {
    summary["metadata"]["name"].as_str()?;
    let p = &summary["metadata"]["permissions"];
    let list = |v: &Value| -> BTreeSet<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(String::from).collect() };
    let bus = |v: &Value| -> BTreeSet<String> { list(&v["talk"]).union(&list(&v["own"])).cloned().collect() };
    Some(explain(&Access {
        shared: list(&p["shared"]),
        sockets: list(&p["sockets"]),
        devices: list(&p["devices"]),
        filesystems: list(&p["filesystems"]),
        session: bus(&p["session-bus"]),
        system: bus(&p["system-bus"]),
    }))
}

/// Tamaños y permisos de una app de Flathub por su API: (descarga, en disco, permisos).
pub fn flathub_summary(id: &str) -> Option<(u64, u64, Option<Vec<Permission>>)> {
    if !crate::flatpak::is_safe(id) {
        return None;
    }
    let json = crate::http::get(&format!("https://flathub.org/api/v2/summary/{id}"), 15).ok()?;
    let v: Value = serde_json::from_slice(&json).ok()?;
    Some((v["download_size"].as_u64()?, v["installed_size"].as_u64()?, from_flathub(&v)))
}

/// Los textos que puede pedir [`Permission::key`].
pub fn keys() -> HashMap<&'static str, ()> {
    ["escape", "bus", "files", "folders", "devices", "x11", "network", "secrets", "audio", "sandboxed"].into_iter().map(|k| (k, ())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(p: &[Permission]) -> Vec<&str> {
        p.iter().map(|p| p.key).collect()
    }

    #[test]
    fn metadata_becomes_plain_words() {
        let calc = "[Application]\nname=c\n[Context]\nshared=ipc;network;\nsockets=fallback-x11;wayland;\ndevices=dri;\n";
        assert_eq!(names(&from_metadata(calc).unwrap()), ["network"]);
        let ide = "[Application]\nname=i\n[Context]\nfilesystems=host;xdg-config/x:create;\nsockets=x11;pulseaudio\n[Session Bus Policy]\norg.freedesktop.Flatpak=talk\norg.x=none\n";
        assert_eq!(names(&from_metadata(ide).unwrap()), ["escape", "files", "x11", "audio"]);
        assert_eq!(names(&from_metadata("[Application]\n[Context]\nfilesystems=xdg-download:ro;!home;\n").unwrap()), ["folders"]);
        assert_eq!(names(&from_metadata("[Application]\nname=a\n").unwrap()), ["sandboxed"]);
        // Sin datos no se afirma que esté aislada.
        assert_eq!(from_metadata(""), None);
        assert_eq!(from_metadata("error: algo\n"), None);
        assert_eq!(from_flathub(&serde_json::json!({"detail": "Not Found"})), None);
    }

    #[test]
    fn flathub_says_the_same() {
        let v = serde_json::json!({"metadata":{"name":"a","permissions":{"shared":["network"],"filesystems":["home"],"session-bus":{"talk":["org.freedesktop.Flatpak"]}}}});
        let p = from_flathub(&v).unwrap();
        assert_eq!(names(&p), ["escape", "files", "network"]);
        assert!(p.iter().all(|p| keys().contains_key(p.key)));
    }
}

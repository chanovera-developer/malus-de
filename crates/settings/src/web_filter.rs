//! El filtro de sitios web de Tiempo en pantalla. Lo cumplen los navegadores, con sus políticas de administración
//! (`/etc/…/policies`), así que vale para todas las cuentas y cambiarlo pide la contraseña de administrador.
//!
//! El script solo sabe escribir en unos archivos fijos; aquí se prepara lo que llevan.

use crate::sharing::{pkexec, Failure, Outcome};
use serde_json::{json, Map, Value};
use std::path::Path;

const SCRIPT: &str = include_str!("../../../scripts/malus-de-web-filter.sh");
/// Lo que se eligió, para enseñarlo: se puede leer sin permisos.
const STATE: &str = "/var/lib/malus-de/web-filter";
const FIREFOX: &str = "/etc/firefox/policies/policies.json";
/// Resuelve como siempre, menos los sitios para adultos y los que tienen software malicioso.
const FAMILY_DNS: &str = "https://family.cloudflare-dns.com/dns-query";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Access {
    #[default]
    Full,
    /// Sin sitios para adultos.
    Adults,
    /// Solo los de la lista de permitidos.
    Only,
}

const NAMES: [(Access, &str); 3] = [(Access::Full, "full"), (Access::Adults, "adults"), (Access::Only, "only")];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub access: Access,
    pub blocked: Vec<String>,
    /// Los que valen con [`Access::Only`].
    pub allowed: Vec<String>,
}

/// El nombre de un sitio a partir de lo que se escriba: `https://www.Ejemplo.com/hola` es `ejemplo.com`.
pub(crate) fn site(typed: &str) -> Option<String> {
    let typed = typed.trim().to_lowercase();
    let host = typed.split_once("://").map_or(typed.as_str(), |(_, rest)| rest);
    let host = host.split(['/', '?', '#']).next()?.trim_start_matches("www.").trim_end_matches('.');
    let part = |p: &str| !p.is_empty() && p.len() <= 63 && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !p.starts_with('-');
    let valid = host.len() <= 253 && host.contains('.') && host.split('.').all(part);
    valid.then(|| host.to_string())
}

impl Filter {
    pub(crate) fn load() -> Self {
        Self::parse(&std::fs::read_to_string(STATE).unwrap_or_default())
    }

    fn parse(raw: &str) -> Self {
        let mut filter = Self::default();
        for (key, value) in raw.lines().filter_map(|line| line.split_once(' ')) {
            match key {
                "mode" => filter.access = NAMES.iter().find(|(_, name)| *name == value).map_or(Access::Full, |(access, _)| *access),
                "block" => filter.blocked.extend(site(value)),
                "allow" => filter.allowed.extend(site(value)),
                _ => {}
            }
        }
        filter
    }

    fn state(&self) -> String {
        let name = NAMES.iter().find(|(access, _)| *access == self.access).map_or("full", |(_, name)| name);
        let list = |key: &str, sites: &[String]| sites.iter().map(|s| format!("{key} {s}\n")).collect::<String>();
        format!("mode {name}\n{}{}", list("block", &self.blocked), list("allow", &self.allowed))
    }

    /// Chromium y los que salen de él.
    fn chromium(&self) -> Option<Value> {
        let mut policy = Map::new();
        match self.access {
            Access::Only => {
                // Las páginas del propio navegador y las extensiones no son sitios.
                let own = ["chrome://*", "chrome-extension://*", "edge://*", "brave://*", "vivaldi://*", "about:*", "file://*"];
                policy.insert("URLBlocklist".into(), json!(["*"]));
                policy.insert("URLAllowlist".into(), json!(self.allowed.iter().map(String::as_str).chain(own).collect::<Vec<_>>()));
            }
            _ if !self.blocked.is_empty() => drop(policy.insert("URLBlocklist".into(), json!(self.blocked))),
            _ => {}
        }
        if self.access == Access::Adults {
            policy.insert("ForceGoogleSafeSearch".into(), json!(true));
            policy.insert("ForceYouTubeRestrict".into(), json!(1));
            policy.insert("DnsOverHttpsMode".into(), json!("secure"));
            policy.insert("DnsOverHttpsTemplates".into(), json!(FAMILY_DNS));
        }
        (!policy.is_empty()).then(|| Value::Object(policy))
    }

    /// Firefox tiene un solo archivo para todo: se conserva lo que otros pusieran en él.
    fn firefox(&self, known: &str) -> Option<Value> {
        let mut file = serde_json::from_str::<Value>(known).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let mut policies = file.remove("policies").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        policies.remove("WebsiteFilter");
        if policies.get("DNSOverHTTPS").is_some_and(|dns| dns["ProviderURL"] == FAMILY_DNS) {
            policies.remove("DNSOverHTTPS");
        }
        let all = |sites: &[String]| sites.iter().map(|s| format!("*://*.{s}/*")).collect::<Vec<_>>();
        match self.access {
            Access::Only => drop(policies.insert("WebsiteFilter".into(), json!({ "Block": ["<all_urls>"], "Exceptions": all(&self.allowed) }))),
            _ if !self.blocked.is_empty() => drop(policies.insert("WebsiteFilter".into(), json!({ "Block": all(&self.blocked) }))),
            _ => {}
        }
        if self.access == Access::Adults {
            policies.insert("DNSOverHTTPS".into(), json!({ "Enabled": true, "ProviderURL": FAMILY_DNS, "Locked": true, "Fallback": false }));
        }
        if !policies.is_empty() {
            file.insert("policies".into(), Value::Object(policies));
        }
        (!file.is_empty()).then(|| Value::Object(file))
    }

    /// Lo que se le pasa al script: una línea para cada familia de navegadores y, después, lo elegido.
    fn payload(&self, firefox: &str) -> String {
        let line = |value: Option<Value>| value.map(|v| v.to_string()).unwrap_or_default();
        format!("{}\n{}\n{}", line(self.chromium()), line(self.firefox(firefox)), self.state())
    }

    /// Lo guarda. Bloquea hasta que se autoriza.
    pub(crate) fn apply(&self) -> Outcome {
        let firefox = std::fs::read_to_string(Path::new(FIREFOX)).unwrap_or_default();
        if !firefox.trim().is_empty() && serde_json::from_str::<Value>(&firefox).is_err() {
            // Rehacerlo borraría lo que otros pusieran en él.
            return Err(Failure::Message(FIREFOX.into()));
        }
        pkexec(&["sh", "-c", SCRIPT, "malus-de-web-filter", "set"], &self.payload(&firefox))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_its_name() {
        assert_eq!(site(" https://www.Ejemplo.com/hola?a#b ").as_deref(), Some("ejemplo.com"));
        assert_eq!(site("sub.ejemplo.com").as_deref(), Some("sub.ejemplo.com"));
        for bad in ["", "ejemplo", "a b.com", "-a.com", "ejemplo..com", "a\".com", "*.com"] {
            assert_eq!(site(bad), None, "{bad}");
        }
    }

    #[test]
    fn what_is_saved_is_read_back() {
        let filter = Filter { access: Access::Only, blocked: vec!["a.com".into()], allowed: vec!["b.org".into(), "c.net".into()] };
        assert_eq!(Filter::parse(&filter.state()), filter);
        assert_eq!(Filter::parse("mode raro\nblock ../x\n"), Filter::default());
        assert_eq!(filter.payload("").lines().count(), 6);
    }

    #[test]
    fn nothing_to_filter_leaves_no_policies() {
        assert_eq!((Filter::default().chromium(), Filter::default().firefox("")), (None, None));
        assert_eq!(Filter::default().payload("").lines().take(2).collect::<Vec<_>>(), ["", ""]);
    }

    #[test]
    fn other_firefox_policies_stay() {
        let known = r#"{"policies":{"DisableTelemetry":true,"WebsiteFilter":{"Block":["x"]},"DNSOverHTTPS":{"Enabled":false}}}"#;
        let off = Filter::default().firefox(known).unwrap();
        assert_eq!(off, json!({"policies":{"DisableTelemetry":true,"DNSOverHTTPS":{"Enabled":false}}}));
        let adults = Filter { access: Access::Adults, blocked: vec!["a.com".into()], ..Default::default() };
        let on = adults.firefox(known).unwrap();
        assert_eq!(on["policies"]["WebsiteFilter"]["Block"], json!(["*://*.a.com/*"]));
        // Al quitarlo se va también el DNS que se puso.
        assert_eq!(Filter::default().firefox(&on.to_string()).unwrap(), json!({"policies":{"DisableTelemetry":true}}));
        assert_eq!(adults.chromium().unwrap()["URLBlocklist"], json!(["a.com"]));
    }
}

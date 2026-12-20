//! Contraseñas vulneradas (fase 4 de ADR 0020, punto 5), con la API de rangos de
//! Have I Been Pwned.
//!
//! **k-anonimato:** de cada contraseña solo salen del equipo los 5 primeros caracteres
//! hexadecimales de su SHA-1. El servicio responde con los ~800 sufijos que empiezan así, y la
//! comparación se hace aquí. Con `Add-Padding: true` la respuesta lleva además entradas falsas
//! (con recuento 0), para que ni su tamaño delate qué prefijo era.
//!
//! La petición la hace `curl` (como el informe de fallos de `malus-de-common`): no hay otro
//! cliente HTTP en el proyecto, y en su línea de órdenes solo va el prefijo.
//!
//! El resultado se guarda en el propio elemento ([`BreachStatus`], dentro del llavero), con el
//! hash que se comprobó: si la contraseña cambia, deja de valer y se vuelve a comprobar.

use crate::model::Item;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::process::Command;

/// Cada cuánto se vuelve a comprobar una contraseña (las filtraciones nuevas llegan sin aviso).
pub const CHECK_INTERVAL_SECS: i64 = 86_400;
const API: &str = "https://api.pwnedpasswords.com/range/";
const TIMEOUT_SECS: &str = "15";

/// Última comprobación de la contraseña de un elemento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BreachStatus {
    pub checked_at: i64,
    /// SHA-1 (hexadecimal en mayúsculas) de la contraseña comprobada.
    pub hash: String,
    pub breached: bool,
}

/// SHA-1 en hexadecimal en mayúsculas, el formato de la API.
pub fn sha1_hex(password: &str) -> String {
    Sha1::digest(password.as_bytes()).iter().map(|b| format!("{b:02X}")).collect()
}

/// ¿Está el `suffix` (35 caracteres) en la respuesta de un rango con recuento mayor que 0?
/// Las líneas son `SUFIJO:RECUENTO`; las de relleno llevan recuento 0.
pub fn in_range(body: &str, suffix: &str) -> bool {
    body.lines().any(|line| {
        let Some((s, count)) = line.trim().split_once(':') else { return false };
        s.eq_ignore_ascii_case(suffix) && count.trim().parse::<u64>().is_ok_and(|n| n > 0)
    })
}

/// Lo que se comprueba de un elemento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub hash: String,
}

/// Elementos que toca comprobar: con contraseña, que cuentan en Seguridad, sin comprobación
/// o con una de otra contraseña o de hace más de un día (`force`: todos).
pub fn due(items: &[Item], now: i64, force: bool) -> Vec<Pending> {
    items
        .iter()
        .filter(|i| !i.password.is_empty() && !i.is_deleted() && !i.is_generated() && !i.is_wifi())
        .filter_map(|i| {
            let hash = sha1_hex(&i.password);
            let fresh = i
                .breach
                .as_ref()
                .is_some_and(|b| b.hash == hash && now - b.checked_at < CHECK_INTERVAL_SECS);
            (force || !fresh).then(|| Pending { id: i.id.clone(), hash })
        })
        .collect()
}

/// De dónde salen los rangos (la red, o datos fijos en las pruebas).
pub trait RangeSource {
    fn range(&self, prefix: &str) -> Result<String, String>;
}

/// La API real, por `curl`.
pub struct Hibp;

impl RangeSource for Hibp {
    fn range(&self, prefix: &str) -> Result<String, String> {
        debug_assert!(prefix.len() == 5 && prefix.chars().all(|c| c.is_ascii_hexdigit()));
        let output = Command::new("curl")
            .args([
                "-sS",
                "--fail",
                "--proto",
                "=https",
                "--max-time",
                TIMEOUT_SECS,
                "-H",
                "Add-Padding: true",
                "-A",
                "malus-passwords",
            ])
            .arg(format!("{API}{prefix}"))
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        String::from_utf8(output.stdout).map_err(|e| e.to_string())
    }
}

/// Comprueba los pendientes, una petición por prefijo distinto. Devuelve, por elemento, el
/// hash comprobado y si está vulnerado. Un prefijo que falla (sin red) deja fuera solo los
/// suyos; si fallan todos, error.
pub fn check(pending: &[Pending], source: &dyn RangeSource) -> Result<Vec<(Pending, bool)>, String> {
    let mut by_prefix: BTreeMap<&str, Vec<&Pending>> = BTreeMap::new();
    for p in pending {
        by_prefix.entry(&p.hash[..5]).or_default().push(p);
    }
    let mut out = Vec::new();
    let mut last_error = None;
    for (prefix, group) in by_prefix {
        match source.range(prefix) {
            Ok(body) => out.extend(group.into_iter().map(|p| (p.clone(), in_range(&body, &p.hash[5..])))),
            Err(e) => last_error = Some(e),
        }
    }
    match last_error {
        Some(e) if out.is_empty() && !pending.is_empty() => Err(e),
        _ => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn sha1_matches_the_api_format() {
        // «password», el ejemplo de la documentación de HIBP.
        assert_eq!(sha1_hex("password"), "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8");
    }

    #[test]
    fn padding_lines_do_not_count() {
        let body = "1E4C9B93F3F0682250B6CF8331B7EE68FD8:9545824\r\nABCDEF0000000000000000000000000000:0\r\n";
        assert!(in_range(body, "1E4C9B93F3F0682250B6CF8331B7EE68FD8"));
        assert!(in_range(body, "1e4c9b93f3f0682250b6cf8331b7ee68fd8"));
        assert!(!in_range(body, "ABCDEF0000000000000000000000000000"));
        assert!(!in_range(body, "0000000000000000000000000000000000F"));
    }

    struct Fake {
        asked: RefCell<Vec<String>>,
    }

    impl RangeSource for Fake {
        fn range(&self, prefix: &str) -> Result<String, String> {
            self.asked.borrow_mut().push(prefix.to_string());
            if prefix == "5BAA6" {
                Ok("1E4C9B93F3F0682250B6CF8331B7EE68FD8:3\n".into())
            } else {
                Ok("0000000000000000000000000000000000A:0\n".into())
            }
        }
    }

    fn item(id: &str, password: &str) -> Item {
        Item { id: id.into(), password: password.into(), ..Default::default() }
    }

    #[test]
    fn only_prefixes_leave_and_each_once() {
        let items = vec![item("a", "password"), item("b", "password"), item("c", "hocpug-9tazzy-Wefzib")];
        let pending = due(&items, 100, false);
        assert_eq!(pending.len(), 3);
        let fake = Fake { asked: RefCell::new(Vec::new()) };
        let result = check(&pending, &fake).unwrap();
        // Dos contraseñas iguales: un solo prefijo pedido por ellas.
        assert_eq!(fake.asked.borrow().len(), 2);
        assert!(fake.asked.borrow().iter().all(|p| p.len() == 5));
        let breached: Vec<&str> = result.iter().filter(|(_, b)| *b).map(|(p, _)| p.id.as_str()).collect();
        assert_eq!(breached, vec!["a", "b"]);
    }

    /// Contra la API real; solo sale el prefijo de «password»: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn real_api_knows_password() {
        let pending = due(&[item("a", "password")], 0, true);
        let result = check(&pending, &Hibp).expect("red");
        assert!(result[0].1);
    }

    #[test]
    fn fresh_checks_are_skipped_until_the_password_changes() {
        let mut checked = item("a", "password");
        checked.breach = Some(BreachStatus { checked_at: 100, hash: sha1_hex("password"), breached: true });
        assert!(due(std::slice::from_ref(&checked), 200, false).is_empty());
        assert_eq!(due(std::slice::from_ref(&checked), 200, true).len(), 1);
        assert_eq!(due(std::slice::from_ref(&checked), 100 + CHECK_INTERVAL_SECS, false).len(), 1);
        checked.password = "otra".into();
        assert_eq!(due(&[checked], 200, false).len(), 1);
        let mut wifi = item("w", "password");
        wifi.kind = crate::model::ItemKind::WiFi;
        assert!(due(&[wifi], 200, false).is_empty());
    }
}

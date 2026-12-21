//! Elementos de Contraseñas.

use serde::{Deserialize, Serialize};

/// Qué es un elemento. Las llaves de acceso llegarán en otra fase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    /// Cuenta con contraseña (puede llevar también código de verificación).
    #[default]
    Password,
    /// Solo un código de verificación.
    Code,
    /// Contraseña propuesta por el generador («Visualización > Contraseñas generadas»), se
    /// haya guardado o no en un elemento. No sale en ninguna categoría ni en Seguridad.
    Generated,
    /// Red Wi-Fi guardada en NetworkManager ([`crate::wifi`]). Solo lectura: nunca se guarda
    /// en el llavero; se lee de nuevo en cada carga y se edita en Ajustes > Wi-Fi.
    #[serde(rename = "wifi")]
    WiFi,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Password => "password",
            ItemKind::Code => "code",
            ItemKind::Generated => "generated",
            ItemKind::WiFi => "wifi",
        }
    }
}

/// Seguridad de una red Wi-Fi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum WifiSecurity {
    #[default]
    Open,
    Wep,
    /// WPA/WPA2 Personal (`wpa-psk`).
    WpaPersonal,
    /// WPA3 Personal (`sae`).
    Wpa3Personal,
    /// Modo mixto: el router acepta WPA2 y WPA3 Personal.
    Wpa2Wpa3Personal,
    /// Abierta con cifrado oportunista (`owe`): sin contraseña.
    Owe,
    /// WPA Enterprise (802.1X): usuario y certificado, no se comparte por QR.
    Enterprise,
}

impl WifiSecurity {
    /// ¿Hace falta contraseña para unirse?
    pub fn needs_password(self) -> bool {
        matches!(self, WifiSecurity::Wep | WifiSecurity::WpaPersonal | WifiSecurity::Wpa3Personal | WifiSecurity::Wpa2Wpa3Personal)
    }
}

/// Datos propios de una red Wi-Fi ([`ItemKind::WiFi`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WifiInfo {
    /// UUID de la conexión en NetworkManager.
    pub uuid: String,
    pub security: WifiSecurity,
    /// Red oculta (no anuncia su nombre).
    pub hidden: bool,
    /// Es la conexión activa ahora mismo (va primera en la lista).
    pub connected: bool,
}

/// Contraseña anterior de un elemento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordChange {
    pub password: String,
    /// Cuándo dejó de usarse.
    pub changed_at: i64,
}

/// Un elemento del llavero. Se guarda entero, como JSON, en el secreto de Secret Service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    pub title: String,
    pub username: String,
    pub urls: Vec<String>,
    pub password: String,
    /// URI `otpauth://totp/…` del código de verificación.
    pub totp: Option<String>,
    pub notes: String,
    pub created: i64,
    pub modified: i64,
    /// En Eliminado desde este momento; se borra del todo a los 30 días.
    pub deleted_at: Option<i64>,
    /// «Ocultar recomendación» en Seguridad.
    pub hidden_warnings: bool,
    pub history: Vec<PasswordChange>,
    /// Última comprobación en Have I Been Pwned ([`crate::breach`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breach: Option<crate::breach::BreachStatus>,
    /// Solo en las redes Wi-Fi.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wifi: Option<WifiInfo>,
}

impl Item {
    pub fn new(kind: ItemKind) -> Self {
        Self { kind, ..Default::default() }
    }

    /// Sobrescribe con ceros los campos secretos del elemento antes de liberarlo (ADR 0024, B13).
    pub fn zeroize_secrets(&mut self) {
        use malus_de_common::pam_auth::zeroize_string;
        zeroize_string(&mut self.password);
        if let Some(ref mut totp) = self.totp {
            zeroize_string(totp);
        }
        self.totp = None;
        zeroize_string(&mut self.notes);
        for change in &mut self.history {
            zeroize_string(&mut change.password);
        }
        self.history.clear();
    }

    /// Contraseña generada (ver [`ItemKind::Generated`]).
    pub fn is_generated(&self) -> bool {
        self.kind == ItemKind::Generated
    }

    /// Red Wi-Fi de NetworkManager (de solo lectura).
    pub fn is_wifi(&self) -> bool {
        self.kind == ItemKind::WiFi
    }

    /// ¿Aparece su contraseña actual en filtraciones conocidas?
    pub fn is_breached(&self) -> bool {
        self.breach.as_ref().is_some_and(|b| b.breached && b.hash == crate::breach::sha1_hex(&self.password))
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// Título visible: el puesto por el usuario o, si falta, el dominio del primer sitio.
    pub fn display_title(&self) -> String {
        if !self.title.trim().is_empty() {
            return self.title.trim().to_string();
        }
        self.urls.first().map(|u| domain_of(u)).unwrap_or_default()
    }

    /// Dominio del primer sitio web (`accounts.example.com`).
    pub fn primary_domain(&self) -> Option<String> {
        self.urls.first().map(|u| domain_of(u)).filter(|d| !d.is_empty())
    }

    /// ¿Coincide con la búsqueda? Busca en título, usuario, sitios y notas, sin mayúsculas.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }
        self.title.to_lowercase().contains(&q)
            || self.username.to_lowercase().contains(&q)
            || self.urls.iter().any(|u| u.to_lowercase().contains(&q))
            || self.notes.to_lowercase().contains(&q)
    }
}

/// `https://www.example.com/login` → `example.com`.
pub fn domain_of(url: &str) -> String {
    let s = url.trim();
    let s = s.split_once("://").map(|(_, rest)| rest).unwrap_or(s);
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = host.split(':').next().unwrap_or("");
    host.trim_start_matches("www.").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_are_extracted() {
        assert_eq!(domain_of("https://www.Example.com/login?x=1"), "example.com");
        assert_eq!(domain_of("accounts.google.com"), "accounts.google.com");
        assert_eq!(domain_of("http://user@host.org:8080/a"), "host.org");
    }

    #[test]
    fn display_title_falls_back_to_domain() {
        let mut item = Item::new(ItemKind::Password);
        item.urls = vec!["https://www.github.com".into()];
        assert_eq!(item.display_title(), "github.com");
        item.title = " GitHub ".into();
        assert_eq!(item.display_title(), "GitHub");
    }

    #[test]
    fn old_json_without_fields_still_loads() {
        let item: Item = serde_json::from_str(r#"{"id":"a","title":"x"}"#).unwrap();
        assert_eq!(item.kind, ItemKind::Password);
        assert!(item.history.is_empty());
    }
}

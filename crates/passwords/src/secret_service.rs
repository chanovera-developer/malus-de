//! Backend sobre el llavero del usuario ([`crate::keyring`]). Cada elemento es un secreto con el
//! esquema `org.malus_de.Passwords`; el valor es el [`Item`] entero en JSON y los atributos repiten
//! lo necesario para buscar.

use crate::keyring::Keyring;
use crate::model::Item;
use crate::vault::{Backend, StoreError};
use std::collections::HashMap;

pub const SCHEMA: &str = "org.malus_de.Passwords";

pub struct SecretServiceBackend(Keyring);

impl SecretServiceBackend {
    /// Abre una sesión con el llavero y lo desbloquea si hace falta.
    pub fn connect() -> Result<Self, StoreError> {
        Keyring::connect(SCHEMA).map(Self)
    }
}

fn attributes(item: &Item) -> HashMap<String, String> {
    let mut a = HashMap::new();
    a.insert("kind".to_string(), item.kind.as_str().to_string());
    a.insert("title".to_string(), item.display_title());
    a.insert("username".to_string(), item.username.clone());
    if let Some(d) = item.primary_domain() {
        a.insert("url".to_string(), d);
    }
    if item.is_deleted() {
        a.insert("deleted".to_string(), "true".to_string());
    }
    a
}

fn label(item: &Item) -> String {
    if item.is_generated() {
        // Se ve en otros gestores del llavero (Seahorse): que se sepa qué es.
        return match item.primary_domain() {
            Some(d) => format!("Contraseñas: contraseña generada ({d})"),
            None => "Contraseñas: contraseña generada".to_string(),
        };
    }
    format!("Contraseñas: {}", item.display_title())
}

impl Backend for SecretServiceBackend {
    fn load_all(&self) -> Result<Vec<Item>, StoreError> {
        let mut items = Vec::new();
        for json in self.0.load_all()? {
            match serde_json::from_slice::<Item>(&json) {
                Ok(item) if !item.id.is_empty() => items.push(item),
                _ => tracing::warn!("hay un secreto de Contraseñas ilegible"),
            }
        }
        Ok(items)
    }

    fn save(&self, item: &Item) -> Result<(), StoreError> {
        let json = serde_json::to_vec(item).map_err(|e| StoreError::Other(e.to_string()))?;
        self.0.save(&item.id, &label(item), attributes(item), &json)
    }

    fn delete(&self, id: &str) -> Result<(), StoreError> {
        self.0.delete(id)
    }
}

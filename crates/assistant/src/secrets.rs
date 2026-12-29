//! Las claves y las sesiones, en el llavero del usuario.

use malus_de_common::assistant::{Failure, Problem, Service};
use passwords_core::keyring::{self, Keyring};
use passwords_core::vault::StoreError;
use std::collections::HashMap;

const ID: &str = "access";

/// Cada servicio tiene su esquema: así se sabe si está guardado sin desbloquear nada.
fn schema(service: Service) -> &'static str {
    match service {
        Service::ClaudeApi => "org.malus.DE.Assistant.ClaudeApi",
        Service::Chatgpt => "org.malus.DE.Assistant.ChatGPT",
        Service::Gemini => "org.malus.DE.Assistant.Gemini",
        _ => "org.malus.DE.Assistant",
    }
}

fn failure(err: StoreError) -> Failure {
    Failure { problem: Problem::Keyring, detail: err.to_string() }
}

pub fn has(service: Service) -> Result<bool, Failure> {
    keyring::count(schema(service)).map(|count| count > 0).map_err(failure)
}

pub fn load(service: Service) -> Result<Option<Vec<u8>>, Failure> {
    if !has(service)? {
        return Ok(None);
    }
    let all = Keyring::connect(schema(service)).and_then(|keyring| keyring.load_all()).map_err(failure)?;
    Ok(all.into_iter().next())
}

pub fn save(service: Service, value: &[u8]) -> Result<(), Failure> {
    let label = format!("Malus DE: {}", service.name());
    Keyring::connect(schema(service))
        .and_then(|keyring| keyring.save(ID, &label, HashMap::new(), value))
        .map_err(failure)
}

pub fn forget(service: Service) -> Result<(), Failure> {
    Keyring::connect(schema(service)).and_then(|keyring| keyring.delete(ID)).map_err(failure)
}

pub fn save_key(service: Service, key: &str) -> Result<(), Failure> {
    save(service, serde_json::json!({ "key": key }).to_string().as_bytes())
}

pub fn key(service: Service) -> Result<String, Failure> {
    let saved = load(service)?.ok_or(Problem::NoKey)?;
    let saved: serde_json::Value = serde_json::from_slice(&saved).unwrap_or_default();
    saved["key"].as_str().map(str::to_string).ok_or(Problem::NoKey.into())
}

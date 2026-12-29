//! Gemini, con una clave de Google AI Studio.

use crate::http::{self, Request};
use crate::{instructions, say_text, secrets, Outcome};
use malus_de_common::assistant::{Ask, Failure, Model, Problem, Service};
use serde_json::{json, Value};

const API: &str = "https://generativelanguage.googleapis.com/v1beta/models";
/// El Flash más reciente, que es el que tiene uso gratuito.
const USUAL: &str = "gemini-flash-latest";
const MAX_TOKENS: u32 = 8192;

fn failure(status: u16, body: &Value) -> Failure {
    let error = &body["error"];
    let invalid_key = error["details"].as_array().is_some_and(|all| all.iter().any(|one| one["reason"] == "API_KEY_INVALID"));
    let problem = if invalid_key { Problem::BadKey } else { http::problem_of(status) };
    Failure { problem, detail: error["message"].as_str().unwrap_or_default().to_string() }
}

fn body(ask: &Ask) -> Value {
    let part = |role: &str, text: &str| json!({ "role": role, "parts": [{ "text": text }] });
    let mut contents: Vec<Value> =
        ask.before.iter().flat_map(|turn| [part("user", &turn.question), part("model", &turn.answer)]).collect();
    contents.push(part("user", &ask.question));
    json!({
        "systemInstruction": { "parts": [{ "text": instructions() }] },
        "contents": contents,
        "generationConfig": { "maxOutputTokens": MAX_TOKENS },
    })
}

/// Lo que dice un evento: su texto y, si es el último, cómo ha acabado.
fn read(event: &Value) -> (String, Option<Outcome>) {
    let candidate = &event["candidates"][0];
    let parts = candidate["content"]["parts"].as_array().map(Vec::as_slice).unwrap_or_default();
    // Lo que piensa viene marcado, y no es la respuesta.
    let text = parts.iter().filter(|part| part["thought"] != true).filter_map(|part| part["text"].as_str()).collect();
    let end = match candidate["finishReason"].as_str() {
        _ if event["promptFeedback"]["blockReason"].is_string() => Some(Err(Problem::Refused.into())),
        None => None,
        Some("STOP") => Some(Ok(false)),
        Some("MAX_TOKENS") => Some(Ok(true)),
        Some("SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => Some(Err(Problem::Refused.into())),
        Some(other) => Some(Err(Failure::other(other))),
    };
    (text, end)
}

pub fn ask(ask: &Ask) -> Outcome {
    let key = secrets::key(Service::Gemini)?;
    let model = if ask.model.is_empty() { USUAL } else { &ask.model };
    let url = format!("{API}/{}:streamGenerateContent?alt=sse", malus_de_common::canopy::url_encode(model));
    let headers = vec![format!("x-goog-api-key: {key}"), "content-type: application/json".into()];
    let mut end = None;
    let response = http::send(&Request { url: &url, headers, body: Some(body(ask).to_string()), timeout: 300 }, |line| {
        if let Some(event) = http::event(line) {
            let (text, last) = read(&event);
            say_text(&text);
            end = last.or(end.take());
        }
        http::is_event_line(line)
    })?;
    if !response.ok() {
        return Err(failure(response.status, &response.json()));
    }
    end.unwrap_or(Err(Problem::Offline.into()))
}

pub fn models(key: &str) -> Result<Vec<Model>, Failure> {
    let url = format!("{API}?pageSize=200");
    let headers = vec![format!("x-goog-api-key: {key}")];
    let response = http::send(&Request { url: &url, headers, body: None, timeout: 20 }, |_| false)?;
    if !response.ok() {
        return Err(failure(response.status, &response.json()));
    }
    Ok(list(&response.json()))
}

/// Los que escriben texto. Hay muchos más: de imagen, de voz, de búsqueda…
fn list(body: &Value) -> Vec<Model> {
    let models = body["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    models
        .iter()
        .filter(|model| model["supportedGenerationMethods"].as_array().is_some_and(|all| all.contains(&"generateContent".into())))
        .filter_map(|model| {
            let id = model["name"].as_str()?.trim_start_matches("models/");
            let other = ["image", "tts", "audio", "live", "embedding", "robotics", "computer", "customtools"];
            if !id.starts_with("gemini-") || other.iter().any(|word| id.contains(word)) {
                return None;
            }
            Some(Model { id: id.to_string(), name: model["displayName"].as_str().unwrap_or(id).to_string() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_comes_without_the_thoughts() {
        let event = json!({"candidates":[{"content":{"parts":[{"text":"hmm","thought":true},{"text":"Hola"}]}}]});
        assert_eq!(read(&event), ("Hola".to_string(), None));
        let last = json!({"candidates":[{"content":{"parts":[{"text":"."}]},"finishReason":"MAX_TOKENS"}]});
        assert_eq!(read(&last), (".".to_string(), Some(Ok(true))));
        let blocked = json!({"promptFeedback":{"blockReason":"SAFETY"}});
        assert_eq!(read(&blocked).1, Some(Err(Problem::Refused.into())));
    }

    #[test]
    fn a_wrong_key_is_told_apart_from_a_wrong_request() {
        // Así contesta de verdad a una clave inventada: un 400, no un 401.
        let body = json!({"error":{"code":400,"message":"API key not valid.","status":"INVALID_ARGUMENT","details":[{"reason":"API_KEY_INVALID"}]}});
        assert_eq!(failure(400, &body).problem, Problem::BadKey);
        assert_eq!(failure(400, &json!({})).problem, Problem::Other);
        assert_eq!(failure(429, &json!({})).problem, Problem::Limit);
    }

    #[test]
    fn only_text_models_are_listed() {
        let model = |name: &str, method: &str| json!({"name": name, "displayName": name, "supportedGenerationMethods": [method]});
        let body = json!({"models": [
            model("models/gemini-x-flash", "generateContent"),
            model("models/gemini-x-flash-image", "generateContent"),
            model("models/embedding-1", "embedContent"),
        ]});
        assert_eq!(list(&body).iter().map(|model| model.id.as_str()).collect::<Vec<_>>(), ["gemini-x-flash"]);
    }
}

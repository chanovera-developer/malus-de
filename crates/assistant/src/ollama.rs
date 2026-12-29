//! Ollama: un modelo que se ejecuta en este equipo.

use crate::http::{self, Request};
use crate::{instructions, say_text, Outcome};
use malus_de_common::assistant::{Ask, Failure, Model, Problem};
use serde_json::{json, Value};

const API: &str = "http://127.0.0.1:11434/api";

fn local(failure: Failure) -> Failure {
    if failure.problem == Problem::Offline { Problem::NotRunning.into() } else { failure }
}

fn body(ask: &Ask, model: &str) -> Value {
    let message = |role: &str, text: &str| json!({ "role": role, "content": text });
    let mut messages = vec![message("system", &instructions())];
    messages.extend(ask.before.iter().flat_map(|turn| [message("user", &turn.question), message("assistant", &turn.answer)]));
    messages.push(message("user", &ask.question));
    json!({ "model": model, "messages": messages, "stream": true })
}

pub fn ask(ask: &Ask) -> Outcome {
    let model = match ask.model.as_str() {
        "" => models()?.into_iter().next().ok_or(Problem::NoModel)?.id,
        model => model.to_string(),
    };
    let mut end = None;
    // La primera pregunta espera a que el modelo se cargue en memoria.
    let request = Request { url: &format!("{API}/chat"), headers: Vec::new(), body: Some(body(ask, &model).to_string()), timeout: 900 };
    let response = http::send(&request, |line| {
        let Ok(event) = serde_json::from_str::<Value>(line) else { return line.is_empty() };
        if let Some(error) = event["error"].as_str() {
            end = Some(Err(Failure::other(error)));
            return false;
        }
        say_text(event["message"]["content"].as_str().unwrap_or_default());
        if event["done"] == true {
            end = Some(Ok(event["done_reason"] == "length"));
        }
        true
    })
    .map_err(local)?;
    if response.status == 404 {
        return Err(Problem::NoModel.into());
    }
    end.unwrap_or(Err(Failure::other(response.body.trim())))
}

pub fn models() -> Result<Vec<Model>, Failure> {
    let request = Request { url: &format!("{API}/tags"), headers: Vec::new(), body: None, timeout: 5 };
    let response = http::send(&request, |_| false).map_err(local)?;
    let body = response.json();
    let models = body["models"].as_array().ok_or(Problem::NotRunning)?;
    let named = models.iter().filter_map(|model| model["name"].as_str());
    Ok(named.map(|name| Model { id: name.to_string(), name: name.trim_end_matches(":latest").to_string() }).collect())
}

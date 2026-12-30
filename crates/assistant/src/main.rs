//! El asistente de Canopy. Pregunta al servicio elegido y escribe la respuesta según llega, línea a línea en
//! JSON; también guarda las claves e inicia sesión cuando lo pide Ajustes.
//!
//! Es un programa aparte para que ni el compositor ni Ajustes tengan las claves ni salgan a internet, y para
//! que cancelar una pregunta sea pararlo. Los mensajes están en [`malus_de_common::assistant`].

mod chatgpt;
mod claude_api;
mod claude_code;
mod gemini;
mod http;
mod ollama;
mod secrets;

use malus_de_common::assistant::{Ask, Failure, Model, Problem, Reply, Service, Setup, MAX_QUESTION, MAX_WRITING};
use serde::Serialize;
use std::io::{Read, Write};
use std::sync::OnceLock;

static CUSTOM_SYSTEM: OnceLock<String> = OnceLock::new();

/// Lo que devuelve cada servicio: si acabó o se quedó a medias.
type Outcome = Result<bool, Failure>;

/// Lo que se le pide a cualquier servicio antes de la pregunta.
pub(crate) fn instructions() -> String {
    if let Some(custom) = CUSTOM_SYSTEM.get() {
        return custom.clone();
    }
    let language = match malus_de_common::i18n::current_language() {
        malus_de_common::i18n::Language::Es => "Spanish",
        malus_de_common::i18n::Language::En => "English",
    };
    let today = std::process::Command::new("date").arg("+%Y-%m-%d").output().ok();
    let today = today.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string()).unwrap_or_default();
    format!(
        "You answer questions typed in the search bar of a Linux desktop, and the answer is shown right there, in a \
         small panel. Answer in the language of the question; if it is not clear, in {language}. Start with the \
         answer itself and keep it short: usually one to four sentences, or a list of a few lines when it is really \
         a list. Write plain text, with no Markdown: no headings, tables, bold or links. Put commands and code on \
         lines of their own. Today is {today}. You cannot see the screen or the files, use the internet, or do \
         anything on the computer; when the answer depends on that, say so in one sentence."
    )
}

/// Escribe un mensaje en su línea. Si ya no hay quien lo lea, no hay nada más que hacer.
fn say(message: &impl Serialize) {
    let line = serde_json::to_string(message).unwrap_or_default();
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

pub(crate) fn say_text(text: &str) {
    if !text.is_empty() {
        say(&Reply::Text(text.to_string()));
    }
}

fn ask(input: &str) -> Outcome {
    let mut ask: Ask = serde_json::from_str(input).map_err(|err| Failure::other(err.to_string()))?;
    let limit = if let Some(sys) = ask.system.take() {
        let _ = CUSTOM_SYSTEM.set(sys);
        MAX_WRITING
    } else {
        MAX_QUESTION
    };
    ask.question = ask.question.chars().take(limit).collect();
    match ask.service {
        Service::Claude => claude_code::ask(&ask),
        Service::ClaudeApi => claude_api::ask(&ask),
        Service::Chatgpt => chatgpt::ask(&ask),
        Service::Gemini => gemini::ask(&ask),
        Service::Ollama => ollama::ask(&ask),
        Service::ClaudeWeb | Service::ChatgptWeb => Err(Failure::other("")),
    }
}

/// Si ya se le puede preguntar. Devuelve el plan de la cuenta, si se sabe.
fn status(service: Service) -> Result<String, Failure> {
    match service {
        Service::Claude => claude_code::status(),
        Service::Chatgpt => secrets::has(service).and_then(|has| has.then(String::new).ok_or(Problem::SignedOut.into())),
        Service::ClaudeApi | Service::Gemini => {
            secrets::has(service).and_then(|has| has.then(String::new).ok_or(Problem::NoKey.into()))
        }
        Service::Ollama => ollama::models().map(|_| String::new()),
        Service::ClaudeWeb | Service::ChatgptWeb => Ok(String::new()),
    }
}

fn models(service: Service) -> Result<Vec<Model>, Failure> {
    match service {
        Service::Claude => Ok(claude_code::models()),
        Service::ClaudeApi => Ok(claude_api::models()),
        Service::Chatgpt => chatgpt::models(),
        Service::Gemini => gemini::models(&secrets::key(service)?),
        Service::Ollama => ollama::models(),
        Service::ClaudeWeb | Service::ChatgptWeb => Ok(Vec::new()),
    }
}

/// Guarda la clave después de probarla, o la quita si viene vacía.
fn set_key(service: Service, key: &str) -> Result<(), Failure> {
    let key = key.trim();
    if service.setup() != Setup::Key {
        return Err(Failure::other(""));
    }
    if key.is_empty() {
        return secrets::forget(service);
    }
    if !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Problem::BadKey.into());
    }
    let tried = match service {
        Service::ClaudeApi => claude_api::check(key),
        _ => gemini::models(key).map(|_| ()),
    };
    match tried {
        // Sin conexión o con el servicio saturado no se sabe, pero la clave puede ser buena.
        Err(failure) if !matches!(failure.problem, Problem::Offline | Problem::Busy | Problem::Limit) => Err(failure),
        _ => secrets::save_key(service, key),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let service = args.get(1).and_then(|id| Service::from_id(id));
    let input = || {
        let mut text = String::new();
        let _ = std::io::stdin().lock().take(4 << 20).read_to_string(&mut text);
        text
    };
    match (args.first().map(String::as_str), service) {
        (Some("ask"), None) => say(&match ask(&input()) {
            Ok(cut) => Reply::Done { cut },
            Err(failure) => Reply::Failed(failure),
        }),
        (Some("status"), Some(service)) => say(&status(service)),
        (Some("models"), Some(service)) => say(&models(service)),
        (Some("key"), Some(service)) => say(&set_key(service, &input())),
        (Some("sign-in"), Some(Service::Claude)) => say(&claude_code::sign_in()),
        (Some("sign-in"), Some(Service::Chatgpt)) => say(&chatgpt::sign_in()),
        (Some("sign-out"), Some(Service::Chatgpt)) => say(&chatgpt::sign_out()),
        _ => {
            eprintln!("uso: malus-de-assistant ask | (status|models|key|sign-in|sign-out) <servicio>");
            std::process::exit(2);
        }
    }
}

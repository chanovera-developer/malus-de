//! Claude con el plan de quien lo usa: se ejecuta su Claude Code, sin tocar, con la sesión que ya tenga. Malus
//! no ve ni guarda nada de esa cuenta; iniciar sesión también lo hace el propio programa.

use crate::{instructions, say_text, Outcome};
use malus_de_common::assistant::{Ask, Failure, Model, Problem, Turn};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const USUAL: &str = "sonnet";

/// La sesión gráfica no siempre tiene en el `PATH` las carpetas del usuario.
fn program() -> Result<PathBuf, Failure> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin"].map(|dir| home.join(dir));
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .chain(own)
        .chain(["/usr/local/bin".into(), "/home/linuxbrew/.linuxbrew/bin".into()])
        .map(|dir| dir.join("claude"))
        .find(|path| path.is_file())
        .ok_or(Problem::NotInstalled.into())
}

fn command() -> Result<Command, Failure> {
    let mut command = Command::new(program()?);
    // Una clave en el entorno tendría preferencia y se cobraría aparte del plan.
    command.env_remove("ANTHROPIC_API_KEY").env_remove("ANTHROPIC_AUTH_TOKEN");
    // Lejos de cualquier proyecto, para que no lea sus instrucciones.
    command.current_dir("/").stderr(Stdio::null());
    Ok(command)
}

/// El plan de la cuenta con la que se ha iniciado sesión.
pub fn status() -> Result<String, Failure> {
    let out = command()?.args(["auth", "status"]).stdin(Stdio::null()).output();
    let out = out.map_err(|err| Failure::other(err.to_string()))?;
    plan(&serde_json::from_slice(&out.stdout).unwrap_or_default())
}

fn plan(status: &Value) -> Result<String, Failure> {
    if status["loggedIn"] != true {
        return Err(Problem::SignedOut.into());
    }
    let plan = status["subscriptionType"].as_str().unwrap_or_default();
    let mut letters = plan.chars();
    Ok(letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default())
}

pub fn models() -> Vec<Model> {
    ["Sonnet", "Opus", "Haiku"].map(|name| Model { id: name.to_lowercase(), name: name.to_string() }).into()
}

/// Abre el inicio de sesión de Claude Code, que sigue en el navegador, y espera a que termine.
pub fn sign_in() -> Result<(), Failure> {
    // Con la entrada abierta: espera ahí un código por si el navegador no puede volver a él.
    let mut child = command()?
        .args(["auth", "login"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|err| Failure::other(err.to_string()))?;
    let _open = child.stdin.take();
    let done = child.wait().is_ok_and(|status| status.success());
    if done && status().is_ok() { Ok(()) } else { Err(Problem::Cancelled.into()) }
}

/// Lo hablado va delante, porque cada pregunta es una conversación nueva para el programa.
fn prompt(before: &[Turn], question: &str) -> String {
    if before.is_empty() {
        return question.to_string();
    }
    let turns: String = before.iter().map(|turn| format!("Question: {}\nYour answer: {}\n\n", turn.question, turn.answer)).collect();
    format!("Earlier in this conversation:\n\n{turns}New question: {question}")
}

/// Lo que cuenta una línea de la salida.
#[derive(Debug, PartialEq)]
enum Line {
    Text(String),
    End(Outcome),
    Problem(Problem),
    Nothing,
}

fn read(line: &str) -> Line {
    let Ok(event) = serde_json::from_str::<Value>(line) else { return Line::Nothing };
    match event["type"].as_str().unwrap_or_default() {
        "stream_event" => match event["event"]["delta"]["text"].as_str() {
            Some(text) if event["event"]["delta"]["type"] == "text_delta" => Line::Text(text.to_string()),
            _ => Line::Nothing,
        },
        "assistant" => match event["error"].as_str() {
            Some("authentication_failed" | "oauth_org_not_allowed") => Line::Problem(Problem::SignedOut),
            Some("rate_limit" | "billing_error") => Line::Problem(Problem::Limit),
            Some("overloaded" | "server_error") => Line::Problem(Problem::Busy),
            Some("model_not_found") => Line::Problem(Problem::NoModel),
            _ => Line::Nothing,
        },
        "rate_limit_event" if event["rate_limit_info"]["status"] == "rejected" => Line::Problem(Problem::Limit),
        "result" => Line::End(match event["stop_reason"].as_str() {
            _ if event["is_error"] == true => Err(Failure::other(event["result"].as_str().unwrap_or_default())),
            Some("refusal") => Err(Problem::Refused.into()),
            reason => Ok(reason == Some("max_tokens")),
        }),
        _ => Line::Nothing,
    }
}

pub fn ask(ask: &Ask) -> Outcome {
    let model = if ask.model.is_empty() { USUAL } else { &ask.model };
    let mut child = command()?
        .args(["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
        // Solo contesta: sin herramientas, sin lo que cada uno le haya añadido y sin dejar rastro.
        .args(["--tools", "", "--safe-mode", "--strict-mcp-config", "--disable-slash-commands", "--no-session-persistence"])
        .args(["--max-turns", "1", "--effort", "low", "--model", model, "--system-prompt", &instructions()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| Failure::other(err.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt(&ask.before, &ask.question).as_bytes());
    }
    let (mut end, mut problem) = (None, None);
    for line in BufReader::new(child.stdout.take().expect("salida de claude")).lines() {
        match line.map(|line| read(&line)).unwrap_or(Line::Nothing) {
            Line::Text(text) => say_text(&text),
            Line::End(outcome) => end = Some(outcome),
            Line::Problem(found) => problem = Some(found),
            Line::Nothing => {}
        }
    }
    let _ = child.wait();
    match end {
        // El motivo llega antes, en su propio mensaje.
        Some(Err(failure)) if failure.problem == Problem::Other => Err(problem.map_or(failure, Failure::from)),
        Some(outcome) => outcome,
        None => Err(problem.map_or(Failure::other(""), Failure::from)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_lines_are_understood() {
        let text = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ola"}}}"#;
        assert_eq!(read(text), Line::Text("ola".into()));
        let thinking = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}}"#;
        assert_eq!(read(thinking), Line::Nothing);
        assert_eq!(read(r#"{"type":"result","is_error":false,"stop_reason":"end_turn","result":"hola"}"#), Line::End(Ok(false)));
        assert_eq!(read(r#"{"type":"result","is_error":true,"result":"boom"}"#), Line::End(Err(Failure::other("boom"))));
        assert_eq!(read(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning"}}"#), Line::Nothing);
        assert_eq!(read(r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#), Line::Problem(Problem::Limit));
        assert_eq!(read("esto no es JSON"), Line::Nothing);
    }

    #[test]
    fn the_plan_is_read_from_its_status() {
        let status = serde_json::json!({"loggedIn": true, "subscriptionType": "pro"});
        assert_eq!(plan(&status), Ok("Pro".to_string()));
        assert_eq!(plan(&serde_json::json!({"loggedIn": false})), Err(Problem::SignedOut.into()));
        assert_eq!(plan(&Value::Null), Err(Problem::SignedOut.into()));
    }

    #[test]
    fn what_was_said_goes_before_the_question() {
        assert_eq!(prompt(&[], "¿Y tú?"), "¿Y tú?");
        let before = [Turn { question: "Hola".into(), answer: "Buenas".into() }];
        let text = prompt(&before, "¿Y tú?");
        assert!(text.contains("Question: Hola\nYour answer: Buenas") && text.ends_with("New question: ¿Y tú?"));
    }
}

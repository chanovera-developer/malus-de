//! Peticiones con `curl`, como en el resto de Malus. Todo, también las claves, le llega por la entrada
//! estándar: en los argumentos lo vería cualquiera que mirase los procesos.

use malus_de_common::assistant::{Failure, Problem};
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

const STATUS: &str = "malus-status:";
/// Lo que se guarda de una respuesta que no viene por partes.
const MAX_BODY: usize = 4 << 20;

pub struct Request<'a> {
    pub url: &'a str,
    pub headers: Vec<String>,
    /// Sin cuerpo es un `GET`.
    pub body: Option<String>,
    /// Segundos para todo.
    pub timeout: u32,
}

pub struct Response {
    pub status: u16,
    /// Lo que no se ha llevado `on_line`.
    pub body: String,
}

impl Response {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_default()
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Un valor entrecomillado de la configuración de `curl`.
fn quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' | '\\' => out.extend(['\\', ch]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn config(request: &Request) -> String {
    // A este equipo se le habla sin cifrar; a los demás, nunca.
    let local = request.url.starts_with("http://127.0.0.1:");
    let mut lines = vec![
        format!("url = {}", quoted(request.url)),
        format!("proto = {}", if local { "\"=http\"" } else { "\"=https\"" }),
        format!("max-time = {}", request.timeout),
        "connect-timeout = 10".to_string(),
        "silent".to_string(),
        "no-buffer".to_string(),
        "user-agent = \"malus-de\"".to_string(),
        format!("write-out = \"\\n{STATUS}%{{http_code}}\\n\""),
    ];
    if local {
        lines.push("noproxy = \"*\"".to_string());
    }
    lines.extend(request.headers.iter().map(|header| format!("header = {}", quoted(header))));
    if let Some(body) = &request.body {
        lines.push(format!("data-raw = {}", quoted(body)));
    }
    lines.join("\n") + "\n"
}

/// Hace la petición y le da cada línea a `on_line`, que devuelve `false` con las que no son suyas.
pub fn send(request: &Request, mut on_line: impl FnMut(&str) -> bool) -> Result<Response, Failure> {
    let mut child = Command::new("curl")
        // Sin el `.curlrc` de cada uno, que cambiaría lo que sale.
        .args(["--disable", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| Failure::other(format!("curl: {err}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(config(request).as_bytes()).map_err(|err| Failure::other(format!("curl: {err}")))?;
    }
    let mut response = Response { status: 0, body: String::new() };
    for line in BufReader::new(child.stdout.take().expect("salida de curl")).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end_matches('\r');
        if let Some(status) = line.strip_prefix(STATUS) {
            response.status = status.parse().unwrap_or(0);
        } else if !on_line(line) && response.body.len() < MAX_BODY {
            response.body.push_str(line);
            response.body.push('\n');
        }
    }
    let finished = child.wait().is_ok_and(|status| status.success());
    // Cortada a la mitad tampoco vale: parecería una respuesta entera.
    if response.status == 0 || (!finished && response.ok()) {
        return Err(Problem::Offline.into());
    }
    Ok(response)
}

/// El JSON de una línea `data:` de un flujo de eventos.
pub fn event(line: &str) -> Option<Value> {
    serde_json::from_str(line.strip_prefix("data:")?.trim()).ok()
}

/// Si es una línea de un flujo de eventos, aunque no traiga nada.
pub fn is_event_line(line: &str) -> bool {
    line.is_empty() || ["data:", "event:", "id:", "retry:", ":"].iter().any(|field| line.starts_with(field))
}

/// Lo que significa el código cuando el servicio no dice nada más concreto.
pub fn problem_of(status: u16) -> Problem {
    match status {
        401 | 403 => Problem::BadKey,
        402 | 429 => Problem::Limit,
        404 => Problem::NoModel,
        500..=599 => Problem::Busy,
        _ => Problem::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_escapes_from_its_line_of_the_config() {
        let request = Request {
            url: "https://example.org/a",
            headers: vec!["x-key: a\"\nurl = \"http://otro".into()],
            body: Some("{\"q\":\"\\\"hola\\n\"}".into()),
            timeout: 9,
        };
        let text = config(&request);
        assert_eq!(text.lines().filter(|line| line.starts_with("url")).count(), 1);
        assert!(text.contains(r#"header = "x-key: a\"\nurl = \"http://otro""#));
        assert!(text.contains(r#"data-raw = "{\"q\":\"\\\"hola\\n\"}""#));
        assert!(text.contains("proto = \"=https\""));
    }

    #[test]
    fn events_are_read_line_by_line() {
        assert_eq!(event("data: {\"a\":1}").unwrap()["a"], 1);
        assert!(event("data: [DONE]").is_none());
        assert!(is_event_line("event: ping") && is_event_line("") && !is_event_line("{\"error\":1}"));
    }
}

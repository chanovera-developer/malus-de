//! ChatGPT con el plan de quien lo usa, mediante «Sign in with ChatGPT» para aplicaciones locales de código
//! abierto (<https://developers.openai.com/siwc/token-sharing-open-source/>). El navegador vuelve a una
//! dirección de este equipo con un código, que se cambia por el acceso; se guarda en el llavero.

use crate::http::{self, Request, Response};
use crate::{instructions, say_text, secrets, Outcome};
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD as BASE64};
use malus_de_common::assistant::{Ask, Failure, Model, Problem, Service};
use malus_de_common::canopy::url_encode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const API: &str = "https://api.openai.com/v1";
/// Con el que se pide la primera vez; OpenAI devuelve el que hay que usar en adelante.
const FIRST_CLIENT: &str = "dynamic_agent_client";
const USE_PLAN: &str = "chatgpt.tokens.use.direct";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// El de los ejemplos. Si está ocupado vale cualquier otro.
const PORT: u16 = 1455;
const CALLBACK: &str = "/auth/callback";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// Lo que hay en el llavero.
#[derive(Default, Serialize, Deserialize)]
struct Session {
    client: String,
    access: String,
    refresh: String,
    /// Segundos desde 1970.
    expires: u64,
}

impl Session {
    fn load() -> Result<Option<Self>, Failure> {
        Ok(secrets::load(Service::Chatgpt)?.and_then(|raw| serde_json::from_slice(&raw).ok()))
    }

    fn save(&self) -> Result<(), Failure> {
        secrets::save(Service::Chatgpt, serde_json::to_string(self).unwrap_or_default().as_bytes())
    }
}

/// Con qué reconoce OpenAI a esta instalación. No da acceso a nada, y se queda al cerrar la sesión.
#[derive(Default, Serialize, Deserialize)]
struct Install {
    host: String,
    #[serde(default)]
    client: String,
}

impl Install {
    fn path() -> Option<std::path::PathBuf> {
        malus_de_common::housekeeping::state_dir().map(|dir| dir.join("assistant-chatgpt.json"))
    }

    fn load() -> Self {
        let saved = Self::path().and_then(|path| std::fs::read(path).ok()).and_then(|raw| serde_json::from_slice::<Self>(&raw).ok());
        saved.filter(|install| !install.host.is_empty()).unwrap_or_else(|| Self { host: uuid(), client: String::new() })
    }

    fn save(&self) -> Result<(), Failure> {
        let raw = serde_json::to_string(self).unwrap_or_default();
        let path = Self::path().ok_or(Failure::other("HOME"))?;
        malus_de_common::config::write_file_atomic_if_changed(&path, &raw)
            .map(|_| ())
            .map_err(|err| Failure::other(err.to_string()))
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).expect("el sistema da números al azar");
    bytes
}

fn uuid() -> String {
    let mut bytes: [u8; 16] = random();
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("urn:uuid:{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", url_encode(value))).collect::<Vec<_>>().join("&")
}

fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<Response, Failure> {
    let headers = vec!["content-type: application/x-www-form-urlencoded".to_string()];
    http::send(&Request { url, headers, body: Some(form(fields)), timeout: 30 }, |_| false)
}

// ---- Inicio de sesión ----------------------------------------------------------------------

/// Los datos de un intento, distintos cada vez.
struct Attempt {
    redirect: String,
    state: String,
    nonce: String,
    verifier: String,
}

impl Attempt {
    fn new(port: u16) -> Self {
        let secret = || BASE64.encode(random::<32>());
        Self { redirect: format!("http://127.0.0.1:{port}{CALLBACK}"), state: secret(), nonce: secret(), verifier: secret() }
    }

    fn url(&self, install: &Install) -> String {
        let challenge = BASE64.encode(Sha256::digest(&self.verifier));
        let client = if install.client.is_empty() { FIRST_CLIENT } else { &install.client };
        let mut fields = vec![
            ("client_id", client),
            ("response_type", "code"),
            ("redirect_uri", &self.redirect),
            ("scope", SCOPE),
            ("resource", API),
            ("state", &self.state),
            ("nonce", &self.nonce),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("ext_agent_host_id", &install.host),
        ];
        if install.client.is_empty() {
            fields.push(("agent_name_hint", "Malus DE"));
        }
        format!("{AUTHORIZE}?{}", form(&fields))
    }

    /// El código y el cliente que trae la vuelta del navegador.
    fn accept(&self, install: &Install, query: &HashMap<String, String>) -> Result<(String, String), Failure> {
        let field = |name: &str| query.get(name).map(String::as_str).unwrap_or_default();
        // Lo primero: sin él no viene de este intento.
        if field("state") != self.state {
            return Err(Failure::other("state"));
        }
        match field("error") {
            "" => {}
            "access_denied" => return Err(Problem::Cancelled.into()),
            error => return Err(Failure::other(error)),
        }
        if !["", ISSUER].contains(&field("iss")) {
            return Err(Failure::other("iss"));
        }
        let client = match (field("client_id"), install.client.as_str()) {
            ("" | FIRST_CLIENT, "") => return Err(Failure::other("client_id")),
            ("", known) => known,
            (new, "") => new,
            (new, known) if new == known => known,
            _ => return Err(Failure::other("client_id")),
        };
        match field("code") {
            "" => Err(Failure::other("code")),
            code => Ok((code.to_string(), client.to_string())),
        }
    }

    /// Comprueba para quién y para qué intento es la identificación. Llega por la conexión cifrada con quien
    /// la emite, así que no hace falta mirar además su firma (OpenID Connect Core, 3.1.3.7).
    fn check_id(&self, client: &str, token: &str) -> bool {
        let claims = token.split('.').nth(1).and_then(|part| BASE64.decode(part).ok());
        let claims: Value = claims.and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
        let for_us = claims["aud"] == client || claims["aud"].as_array().is_some_and(|all| all.contains(&client.into()));
        claims["iss"] == ISSUER && for_us && claims["nonce"] == self.nonce.as_str() && claims["exp"].as_u64().unwrap_or(0) > now()
    }
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok())).flatten();
        match (hex, bytes[at]) {
            (Some(byte), _) => {
                out.push(byte);
                at += 2;
            }
            (None, b'+') => out.push(b' '),
            (None, byte) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Los campos de la petición, si es a la dirección de vuelta.
fn callback(request_line: &str) -> Option<HashMap<String, String>> {
    let target = request_line.strip_prefix("GET ")?.split(' ').next()?;
    let (path, query) = target.split_once('?')?;
    let fields = query.split('&').filter_map(|field| field.split_once('='));
    (path == CALLBACK).then(|| fields.map(|(name, value)| (decode(name), decode(value))).collect())
}

fn answer(mut stream: &TcpStream, status: &str, text: &str) {
    let page = format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content=\"light dark\"><title>Malus DE</title>\
         <body style=\"font:16px system-ui;display:grid;place-items:center;height:90vh;margin:0\"><p>{text}"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n",
        page.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(page.as_bytes()));
}

/// Espera a que el navegador vuelva. Lo que no sea de este intento no lo interrumpe.
fn wait(listener: &TcpListener, attempt: &Attempt, install: &Install) -> Result<(String, String), Failure> {
    use malus_de_common::i18n::t;
    let started = Instant::now();
    listener.set_nonblocking(true).map_err(|err| Failure::other(err.to_string()))?;
    while started.elapsed() < SIGN_IN_TIMEOUT {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(80));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let mut line = String::new();
        let _ = BufReader::new((&stream).take(16 << 10)).read_line(&mut line);
        match callback(&line).filter(|query| query.get("state") == Some(&attempt.state)) {
            Some(query) => {
                let accepted = attempt.accept(install, &query);
                let text = if accepted.is_ok() { "assistant.page_done" } else { "assistant.problem_cancelled" };
                answer(&stream, "200 OK", t(text));
                return accepted;
            }
            None => answer(&stream, "404 Not Found", "404"),
        }
    }
    Err(Problem::Cancelled.into())
}

pub fn sign_in() -> Result<(), Failure> {
    let mut install = Install::load();
    // Antes de pedir nada: si no se pudiera guardar, la próxima vez sería otra instalación.
    install.save()?;
    let listener = TcpListener::bind(("127.0.0.1", PORT)).or_else(|_| TcpListener::bind(("127.0.0.1", 0)));
    let listener = listener.map_err(|err| Failure::other(err.to_string()))?;
    let port = listener.local_addr().map_err(|err| Failure::other(err.to_string()))?.port();
    let attempt = Attempt::new(port);
    Command::new("xdg-open")
        .arg(attempt.url(&install))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| Failure::other(format!("xdg-open: {err}")))?;
    let (code, client) = wait(&listener, &attempt, &install)?;
    install.client = client.clone();
    install.save()?;

    let response = post_form(
        TOKEN,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("code", &code),
            ("code_verifier", &attempt.verifier),
            ("redirect_uri", &attempt.redirect),
            ("resource", API),
        ],
    )?;
    let tokens = response.json();
    if !response.ok() {
        return Err(failure(response.status, &tokens));
    }
    if !attempt.check_id(&client, tokens["id_token"].as_str().unwrap_or_default()) {
        return Err(Failure::other("id_token"));
    }
    // Se puede entrar sin permitir que se use el plan.
    if !tokens["scope"].as_str().unwrap_or_default().split(' ').any(|scope| scope == USE_PLAN) {
        return Err(Problem::NotEligible.into());
    }
    let mut session = Session { client, ..Session::default() };
    session.take(&tokens)?;
    session.save()
}

pub fn sign_out() -> Result<(), Failure> {
    if let Ok(Some(session)) = Session::load() {
        // Si no hay conexión se borra igual de aquí.
        let _ = post_form(REVOKE, &[("token", &session.refresh), ("token_type_hint", "refresh_token"), ("client_id", &session.client)]);
    }
    secrets::forget(Service::Chatgpt)
}

// ---- Uso -----------------------------------------------------------------------------------

fn failure(status: u16, body: &Value) -> Failure {
    let error = &body["error"];
    let code = error["code"].as_str().or(error.as_str()).unwrap_or_default();
    let problem = match code {
        "subscription_sharing_user_not_eligible" => Problem::NotEligible,
        "subscription_sharing_usage_limit_exceeded" => Problem::Limit,
        "subscription_sharing_usage_unavailable" => Problem::Busy,
        // Lo ha desconectado desde los ajustes de ChatGPT, o ha caducado.
        "invalid_grant" | "invalid_client" => Problem::SignedOut,
        _ => match http::problem_of(status) {
            Problem::BadKey if status == 401 => Problem::SignedOut,
            Problem::BadKey => Problem::NotEligible,
            problem => problem,
        },
    };
    let detail = error["message"].as_str().or(body["error_description"].as_str()).unwrap_or(code);
    Failure { problem, detail: detail.to_string() }
}

impl Session {
    fn take(&mut self, tokens: &Value) -> Result<(), Failure> {
        let text = |name: &str| tokens[name].as_str().map(str::to_string);
        self.access = text("access_token").ok_or(Failure::other("access_token"))?;
        // Cada uno sirve una sola vez.
        self.refresh = text("refresh_token").unwrap_or(std::mem::take(&mut self.refresh));
        self.expires = now() + tokens["expires_in"].as_u64().unwrap_or(3600);
        Ok(())
    }
}

/// Un acceso que todavía valga, renovándolo si hace falta.
fn access() -> Result<String, Failure> {
    let fresh = |session: &Session| session.expires > now() + 60;
    let session = Session::load()?.ok_or(Problem::SignedOut)?;
    if fresh(&session) {
        return Ok(session.access);
    }
    // De uno en uno: dos renovaciones a la vez gastarían la misma y se perdería la sesión.
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, Into::into);
    let lock = std::fs::File::create(dir.join("malus-de-assistant.lock"));
    let _lock = lock.and_then(|file| file.lock().map(|()| file)).map_err(|err| Failure::other(err.to_string()))?;
    let mut session = Session::load()?.ok_or(Problem::SignedOut)?;
    if fresh(&session) {
        return Ok(session.access);
    }
    let fields = [("grant_type", "refresh_token"), ("client_id", &session.client), ("refresh_token", &session.refresh), ("resource", API)];
    let response = post_form(TOKEN, &fields)?;
    let tokens = response.json();
    if !response.ok() {
        let failure = failure(response.status, &tokens);
        if failure.problem == Problem::SignedOut {
            let _ = secrets::forget(Service::Chatgpt);
        }
        return Err(failure);
    }
    session.take(&tokens)?;
    session.save()?;
    Ok(session.access)
}

pub fn models() -> Result<Vec<Model>, Failure> {
    let headers = vec![format!("authorization: Bearer {}", access()?)];
    let response = http::send(&Request { url: &format!("{API}/models"), headers, body: None, timeout: 20 }, |_| false)?;
    if !response.ok() {
        return Err(failure(response.status, &response.json()));
    }
    Ok(list(&response.json()))
}

fn list(body: &Value) -> Vec<Model> {
    let models = body["models"].as_array().map(Vec::as_slice).unwrap_or_default();
    models
        .iter()
        .filter(|model| model["visibility"] == "list")
        .filter_map(|model| {
            let id = model["slug"].as_str()?;
            Some(Model { id: id.to_string(), name: model["display_name"].as_str().unwrap_or(id).to_string() })
        })
        .collect()
}

fn body(ask: &Ask, model: &str) -> Value {
    let message = |role: &str, text: &str| json!({ "role": role, "content": text });
    let mut input: Vec<Value> =
        ask.before.iter().flat_map(|turn| [message("user", &turn.question), message("assistant", &turn.answer)]).collect();
    input.push(message("user", &ask.question));
    json!({ "model": model, "instructions": instructions(), "input": input, "store": false, "stream": true })
}

/// Lo que dice un evento: texto, o cómo ha acabado.
fn read(event: &Value) -> (Option<&str>, Option<Outcome>) {
    match event["type"].as_str().unwrap_or_default() {
        "response.output_text.delta" => (event["delta"].as_str(), None),
        "response.refusal.done" => (None, Some(Err(Problem::Refused.into()))),
        "response.completed" => (None, Some(Ok(false))),
        "response.incomplete" => match event["response"]["incomplete_details"]["reason"].as_str() {
            Some("content_filter") => (None, Some(Err(Problem::Refused.into()))),
            _ => (None, Some(Ok(true))),
        },
        "response.failed" => (None, Some(Err(failure(0, &event["response"])))),
        "error" if event["error"].is_object() => (None, Some(Err(failure(0, event)))),
        "error" => (None, Some(Err(failure(0, &json!({ "error": event }))))),
        _ => (None, None),
    }
}

pub fn ask(ask: &Ask) -> Outcome {
    let token = access()?;
    let model = match ask.model.as_str() {
        "" => models()?.into_iter().next().ok_or(Problem::NoModel)?.id,
        model => model.to_string(),
    };
    let headers = vec![format!("authorization: Bearer {token}"), "content-type: application/json".into()];
    let request = Request { url: &format!("{API}/responses"), headers, body: Some(body(ask, &model).to_string()), timeout: 300 };
    let mut end: Option<Outcome> = None;
    let response = http::send(&request, |line| {
        if let Some(event) = http::event(line) {
            let (text, last) = read(&event);
            say_text(text.unwrap_or_default());
            // Tras negarse también dice que ha terminado.
            if end.is_none() {
                end = last;
            }
        }
        http::is_event_line(line)
    })?;
    if !response.ok() {
        return Err(failure(response.status, &response.json()));
    }
    end.unwrap_or(Err(Problem::Offline.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(client: &str) -> Install {
        Install { host: "urn:uuid:prueba".into(), client: client.into() }
    }

    #[test]
    fn the_first_time_asks_for_its_own_client() {
        let attempt = Attempt::new(1455);
        let url = attempt.url(&install(""));
        assert!(url.contains("client_id=dynamic_agent_client") && url.contains("agent_name_hint=Malus%20DE"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback"));
        assert!(!url.contains(&attempt.verifier), "el secreto no va en la dirección");
        let again = attempt.url(&install("oaiapp_1"));
        assert!(again.contains("client_id=oaiapp_1") && !again.contains("agent_name_hint"));
    }

    #[test]
    fn only_the_answer_to_this_attempt_is_accepted() {
        let attempt = Attempt::new(1455);
        let back = |fields: &str| attempt.accept(&install(""), &callback(&format!("GET /auth/callback?{fields} HTTP/1.1")).unwrap());
        let state = &attempt.state;
        assert_eq!(back(&format!("code=a%2Bb&state={state}&client_id=oaiapp_1")), Ok(("a+b".into(), "oaiapp_1".into())));
        assert!(back("code=a&state=otro&client_id=oaiapp_1").is_err());
        assert!(back(&format!("code=a&state={state}&client_id=dynamic_agent_client")).is_err());
        assert!(back(&format!("code=a&state={state}&client_id=oaiapp_1&iss=https%3A%2F%2Fmalo")).is_err());
        assert_eq!(back(&format!("error=access_denied&state={state}")), Err(Problem::Cancelled.into()));
        let query = callback(&format!("GET /auth/callback?code=a&state={state}&client_id=oaiapp_2 HTTP/1.1")).unwrap();
        assert!(attempt.accept(&install("oaiapp_1"), &query).is_err(), "no se cambia de cliente");
        assert!(callback("GET /otra?code=a HTTP/1.1").is_none());
        assert!(callback("POST /auth/callback?code=a HTTP/1.1").is_none());
    }

    #[test]
    fn the_browser_comes_back_to_the_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let attempt = Attempt::new(port);
        let paths = ["/favicon.ico".to_string(), format!("{CALLBACK}?state=otro&code=x"), format!("{CALLBACK}?state={}&code=y&client_id=oaiapp_1", attempt.state)];
        let browser = std::thread::spawn(move || {
            paths.map(|path| {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                write!(stream, "GET {path} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                line.trim().to_string()
            })
        });
        assert_eq!(wait(&listener, &attempt, &install("")), Ok(("y".into(), "oaiapp_1".into())));
        assert_eq!(browser.join().unwrap(), ["HTTP/1.1 404 Not Found", "HTTP/1.1 404 Not Found", "HTTP/1.1 200 OK"]);
    }

    #[test]
    fn the_identification_must_be_for_this_attempt() {
        let attempt = Attempt::new(1455);
        let token = |claims: Value| format!("a.{}.c", BASE64.encode(claims.to_string()));
        let claims = json!({"iss": ISSUER, "aud": ["oaiapp_1"], "nonce": attempt.nonce, "exp": now() + 60});
        assert!(attempt.check_id("oaiapp_1", &token(claims.clone())));
        assert!(!attempt.check_id("oaiapp_2", &token(claims.clone())));
        for (name, wrong) in [("iss", json!("x")), ("nonce", json!("x")), ("exp", json!(now() - 1))] {
            let mut claims = claims.clone();
            claims[name] = wrong;
            assert!(!attempt.check_id("oaiapp_1", &token(claims)), "{name}");
        }
        assert!(!attempt.check_id("oaiapp_1", ""));
    }

    #[test]
    fn its_events_are_understood() {
        assert_eq!(read(&json!({"type":"response.output_text.delta","delta":"Hola"})), (Some("Hola"), None));
        assert_eq!(read(&json!({"type":"response.completed"})).1, Some(Ok(false)));
        let limit = json!({"type":"response.failed","response":{"error":{"code":"subscription_sharing_usage_limit_exceeded","message":"m"}}});
        assert_eq!(read(&limit).1.unwrap().unwrap_err().problem, Problem::Limit);
        let error = json!({"type":"error","code":"subscription_sharing_usage_unavailable","message":"m"});
        assert_eq!(read(&error).1.unwrap().unwrap_err().problem, Problem::Busy);
    }

    #[test]
    fn a_lost_session_is_not_a_wrong_key() {
        assert_eq!(failure(400, &json!({"error":"invalid_grant"})).problem, Problem::SignedOut);
        assert_eq!(failure(401, &json!({"error":{"code":"invalid_api_key"}})).problem, Problem::SignedOut);
        assert_eq!(failure(403, &json!({"error":{"code":"subscription_sharing_user_not_eligible"}})).problem, Problem::NotEligible);
        assert_eq!(failure(503, &Value::Null).problem, Problem::Busy);
    }

    #[test]
    fn hosts_are_valid_uuids() {
        let host = uuid();
        assert_eq!((host.len(), &host[..9], &host[23..24]), (45, "urn:uuid:", "4"));
        assert_ne!(host, uuid());
    }
}

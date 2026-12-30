//! El asistente de Canopy: a qué servicio se pregunta y cómo se habla con `malus-de-assistant`, el
//! programa que guarda las claves y sale a internet. Ni Canopy ni Ajustes hacen ninguna de las dos cosas.

use crate::i18n::{t, tf};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

pub const BINARY: &str = "malus-de-assistant";
/// Lo más largo que se envía en Canopy, en caracteres.
pub const MAX_QUESTION: usize = 4000;
/// Lo más largo que se envía desde las herramientas de escritura de Notas.
pub const MAX_WRITING: usize = 24_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Service {
    /// Con el plan de quien lo usa, a través de su Claude Code.
    #[default]
    Claude,
    ClaudeApi,
    ClaudeWeb,
    Chatgpt,
    ChatgptWeb,
    Gemini,
    Ollama,
}

/// Qué hay que hacer antes de poder preguntar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    SignIn,
    Key,
    /// Basta con que el programa esté en marcha.
    Running,
    Nothing,
}

impl Service {
    pub const ALL: [Self; 7] =
        [Self::Claude, Self::ClaudeApi, Self::ClaudeWeb, Self::Chatgpt, Self::ChatgptWeb, Self::Gemini, Self::Ollama];

    /// Como se escribe en `canopy.toml` y en la línea de órdenes.
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::ClaudeApi => "claude-api",
            Self::ClaudeWeb => "claude-web",
            Self::Chatgpt => "chatgpt",
            Self::ChatgptWeb => "chatgpt-web",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|service| service.id() == id)
    }

    /// A quién se pregunta.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude | Self::ClaudeApi | Self::ClaudeWeb => "Claude",
            Self::Chatgpt | Self::ChatgptWeb => "ChatGPT",
            Self::Gemini => "Gemini",
            Self::Ollama => "Ollama",
        }
    }

    /// El nombre con lo que lo distingue de los demás de la lista.
    pub fn label(self) -> &'static str {
        t(&format!("assistant.label_{}", self.key()))
    }

    /// Qué hace falta para usarlo y qué pasa con lo que se escribe.
    pub fn about(self) -> &'static str {
        t(&format!("assistant.about_{}", self.key()))
    }

    fn key(self) -> String {
        self.id().replace('-', "_")
    }

    pub fn setup(self) -> Setup {
        match self {
            Self::Claude | Self::Chatgpt => Setup::SignIn,
            Self::ClaudeApi | Self::Gemini => Setup::Key,
            Self::Ollama => Setup::Running,
            Self::ClaudeWeb | Self::ChatgptWeb => Setup::Nothing,
        }
    }

    /// Dónde se consigue la clave, se instala el programa o se ve lo gastado del plan.
    pub fn page(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("https://code.claude.com/docs/en/setup"),
            Self::ClaudeApi => Some("https://platform.claude.com/keys/api-keys"),
            Self::Chatgpt => Some("https://chatgpt.com/settings/usage"),
            Self::Gemini => Some("https://aistudio.google.com/api-keys"),
            Self::Ollama => Some("https://ollama.com/download"),
            Self::ClaudeWeb | Self::ChatgptWeb => None,
        }
    }

    /// La dirección que abre la pregunta en el navegador, si este servicio se usa así.
    pub fn web_url(self, question: &str) -> Option<String> {
        let page = match self {
            Self::ClaudeWeb => "https://claude.ai/new?q=",
            Self::ChatgptWeb => "https://chatgpt.com/?q=",
            _ => return None,
        };
        Some(format!("{page}{}", crate::canopy::url_encode(question)))
    }
}

/// Lo que se preguntó antes en la misma conversación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

/// Lo que recibe `malus-de-assistant ask` por la entrada estándar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub service: Service,
    /// Vacío, el de siempre del servicio.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub before: Vec<Turn>,
    pub question: String,
    /// Instrucciones propias (por ejemplo, herramientas de escritura de Notas).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

/// Cada línea que escribe `ask`. La última es `Done` o `Failed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reply {
    Text(String),
    /// `cut`: se quedó a medias por ser demasiado larga.
    Done { cut: bool },
    Failed(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Problem {
    NotInstalled,
    SignedOut,
    NoKey,
    BadKey,
    /// La cuenta no puede usarse desde otras aplicaciones.
    NotEligible,
    Limit,
    Busy,
    Offline,
    Refused,
    NotRunning,
    NoModel,
    /// El llavero no está o no se ha desbloqueado.
    Keyring,
    Cancelled,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub problem: Problem,
    /// Lo que ha dicho el servicio, si añade algo.
    #[serde(default)]
    pub detail: String,
}

impl From<Problem> for Failure {
    fn from(problem: Problem) -> Self {
        Self { problem, detail: String::new() }
    }
}

impl Failure {
    pub fn other(detail: impl Into<String>) -> Self {
        Self { problem: Problem::Other, detail: detail.into() }
    }

    pub fn message(&self, service: Service) -> String {
        let key = match self.problem {
            Problem::NotInstalled => "not_installed",
            Problem::SignedOut => "signed_out",
            Problem::NoKey => "no_key",
            Problem::BadKey => "bad_key",
            Problem::NotEligible => "not_eligible",
            Problem::Limit => "limit",
            Problem::Busy => "busy",
            Problem::Offline => "offline",
            Problem::Refused => "refused",
            Problem::NotRunning => "not_running",
            Problem::NoModel => "no_model",
            Problem::Keyring => "keyring",
            Problem::Cancelled => "cancelled",
            Problem::Other => "other",
        };
        let text = tf(&format!("assistant.problem_{key}"), &[("service", service.name())]);
        // Lo del servicio viene en su idioma: solo cuando no se sabe explicar mejor.
        match self.detail.trim() {
            detail if self.problem == Problem::Other && !detail.is_empty() => format!("{text} {detail}"),
            _ => text,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
}

/// `malus-de-assistant` en marcha. Al soltarlo se para, con todo lo que haya abierto.
pub struct Running(Option<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else { return };
        // Nadie lo ha esperado todavía, así que el número sigue siendo suyo aunque ya haya terminado. No se
        // le puede pedir por las buenas: quien lo inicia puede tener señales bloqueadas, y se heredan.
        if let Ok(group) = i32::try_from(child.id()) {
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
        std::thread::spawn(move || child.wait());
    }
}

/// Inicia `malus-de-assistant` con `args`, en su propio grupo de procesos. Devuelve también su entrada y su
/// salida.
pub fn spawn(args: &[&str]) -> std::io::Result<(Running, ChildStdin, ChildStdout)> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(crate::paths::binary(BINARY))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()?;
    let pipes = child.stdin.take().zip(child.stdout.take()).ok_or(std::io::ErrorKind::BrokenPipe)?;
    Ok((Running(Some(child)), pipes.0, pipes.1))
}

/// Lo que contesta a algo que no es una pregunta.
pub fn answer<T: serde::de::DeserializeOwned>(input: &str, mut stdin: ChildStdin, mut stdout: ChildStdout) -> Result<T, Failure> {
    // Si ya ha terminado, lo dirá su salida.
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    let mut out = Vec::new();
    stdout.read_to_end(&mut out).map_err(|err| Failure::other(err.to_string()))?;
    serde_json::from_slice::<Result<T, Failure>>(&out).unwrap_or_else(|err| Err(Failure::other(err.to_string())))
}

/// Pide algo a `malus-de-assistant` y espera su respuesta. No es para el hilo de la interfaz.
pub fn request<T: serde::de::DeserializeOwned>(args: &[&str], input: &str) -> Result<T, Failure> {
    let (_running, stdin, stdout) = spawn(args).map_err(|err| Failure::other(err.to_string()))?;
    answer(input, stdin, stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_the_ones_written_in_the_config() {
        for service in Service::ALL {
            assert_eq!(Service::from_id(service.id()), Some(service));
            assert_eq!(serde_json::to_string(&service).unwrap(), format!("\"{}\"", service.id()));
            assert_ne!(service.label(), format!("assistant.label_{}", service.key()));
            assert_ne!(service.about(), format!("assistant.about_{}", service.key()));
        }
    }

    #[test]
    fn free_accounts_go_through_the_browser() {
        let url = Service::ClaudeWeb.web_url("¿2+2 & más?").unwrap();
        assert_eq!(url, "https://claude.ai/new?q=%C2%BF2%2B2%20%26%20m%C3%A1s%3F");
        assert_eq!(Service::Claude.web_url("hola"), None);
    }

    #[test]
    fn only_the_unknown_shows_what_the_service_said() {
        let known = Failure { problem: Problem::Limit, detail: "rate_limit".into() };
        assert!(!known.message(Service::Gemini).contains("rate_limit"));
        assert!(known.message(Service::Gemini).contains("Gemini"));
        assert!(Failure::other("boom").message(Service::Gemini).ends_with("boom"));
    }
}

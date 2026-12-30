//! Claude con una clave de API, que se paga por uso. Con la biblioteca oficial.

use crate::{instructions, say_text, secrets, Outcome};
use anthropic::types::beta::messages::{
    BetaEffortLevel, BetaFallbacksParam, BetaMessageParam, BetaOutputConfig, BetaStopReason, MessageCreateParams,
};
use anthropic::types::models::ModelListParams;
use anthropic::{ApiErrorKind, CallError, Client, StreamError};
use malus_de_common::assistant::{Ask, Failure, Model, Problem, Service};

const USUAL: &str = "claude-sonnet-5-6";
const MAX_TOKENS: i64 = 8192;

pub fn models() -> Vec<Model> {
    [("claude-sonnet-5-6", "Sonnet 5.6"), ("claude-opus-5-6", "Opus 5.6"), ("claude-haiku-5-5", "Haiku 5.5")]
        .map(|(id, name)| Model { id: id.into(), name: name.into() })
        .into()
}

fn problem_of(kind: ApiErrorKind) -> Problem {
    match kind {
        ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => Problem::BadKey,
        ApiErrorKind::PaymentRequired | ApiErrorKind::RateLimit => Problem::Limit,
        ApiErrorKind::NotFound => Problem::NoModel,
        ApiErrorKind::InternalServerError
        | ApiErrorKind::ServiceUnavailable
        | ApiErrorKind::GatewayTimeout
        | ApiErrorKind::Overloaded => Problem::Busy,
        _ => Problem::Other,
    }
}

fn failure(err: &CallError) -> Failure {
    let problem = match err {
        CallError::Api(err) => problem_of(err.kind()),
        CallError::Timeout(_) | CallError::Connection(_) => Problem::Offline,
        _ => Problem::Other,
    };
    let detail = match err {
        CallError::Api(err) => err.message().unwrap_or_default().to_string(),
        err => err.to_string(),
    };
    Failure { problem, detail }
}

fn run<T>(work: impl std::future::Future<Output = Result<T, Failure>>) -> Result<T, Failure> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    runtime.map_err(|err| Failure::other(err.to_string()))?.block_on(work)
}

fn params(ask: &Ask) -> MessageCreateParams {
    let model = if ask.model.is_empty() { USUAL } else { &ask.model };
    let mut messages: Vec<BetaMessageParam> = ask
        .before
        .iter()
        .flat_map(|turn| [BetaMessageParam::user(turn.question.as_str()), BetaMessageParam::assistant(turn.answer.as_str())])
        .collect();
    messages.push(BetaMessageParam::user(ask.question.as_str()));
    let params = MessageCreateParams::new(model, messages, MAX_TOKENS)
        .system(instructions())
        .output_config(BetaOutputConfig::new().effort(BetaEffortLevel::Low));
    // Si el modelo prefiere no responder, que lo intente el que Anthropic tenga previsto. Haiku no lo admite.
    if model.starts_with("claude-haiku") {
        params
    } else {
        params.add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default)
    }
}

fn client(key: &str) -> Result<Client, Failure> {
    Client::new(key).map_err(|err| Failure { problem: Problem::BadKey, detail: err.to_string() })
}

pub fn ask(ask: &Ask) -> Outcome {
    let client = client(&secrets::key(Service::ClaudeApi)?)?;
    run(async {
        let call = client.beta().messages().create_stream(params(ask)).accumulate();
        let mut stream = call.await.map_err(|err| failure(&err))?;
        while let Some(event) = stream.try_next().await.map_err(|err| stream_failure(&err))? {
            say_text(event.text_delta().unwrap_or_default());
        }
        let message = stream.final_message().await.map_err(|err| stream_failure(&err))?;
        match message.stop_reason {
            Some(BetaStopReason::Refusal) => Err(Problem::Refused.into()),
            reason => Ok(reason == Some(BetaStopReason::MaxTokens)),
        }
    })
}

fn stream_failure(err: &StreamError) -> Failure {
    let problem = match err {
        StreamError::Event(err) => problem_of(err.kind()),
        StreamError::Timeout(_) | StreamError::Connection(_) => Problem::Offline,
        _ => Problem::Other,
    };
    Failure { problem, detail: err.to_string() }
}

/// Si la clave vale. No gasta nada: solo pide la lista de modelos.
pub fn check(key: &str) -> Result<(), Failure> {
    let client = client(key)?;
    run(async { client.models().list(ModelListParams::new()).await.map(|_| ()).map_err(|err| failure(&err)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use malus_de_common::assistant::Turn;

    fn sent(model: &str) -> serde_json::Value {
        let before = vec![Turn { question: "Hola".into(), answer: "Buenas".into() }];
        let ask = Ask { service: Service::ClaudeApi, model: model.into(), before, question: "¿Y tú?".into(), system: None };
        serde_json::to_value(params(&ask)).unwrap()
    }

    #[test]
    fn the_conversation_is_sent_in_order() {
        let body = sent("");
        assert_eq!(body["model"], USUAL);
        let roles: Vec<_> = body["messages"].as_array().unwrap().iter().map(|message| message["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "user"]);
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["output_config"]["effort"], "low");
        assert!(sent("claude-haiku-5-5").get("fallbacks").is_none());
    }

    #[test]
    fn errors_say_what_to_do() {
        assert_eq!(problem_of(ApiErrorKind::Authentication), Problem::BadKey);
        assert_eq!(problem_of(ApiErrorKind::RateLimit), Problem::Limit);
        assert_eq!(problem_of(ApiErrorKind::Overloaded), Problem::Busy);
    }
}

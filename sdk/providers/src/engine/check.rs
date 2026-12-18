//! `lulu engine check`: point lulu at one server and
//! report what it finds — the engine, each limit with its source, whether
//! the count endpoint answers, and the server's answer to a request over its
//! window — keeping every answer so it can be saved as live fixtures in the
//! layout the adapters' tests read (`tests/fixtures/engines/<engine>/`).
//!
//! The check only reads, apart from one count request and one oversized
//! request with `max_tokens: 1`; it never changes the server's settings.

use std::time::Duration;

use model::{BackendProtocol, Engine, EngineChoice, Limit, LimitSource, ModelError, ModelLimits};
use secrecy::SecretString;
use serde_json::{json, Value};

use super::adapter::{self, Exchange, Server};
use super::{detect_with, gateway, generic, may_probe, remember_detected, remember_engine};

/// How long the check's count and oversized request may take: the server
/// may load the model first, or tokenize the whole prompt before it refuses
/// it. (A turn's own count waits far less; a person runs the check and
/// waits.)
const CHECK_TIMEOUT: Duration = Duration::from_mins(2);

/// Where each engine names its version, and under which field: a native
/// endpoint, read only on a local server.
const VERSION_SOURCES: [(Engine, &str, &str); 4] = [
    (Engine::Ollama, "api/version", "version"),
    (Engine::Vllm, "version", "version"),
    (Engine::Sglang, "server_info", "version"),
    (Engine::LlamaCpp, "props", "build_info"),
];

/// What the check found on one server for one model.
#[derive(Debug)]
pub struct EngineReport {
    /// The server checked (its `base_url`) and the model, as the recording's
    /// sidecars name them.
    pub endpoint: String,
    pub model: String,
    pub engine: Engine,
    /// How the engine was known: detected, named in config, or the official
    /// cloud's own.
    pub how: EngineFound,
    pub version: Option<String>,
    /// The model's limits: the engine adapter's reading, else the generic
    /// reading of the model list; `None` when neither names one.
    pub limits: Option<ModelLimits>,
    pub count: CountCheck,
    pub overflow: OverflowCheck,
    /// Each answer worth keeping, under the fixture name it is saved as.
    pub recorded: Vec<Recorded>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineFound {
    Detected,
    Configured,
    OfficialCloud,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CountCheck {
    /// The engine has no count endpoint lulu uses for this protocol.
    NoEndpoint,
    Counted {
        path: &'static str,
        tokens: usize,
    },
    /// No count: the status the endpoint answered with, `None` when it did
    /// not answer in time.
    Failed {
        path: &'static str,
        status: Option<u16>,
    },
}

/// Why the oversized request is not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NoOverflow {
    #[error("not a local server: lulu sends it no oversized request")]
    NotLocal,
    #[error("a gateway: it would pass an oversized request upstream")]
    Gateway,
    #[error("no window to go over")]
    NoWindow,
    #[error("the window is not one the server enforces")]
    NotEnforced,
}

#[derive(Debug)]
pub enum OverflowCheck {
    /// Not sent, and why.
    Skipped(NoOverflow),
    /// Refused, and how lulu reads the refusal. `words` is the prompt's
    /// length in words, about one token each.
    Rejected {
        words: usize,
        status: u16,
        error: ModelError,
    },
    /// Taken, with the prompt size the server reported, if any: a server
    /// that cuts a prompt silently answers this way.
    Accepted {
        words: usize,
        status: u16,
        prompt_tokens: Option<u64>,
    },
    NoAnswer,
}

/// An answer to save: the exchange, and the fixture file it becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub name: String,
    pub exchange: Exchange,
}

/// The step an exchange belongs to, which decides its fixture name.
#[derive(Clone, Copy)]
enum CheckStage {
    Read,
    Count,
    Overflow,
}

/// Check the server at `base_url` for `model`, speaking `protocol`'s
/// protocol. `choice` is the provider section's `engine`; `official_cloud`
/// says the endpoint is the vendor's own.
pub async fn check_engine(
    protocol: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
    choice: EngineChoice,
    official_cloud: bool,
) -> EngineReport {
    let server = Server::new(protocol, base_url, api_key.into()).recording();
    let local = may_probe(base_url);
    let mut recorded = Vec::new();
    let mut taken = 0;

    let (engine, how) = if let Some(engine) = choice.named() {
        let _ = server.get("v1/models", &[]).await;
        (engine, EngineFound::Configured)
    } else if official_cloud {
        let _ = server.get("v1/models", &[]).await;
        let engine = match protocol {
            BackendProtocol::Anthropic => Engine::Anthropic,
            BackendProtocol::OpenAi => Engine::OpenAi,
        };
        (engine, EngineFound::OfficialCloud)
    } else {
        let engine = detect_with(&server, local).await.unwrap_or(Engine::Generic);
        (engine, EngineFound::Detected)
    };
    if how == EngineFound::Detected {
        remember_detected(protocol, base_url, engine);
    } else {
        remember_engine(protocol, base_url, engine);
    }
    let names = Names::new(engine, protocol);
    let version = version(engine, &server, local).await;
    let adapter_limits = adapter::limits(engine, &server, model, local).await;
    names.take(&server, &mut taken, CheckStage::Read, &mut recorded);
    let limits = adapter_limits.or_else(|| listed_limits(&recorded, model));

    let count = match adapter::count_endpoint(engine, protocol) {
        None => CountCheck::NoEndpoint,
        Some(endpoint) => {
            let answer = server
                .post(endpoint.path, &small_request(model), CHECK_TIMEOUT)
                .await;
            let tokens = answer
                .as_ref()
                .filter(|(status, _, _)| *status == 200)
                .and_then(|(_, _, body)| serde_json::from_str(body).ok())
                .and_then(|body: Value| adapter::counted(&body, endpoint.field));
            match tokens {
                Some(tokens) => CountCheck::Counted {
                    path: endpoint.path,
                    tokens,
                },
                None => CountCheck::Failed {
                    path: endpoint.path,
                    status: answer.map(|(status, _, _)| status),
                },
            }
        }
    };
    names.take(&server, &mut taken, CheckStage::Count, &mut recorded);

    let window = limits.and_then(|limits| limits.window);
    let forwards = gateway::lists_advertised_windows(engine);
    let standing = if !local {
        ServerStanding::Remote
    } else if forwards {
        ServerStanding::Gateway
    } else {
        ServerStanding::Local
    };
    let overflow = match overflow_target(standing, window) {
        Ok(window) => overflow(&server, protocol, model, window).await,
        Err(reason) => OverflowCheck::Skipped(reason),
    };
    names.take(&server, &mut taken, CheckStage::Overflow, &mut recorded);

    EngineReport {
        endpoint: base_url.to_string(),
        model: model.to_string(),
        engine,
        how,
        version,
        limits,
        count,
        overflow,
        recorded,
    }
}

/// The version `engine` names on its own endpoint, on a local server.
async fn version(engine: Engine, server: &Server<'_>, local: bool) -> Option<String> {
    if !local {
        return None;
    }
    let (_, path, field) = VERSION_SOURCES
        .iter()
        .find(|(known, _, _)| *known == engine)?;
    let answer = server.get_json(path, &[]).await?;
    match answer.get(*field)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// The generic reading of the recorded model list, for an engine whose
/// adapter read nothing.
fn listed_limits(recorded: &[Recorded], model: &str) -> Option<ModelLimits> {
    let list = recorded
        .iter()
        .find(|entry| entry.exchange.path == "v1/models")?;
    let models: Value = serde_json::from_str(&list.exchange.body).ok()?;
    let window = generic::parse_model_infos(&models)
        .into_iter()
        .find(|info| info.id == model)?
        .context_window?;
    Some(ModelLimits {
        window: Some(window),
        ..ModelLimits::UNKNOWN
    })
}

/// A one-line request for the count endpoint, the same in both protocols.
fn small_request(model: &str) -> Value {
    json!({ "model": model, "messages": [{ "role": "user", "content": "Say hi." }] })
}

/// Where the checked server is, for the oversized request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServerStanding {
    /// Not on this machine.
    Remote,
    /// On this machine, and a gateway: it would pass the prompt on, perhaps
    /// to a paid upstream.
    Gateway,
    /// On this machine, and answering itself.
    Local,
}

/// The window the oversized request goes over, or why none is sent: only a
/// local server that is not a gateway gets one, and only over a window the
/// server enforces itself.
fn overflow_target(standing: ServerStanding, window: Option<Limit>) -> Result<usize, NoOverflow> {
    match standing {
        ServerStanding::Remote => return Err(NoOverflow::NotLocal),
        ServerStanding::Gateway => return Err(NoOverflow::Gateway),
        ServerStanding::Local => {}
    }
    let window = window.ok_or(NoOverflow::NoWindow)?;
    if window.source != LimitSource::Engine {
        return Err(NoOverflow::NotEnforced);
    }
    Ok(window.tokens)
}

/// Send a prompt of `window + 1` short words (about a token each, plus the
/// template's own) asking for one token back, and read the answer.
async fn overflow(
    server: &Server<'_>,
    protocol: BackendProtocol,
    model: &str,
    window: usize,
) -> OverflowCheck {
    let words = window.saturating_add(1);
    let prompt = "a ".repeat(words);
    let messages = json!([{ "role": "user", "content": prompt }]);
    let (path, body) = match protocol {
        BackendProtocol::Anthropic => (
            "v1/messages",
            json!({ "model": model, "max_tokens": 1, "messages": messages }),
        ),
        BackendProtocol::OpenAi => (
            "v1/chat/completions",
            json!({ "model": model, "max_tokens": 1, "stream": false, "messages": messages }),
        ),
    };
    let Some((status, headers, answer)) = server.post(path, &body, CHECK_TIMEOUT).await else {
        return OverflowCheck::NoAnswer;
    };
    if status >= 400 {
        return OverflowCheck::Rejected {
            words,
            status,
            error: crate::http::classify_http_error(status, &headers, &answer),
        };
    }
    let usage = serde_json::from_str::<Value>(&answer)
        .ok()
        .and_then(|value| value.get("usage").cloned());
    let prompt_tokens = usage.and_then(|usage| {
        usage
            .get("prompt_tokens")
            .or_else(|| usage.get("input_tokens"))
            .and_then(Value::as_u64)
    });
    OverflowCheck::Accepted {
        words,
        status,
        prompt_tokens,
    }
}

/// How a check's answers are named: the fixtures of an engine that speaks
/// both protocols keep the Anthropic answers apart with a `-anthropic`
/// suffix (`count-anthropic.json`, `error-overflow-anthropic.json`), except
/// where the Anthropic protocol is the engine's own (oMLX, the Anthropic
/// cloud).
struct Names {
    /// For the count and the overflow answer, which differ by protocol; every
    /// read answers the same whichever protocol lulu speaks.
    answers: &'static str,
}

impl Names {
    fn new(engine: Engine, protocol: BackendProtocol) -> Self {
        let anthropic_native = matches!(engine, Engine::Omlx | Engine::Anthropic);
        let answers = if protocol == BackendProtocol::Anthropic && !anthropic_native {
            "-anthropic"
        } else {
            ""
        };
        Self { answers }
    }

    /// The suffix for an exchange of `step`.
    fn suffix(&self, step: CheckStage) -> &'static str {
        match step {
            CheckStage::Read => "",
            CheckStage::Count | CheckStage::Overflow => self.answers,
        }
    }

    /// Name the exchanges `server` made since `taken`, for `step`, and keep
    /// the ones worth saving: every answered read, a counted answer, and
    /// the overflow's answer whatever its status. The first answer under a
    /// name wins (llama.cpp's routed `/props` before its bare one).
    fn take(
        &self,
        server: &Server<'_>,
        taken: &mut usize,
        step: CheckStage,
        recorded: &mut Vec<Recorded>,
    ) {
        let exchanges = server.exchanges();
        for exchange in exchanges.into_iter().skip(*taken) {
            *taken += 1;
            let Some(name) = fixture_name(step, &exchange, self.suffix(step)) else {
                continue;
            };
            if recorded.iter().all(|entry| entry.name != name) {
                recorded.push(Recorded { name, exchange });
            }
        }
    }
}

/// The fixture file an exchange is saved as, in the names the adapters'
/// tests use, with `suffix` before the extension; `None` for one not worth
/// saving.
fn fixture_name(step: CheckStage, exchange: &Exchange, suffix: &str) -> Option<String> {
    let stem = match step {
        CheckStage::Read if exchange.status == 200 => {
            let path = exchange.path.split('?').next().unwrap_or_default();
            match path {
                // Ollama's `/api/show` carries the chat template and the
                // model file's local paths: never saved. The trimmed
                // `api-show.json` fixture is kept by hand.
                "api/show" => return None,
                "v1/models" => "models".to_string(),
                "" => "root".to_string(),
                ".well-known/localai.json" => "well-known".to_string(),
                path if path.ends_with("/endpoints") => "endpoints".to_string(),
                path => path.replace(['/', '_'], "-"),
            }
        }
        // vLLM's and SGLang's chat-form `/tokenize` keeps its own name.
        CheckStage::Count if exchange.status == 200 && exchange.path == "tokenize" => {
            "tokenize".to_string()
        }
        CheckStage::Count if exchange.status == 200 => "count".to_string(),
        CheckStage::Overflow if exchange.status >= 400 => "error-overflow".to_string(),
        CheckStage::Overflow => "overflow-accepted".to_string(),
        CheckStage::Read | CheckStage::Count => return None,
    };
    let extension = if serde_json::from_str::<Value>(&exchange.body).is_ok() {
        "json"
    } else {
        "txt"
    };
    Some(format!("{stem}{suffix}.{extension}"))
}

/// The files a recording writes, relative to the fixtures directory: each
/// answer under `<engine>/` and its `.provenance` sidecar (`live`, the
/// engine's version, the request that got it: its URL, status, the model and
/// `date`, the day it was recorded).
#[must_use]
pub fn recording_files(report: &EngineReport, date: &str) -> Vec<(String, String)> {
    recorded_files(
        &report.recorded,
        &RecordedRun {
            engine: report.engine,
            endpoint: &report.endpoint,
            version: report.version.as_deref(),
            model: &report.model,
            date,
            command: "lulu engine check",
        },
    )
}

/// The run a set of recorded answers came from, as their sidecars name it.
pub(crate) struct RecordedRun<'a> {
    pub(crate) engine: Engine,
    /// The endpoint the answers were asked of.
    pub(crate) endpoint: &'a str,
    /// The engine's version, when it said one.
    pub(crate) version: Option<&'a str>,
    pub(crate) model: &'a str,
    /// The day the answers were recorded.
    pub(crate) date: &'a str,
    /// The command that made the recording.
    pub(crate) command: &'a str,
}

/// The files a set of `recorded` answers is saved as (see [`recording_files`]):
/// each under `<engine>/` with its `.provenance` sidecar, which names the
/// `command` of the `run` that made it.
pub(crate) fn recorded_files(
    recorded: &[Recorded],
    run: &RecordedRun<'_>,
) -> Vec<(String, String)> {
    let RecordedRun {
        engine,
        endpoint,
        version,
        model,
        date,
        command,
    } = *run;
    let version = version.unwrap_or("unknown");
    let dir = engine.as_str();
    let root = endpoint
        .trim_end_matches('/')
        .trim_end_matches("/v1")
        .trim_end_matches('/');
    recorded
        .iter()
        .flat_map(|entry| {
            let exchange = &entry.exchange;
            let sidecar = format!(
                "provenance: live ({command})\nversion: {version}\nfrom: {} {root}/{} (HTTP {}), model {model}, on {date}\n",
                exchange.method, exchange.path, exchange.status
            );
            [
                (format!("{dir}/{}", entry.name), entry.exchange.body.clone()),
                (format!("{dir}/{}.provenance", entry.name), sidecar),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests;

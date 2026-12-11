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

#[derive(Debug)]
pub enum OverflowCheck {
    /// Not sent, and why.
    Skipped(&'static str),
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
enum Step {
    Read,
    Count,
    Overflow,
}

/// Check the server at `base_url` for `model`, speaking `provider`'s
/// protocol. `choice` is the provider section's `engine`; `official_cloud`
/// says the endpoint is the vendor's own.
pub async fn check_engine(
    provider: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
    choice: EngineChoice,
    official_cloud: bool,
) -> EngineReport {
    let server = Server::new(provider, base_url, api_key.into()).recording();
    let local = may_probe(base_url);
    let mut recorded = Vec::new();
    let mut taken = 0;

    let (engine, how) = if let Some(engine) = choice.named() {
        let _ = server.get("v1/models", &[]).await;
        (engine, EngineFound::Configured)
    } else if official_cloud {
        let _ = server.get("v1/models", &[]).await;
        let engine = match provider {
            BackendProtocol::Anthropic => Engine::Anthropic,
            BackendProtocol::OpenAi => Engine::OpenAi,
        };
        (engine, EngineFound::OfficialCloud)
    } else {
        let engine = detect_with(&server, local).await.unwrap_or(Engine::Generic);
        (engine, EngineFound::Detected)
    };
    if how == EngineFound::Detected {
        remember_detected(provider, base_url, engine);
    } else {
        remember_engine(provider, base_url, engine);
    }
    let names = Names::new(engine, provider);
    let version = version(engine, &server, local).await;
    let adapter_limits = adapter::limits(engine, &server, model, local).await;
    names.take(&server, &mut taken, Step::Read, &mut recorded);
    let limits = adapter_limits.or_else(|| listed_limits(&recorded, model));

    let count = match adapter::count_endpoint(engine, provider) {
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
    names.take(&server, &mut taken, Step::Count, &mut recorded);

    let window = limits.and_then(|limits| limits.window);
    let forwards = gateway::lists_advertised_windows(engine);
    let overflow = match overflow_target(local, forwards, window) {
        Ok(window) => overflow(&server, provider, model, window).await,
        Err(reason) => OverflowCheck::Skipped(reason),
    };
    names.take(&server, &mut taken, Step::Overflow, &mut recorded);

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

/// The window the oversized request goes over, or why none is sent: only a
/// local server that is not a gateway (`forwards`: it would pass the prompt
/// on, perhaps to a paid upstream) gets one, and only over a window the
/// server enforces itself.
fn overflow_target(
    local: bool,
    forwards: bool,
    window: Option<Limit>,
) -> Result<usize, &'static str> {
    if !local {
        return Err("not a local server: lulu sends it no oversized request");
    }
    if forwards {
        return Err("a gateway: it would pass an oversized request upstream");
    }
    let window = window.ok_or("no window to go over")?;
    if window.source != LimitSource::Engine {
        return Err("the window is not one the server enforces");
    }
    Ok(window.tokens)
}

/// Send a prompt of `window + 1` short words (about a token each, plus the
/// template's own) asking for one token back, and read the answer.
async fn overflow(
    server: &Server<'_>,
    provider: BackendProtocol,
    model: &str,
    window: usize,
) -> OverflowCheck {
    let words = window.saturating_add(1);
    let prompt = "a ".repeat(words);
    let messages = json!([{ "role": "user", "content": prompt }]);
    let (path, body) = match provider {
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
    fn new(engine: Engine, provider: BackendProtocol) -> Self {
        let anthropic_native = matches!(engine, Engine::Omlx | Engine::Anthropic);
        let answers = if provider == BackendProtocol::Anthropic && !anthropic_native {
            "-anthropic"
        } else {
            ""
        };
        Self { answers }
    }

    /// The suffix for an exchange of `step`.
    fn suffix(&self, step: Step) -> &'static str {
        match step {
            Step::Read => "",
            Step::Count | Step::Overflow => self.answers,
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
        step: Step,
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
fn fixture_name(step: Step, exchange: &Exchange, suffix: &str) -> Option<String> {
    let stem = match step {
        Step::Read if exchange.status == 200 => {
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
        Step::Count if exchange.status == 200 && exchange.path == "tokenize" => {
            "tokenize".to_string()
        }
        Step::Count if exchange.status == 200 => "count".to_string(),
        Step::Overflow if exchange.status >= 400 => "error-overflow".to_string(),
        Step::Overflow => "overflow-accepted".to_string(),
        Step::Read | Step::Count => return None,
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
        report.engine,
        &report.endpoint,
        report.version.as_deref(),
        &report.model,
        date,
        "lulu engine check",
    )
}

/// The files a set of `recorded` answers is saved as (see [`recording_files`]):
/// each under `<engine>/` with its `.provenance` sidecar, which names the
/// `command` that made it.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub(crate) fn recorded_files(
    recorded: &[Recorded],
    engine: Engine,
    endpoint: &str,
    version: Option<&str>,
    model: &str,
    date: &str,
    command: &str,
) -> Vec<(String, String)> {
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
mod tests {
    use super::*;

    fn exchange(method: &'static str, path: &str, status: u16, body: &str) -> Exchange {
        Exchange {
            method,
            path: path.to_string(),
            status,
            body: body.to_string(),
        }
    }

    /// Recorded answers are named the way the adapters' fixtures are.
    #[test]
    fn answers_are_named_like_the_fixtures() {
        let name = |step, method, path, status, body| {
            fixture_name(step, &exchange(method, path, status, body), "")
        };
        let read = |path| name(Step::Read, "GET", path, 200, "{}");
        assert_eq!(read("v1/models").as_deref(), Some("models.json"));
        assert_eq!(read("v1/models?limit=1000").as_deref(), Some("models.json"));
        assert_eq!(read("api/ps").as_deref(), Some("api-ps.json"));
        // `/api/show` is read on every Ollama check but never recorded: its
        // live body holds the template and local paths.
        assert_eq!(
            name(Step::Read, "POST", "api/show", 200, "{}"),
            None,
            "a recording must not overwrite the trimmed api-show.json"
        );
        assert_eq!(read("api/v1/models").as_deref(), Some("api-v1-models.json"));
        assert_eq!(read("props?model=m").as_deref(), Some("props.json"));
        assert_eq!(read("server_info").as_deref(), Some("server-info.json"));
        assert_eq!(
            read(".well-known/localai.json").as_deref(),
            Some("well-known.json")
        );
        assert_eq!(
            read("v1/models/openai/gpt-4/endpoints").as_deref(),
            Some("endpoints.json")
        );
        assert_eq!(
            name(Step::Read, "GET", "", 200, "Ollama is running").as_deref(),
            Some("root.txt")
        );
        assert_eq!(name(Step::Read, "GET", "info", 404, ""), None);
        assert_eq!(
            name(Step::Count, "POST", "tokenize", 200, "{}").as_deref(),
            Some("tokenize.json")
        );
        assert_eq!(name(Step::Count, "POST", "tokenize", 500, "{}"), None);
        assert_eq!(
            name(Step::Overflow, "POST", "v1/messages", 400, "{}").as_deref(),
            Some("error-overflow.json")
        );
        assert_eq!(
            name(Step::Overflow, "POST", "v1/chat/completions", 200, "{}").as_deref(),
            Some("overflow-accepted.json")
        );
    }

    #[test]
    fn a_recording_carries_live_provenance() {
        let report = EngineReport {
            endpoint: "http://127.0.0.1:11434/v1".to_string(),
            model: "qwen3".to_string(),
            engine: Engine::Ollama,
            how: EngineFound::Detected,
            version: Some("0.35.0".to_string()),
            limits: None,
            count: CountCheck::NoEndpoint,
            overflow: OverflowCheck::Skipped("test"),
            recorded: vec![Recorded {
                name: "api-ps.json".to_string(),
                exchange: exchange("GET", "api/ps", 200, "{\"models\":[]}"),
            }],
        };
        let files = recording_files(&report, "2026-10-02");
        assert_eq!(
            files,
            vec![
                (
                    "ollama/api-ps.json".to_string(),
                    "{\"models\":[]}".to_string()
                ),
                (
                    "ollama/api-ps.json.provenance".to_string(),
                    "provenance: live (lulu engine check)\nversion: 0.35.0\nfrom: GET http://127.0.0.1:11434/api/ps (HTTP 200), model qwen3, on 2026-10-02\n"
                        .to_string()
                ),
            ]
        );
    }

    /// The whole check over the wire, against a loopback replaying oMLX's
    /// fixtures: what it reports, and a recording the adapter reads the same
    /// way it reads the fixtures.
    #[tokio::test]
    async fn checks_and_records_an_omlx_server() {
        use crate::engine::tier1_tests::fixture;
        let (base, requests) = crate::engine::tier2_tests::serve_with_status(
            vec![
                ("/v1/models", 200, fixture("omlx/models.json")),
                ("/v1/messages/count_tokens", 200, fixture("omlx/count.json")),
                ("/v1/messages", 400, fixture("omlx/error-overflow.json")),
            ],
            "server: uvicorn\r\n",
        )
        .await;
        let model = "NVIDIA-Nemotron-3.5-Lightning-30B-A3B-4bit";
        let key = SecretString::from("k");
        let report = check_engine(
            BackendProtocol::Anthropic,
            &base,
            &key,
            model,
            EngineChoice::Auto,
            false,
        )
        .await;
        assert_eq!(report.engine, Engine::Omlx);
        assert_eq!(report.how, EngineFound::Detected);
        let window = Limit::new(262_144, LimitSource::Engine);
        assert_eq!(report.limits.and_then(|limits| limits.window), Some(window));
        assert_eq!(
            report.count,
            CountCheck::Counted {
                path: "v1/messages/count_tokens",
                tokens: 288
            }
        );
        assert!(
            matches!(
                report.overflow,
                OverflowCheck::Rejected {
                    words: 262_145,
                    status: 400,
                    error: ModelError::ContextOverflow {
                        window: Some(262_144)
                    }
                }
            ),
            "{:?}",
            report.overflow
        );
        // The oversized request asked for one token, with a prompt over the
        // window.
        let sent = requests
            .lock()
            .expect("requests")
            .iter()
            .find(|request| request.starts_with("POST /v1/messages "))
            .cloned()
            .expect("the oversized request");
        let body: Value =
            serde_json::from_str(sent.split_once("\r\n\r\n").map_or("", |(_, body)| body))
                .expect("a JSON body");
        assert_eq!(body["max_tokens"], 1);
        let prompt = body["messages"][0]["content"].as_str().expect("the prompt");
        assert!(prompt.split_whitespace().count() > 262_144);

        let names: Vec<&str> = report
            .recorded
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["models.json", "count.json", "error-overflow.json"]);
        let files: std::collections::HashMap<String, String> =
            recording_files(&report, "2026-10-02").into_iter().collect();
        let recorded = |name: &str| files[&format!("omlx/{name}")].clone();
        assert_eq!(recorded("models.json"), fixture("omlx/models.json"));
        // What the adapter reads from the recording is what it reads from
        // the fixture.
        let models: Value = serde_json::from_str(&recorded("models.json")).expect("JSON");
        assert_eq!(
            adapter::omlx_limits(&models, model),
            Some(ModelLimits::with_window(262_144, LimitSource::Engine))
        );
        let count: Value = serde_json::from_str(&recorded("count.json")).expect("JSON");
        assert_eq!(adapter::counted(&count, "input_tokens"), Some(288));
        assert!(files["omlx/models.json.provenance"].starts_with("provenance: live"));
    }

    /// Only a local server that is not a gateway, with a window it enforces
    /// itself, is sent the oversized request: a gateway could pass it to a
    /// paid upstream, and an advertised window is not the server's limit.
    #[test]
    fn only_a_local_server_with_its_own_window_gets_an_overflow() {
        let engine = Some(Limit::new(8_192, LimitSource::Engine));
        let advertised = Some(Limit::new(8_192, LimitSource::Advertised));
        assert_eq!(overflow_target(true, false, engine), Ok(8_192));
        assert!(overflow_target(true, false, None).is_err());
        assert!(overflow_target(false, false, engine).is_err());
        assert!(overflow_target(true, true, engine).is_err(), "a gateway");
        assert!(overflow_target(true, false, advertised).is_err());
    }

    /// Under the Anthropic protocol, an engine whose own shape is `OpenAI`'s
    /// keeps its count and overflow answers apart with a suffix; oMLX and the
    /// Anthropic cloud, whose own it is, do not. Reads answer the same in
    /// either protocol and keep their names.
    #[test]
    fn anthropic_answers_of_an_openai_shaped_engine_are_named_apart() {
        let count = exchange("POST", "v1/messages/count_tokens", 200, "{}");
        let list = exchange("GET", "v1/models", 200, "{}");
        let suffix = |engine, provider, step| Names::new(engine, provider).suffix(step);
        for engine in [Engine::Vllm, Engine::LlamaCpp] {
            assert_eq!(
                suffix(engine, BackendProtocol::Anthropic, Step::Count),
                "-anthropic"
            );
            assert_eq!(suffix(engine, BackendProtocol::OpenAi, Step::Count), "");
        }
        for engine in [Engine::Omlx, Engine::Anthropic] {
            assert_eq!(suffix(engine, BackendProtocol::Anthropic, Step::Count), "");
        }
        for engine in [Engine::LlamaCpp, Engine::Vllm, Engine::OpenRouter] {
            assert_eq!(
                suffix(engine, BackendProtocol::Anthropic, Step::Read),
                "",
                "{engine:?}"
            );
        }
        assert_eq!(
            fixture_name(Step::Read, &list, "").as_deref(),
            Some("models.json")
        );
        assert_eq!(
            fixture_name(Step::Count, &count, "-anthropic").as_deref(),
            Some("count-anthropic.json")
        );
        let refusal = exchange("POST", "v1/messages", 400, "{}");
        assert_eq!(
            fixture_name(Step::Overflow, &refusal, "-anthropic").as_deref(),
            Some("error-overflow-anthropic.json")
        );
    }
}

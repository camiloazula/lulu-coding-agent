//! The engine behind an endpoint (`docs/design/engines.md`).
//!
//! Engine knowledge lives here and nowhere else: what each server answers,
//! where it keeps its limits, how it words its errors. Each engine is detected
//! from the server's own answers ([`detect`]), once per endpoint, in the
//! background, and cached (the agent's first turn after a load waits up to two
//! seconds for that reading, unless the endpoint is an official cloud); a
//! provider section that names an engine skips detection. Eleven engines have
//! an adapter; any other server is [`Engine::Generic`] and is read by the
//! generic adapter ([`generic`]).

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use model::{BackendProtocol, Engine, EngineChoice};
use secrecy::SecretString;

pub(crate) mod adapter;
pub mod check;
pub(crate) mod cloud;
#[cfg(test)]
mod cloud_thinking_tests;
pub(crate) mod detect;
pub(crate) mod effort_levels;
pub mod effort_sweep;
pub(crate) mod gateway;
pub(crate) mod generic;
pub(crate) mod listed_thinking;
mod profile;
mod settings;
pub(crate) mod thinking;
#[cfg(test)]
mod thinking_wire_tests;
#[cfg(test)]
pub(crate) mod tier1_tests;
#[cfg(test)]
pub(crate) mod tier2_tests;

pub use adapter::Exchange;
pub use effort_levels::{
    clamp, effort_levels_of, listed_effort_levels, seed_listed_effort_levels, seed_ollama_show,
    EffortLevels,
};
pub use profile::engine_profile;
pub use settings::{preset_base_url, serves, window_knob};
pub use thinking::{profile_for, profile_on};
pub(crate) use thinking::{send_failing_soft, write_reasoning, Written};

type EndpointKey = (BackendProtocol, String);

/// The engine each endpoint runs, and whether lulu detected it (rather than
/// config naming it, or the endpoint being the official cloud's).
static ENGINES: OnceLock<RwLock<HashMap<EndpointKey, (Engine, bool)>>> = OnceLock::new();

fn engines() -> &'static RwLock<HashMap<EndpointKey, (Engine, bool)>> {
    ENGINES.get_or_init(|| RwLock::new(HashMap::new()))
}

fn key(provider: BackendProtocol, endpoint: &str) -> EndpointKey {
    (provider, endpoint.trim_end_matches('/').to_string())
}

/// The engine detected for an endpoint from the server's own answers, once
/// detection has run. An engine named in config is not one: switching the
/// config back to `auto` detects again.
#[must_use]
pub fn detected_engine(provider: BackendProtocol, endpoint: &str) -> Option<Engine> {
    engines()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(provider, endpoint)).copied())
        .and_then(|(engine, detected)| detected.then_some(engine))
}

/// The engine an endpoint runs, however it is known: detected, named in
/// config, or the official cloud's. What the adapters go by.
pub(crate) fn known_engine(provider: BackendProtocol, endpoint: &str) -> Option<Engine> {
    engines()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(provider, endpoint)).copied())
        .map(|(engine, _)| engine)
}

/// The effort level to send `model` at `endpoint` for a chosen `level`, from
/// the levels it takes ([`effort_levels::effort_levels_of`], the same answer the
/// frontends offer from): none where they are unsupported or unknown, else the
/// level itself or the nearest one the model takes. `declared` are the levels
/// the person gave the provider.
pub(crate) fn effort_for_wire(
    provider: BackendProtocol,
    endpoint: &str,
    model: &str,
    declared: &[String],
    level: &str,
) -> Option<String> {
    effort_levels::level_for_wire(
        provider,
        endpoint,
        model,
        known_engine(provider, endpoint),
        declared,
        level,
    )
}

/// What a request for `level` puts on the wire for `model` at `endpoint`, and
/// the level below it, from the same answer as [`effort_for_wire`]
/// ([`effort_levels::step_for_wire`]): `None` where no level is sent.
pub(crate) fn effort_step(
    provider: BackendProtocol,
    endpoint: &str,
    model: &str,
    declared: &[String],
    level: &str,
) -> Option<model::EffortStep> {
    effort_levels::step_for_wire(
        provider,
        endpoint,
        model,
        known_engine(provider, endpoint),
        declared,
        level,
    )
}

/// Remember the engine an endpoint runs as named in config or the official
/// cloud's ([`remember_detected`] for one detected).
pub(crate) fn remember_engine(provider: BackendProtocol, endpoint: &str, engine: Engine) {
    remember(provider, endpoint, engine, false);
}

/// Remember the engine detected for an endpoint.
pub(crate) fn remember_detected(provider: BackendProtocol, endpoint: &str, engine: Engine) {
    remember(provider, endpoint, engine, true);
}

/// A session may have read the model list before it knew the engine; a
/// gateway's windows read then were taken as enforced, and are only
/// advertised.
fn remember(provider: BackendProtocol, endpoint: &str, engine: Engine, detected: bool) {
    if let Ok(mut guard) = engines().write() {
        guard.insert(key(provider, endpoint), (engine, detected));
    }
    if gateway::lists_advertised_windows(engine) {
        crate::context_window::relabel_listed_windows(
            provider,
            endpoint,
            model::LimitSource::Advertised,
        );
    }
}

/// Read `model`'s limits from its engine's own endpoint, when the endpoint's
/// engine is known and has an adapter, and remember them for the endpoint.
/// They merge by authority with what is known: a newer reading from the same
/// source replaces the older one, and a window measured from an overflow is
/// never undone by a weaker reading. Returns what was read; `None` leaves the
/// generic reading in place.
pub async fn read_engine_limits(
    provider: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
) -> Option<model::ModelLimits> {
    let engine = known_engine(provider, base_url)?;
    let server =
        adapter::Server::new(provider, base_url, api_key.into()).remembering_thinking(base_url);
    let limits = adapter::limits(engine, &server, model, may_probe(base_url)).await?;
    crate::context_window::remember_limits(provider, base_url, model, limits);
    Some(limits)
}

/// Fields of a request that shape the reply, not the prompt: a count
/// endpoint takes the prompt only, and Anthropic's rejects what it does not
/// know.
const GENERATION_FIELDS: [&str; 12] = [
    "stream",
    "stream_options",
    "max_tokens",
    "max_completion_tokens",
    "temperature",
    "top_p",
    "top_k",
    "stop",
    "stop_sequences",
    "seed",
    "frequency_penalty",
    "presence_penalty",
];

/// Count a whole request with the engine's own tokenizer and chat template,
/// where the endpoint's engine has a count endpoint for `provider`'s
/// protocol (`body` is that protocol's request; the fields that shape only
/// the reply are left out). `None` when it has none or the count fails: the
/// caller keeps its own count.
pub async fn count_request_tokens(
    provider: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    body: &serde_json::Value,
) -> Option<usize> {
    let engine = known_engine(provider, base_url)?;
    let endpoint = adapter::count_endpoint(engine, provider)?;
    let mut body = body.clone();
    if let Some(object) = body.as_object_mut() {
        for field in GENERATION_FIELDS {
            object.remove(field);
        }
    }
    adapter::Server::new(provider, base_url, api_key.into())
        .count(endpoint, &body)
        .await
}

/// Adjust a request for the endpoint's engine before it is sent: `OpenRouter`
/// is told not to compress a prompt that does not fit, so an overflow is an
/// error lulu can see rather than a silent cut.
pub(crate) fn adjust_request(
    provider: BackendProtocol,
    base_url: &str,
    body: &mut serde_json::Value,
) {
    if known_engine(provider, base_url) == Some(Engine::OpenRouter) {
        gateway::openrouter_disable_compression(body);
    }
}

/// Where a window an endpoint's model list names comes from: the engine's
/// own word (`found`, the generic reading's judgement), or only advertised
/// when the endpoint is a gateway whose catalog it is.
pub(crate) fn listed_source(
    provider: BackendProtocol,
    endpoint: &str,
    found: model::LimitSource,
) -> model::LimitSource {
    match known_engine(provider, endpoint) {
        Some(engine)
            if gateway::lists_advertised_windows(engine) && found == model::LimitSource::Engine =>
        {
            model::LimitSource::Advertised
        }
        _ => found,
    }
}

/// Whether lulu may send detection probes to `base_url`: a loopback server,
/// or a private-network one. A public endpoint gets only its model list.
pub(crate) fn may_probe(base_url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_unspecified() || ip.is_link_local()
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            // Loopback, or unique-local (fc00::/7).
            ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00
        }
        Err(_) => {
            let host = host.to_ascii_lowercase();
            host == "localhost"
                || host
                    .rsplit_once('.')
                    .is_some_and(|(_, suffix)| suffix == "local" || suffix == "localhost")
        }
    }
}

/// What the engine of an endpoint is while nothing has been detected: the one
/// config names, or the official cloud's own, remembered at once (it needs no
/// network). Otherwise (config says `auto`) an engine remembered for the
/// endpoint from a named one no longer holds and is dropped: the adapters
/// read the endpoint generically until detection succeeds. A detection is
/// kept. Returns the settled engine, `None` when it is for detection to find.
///
/// This is the one place the cache learns a config's engine, and it runs
/// when a model is built ([`crate::resolver::resolve_model`]), so a model
/// reports (`Model::engine_profile`) the profile a frontend reading config
/// alone shows (`agent::ModelFacts`) from the first request on, not only
/// once the background detection has run (#328).
pub(crate) fn settle_known_engine(
    provider: BackendProtocol,
    endpoint: &str,
    choice: EngineChoice,
    official_cloud: bool,
) -> Option<Engine> {
    let named = choice.named().or_else(|| {
        official_cloud.then_some(match provider {
            BackendProtocol::Anthropic => Engine::Anthropic,
            BackendProtocol::OpenAi => Engine::OpenAi,
        })
    });
    if let Some(engine) = named {
        // Not again when already so: remembering relabels a gateway's windows.
        let held = engines()
            .read()
            .ok()
            .and_then(|guard| guard.get(&key(provider, endpoint)).copied());
        if held != Some((engine, false)) {
            remember_engine(provider, endpoint, engine);
        }
        return Some(engine);
    }
    if let Ok(mut guard) = engines().write() {
        let key = key(provider, endpoint);
        if guard.get(&key).is_some_and(|(_, detected)| !detected) {
            guard.remove(&key);
        }
    }
    None
}

/// The engine an endpoint runs, known or detected now: what config names, the
/// official cloud's own ([`settle_known_engine`]), a cached detection, or a
/// detection made now from the server's model list and, on a local endpoint,
/// a few distinctive probes. Anything that fails leaves the engine `Generic`;
/// callers run it as background work, and the only wait on it is the agent's:
/// the first turn after a load, for two seconds at most.
pub async fn ensure_detected(
    provider: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    choice: EngineChoice,
    official_cloud: bool,
) -> Engine {
    if let Some(engine) = settle_known_engine(provider, base_url, choice, official_cloud) {
        return engine;
    }
    if let Some(engine) = detected_engine(provider, base_url) {
        return engine;
    }
    // A server that did not answer is generic for now but not remembered as
    // such: it may be asleep or not started yet, and the next model switch
    // tries again.
    let Some(engine) = detect_now(provider, base_url, api_key.into()).await else {
        return Engine::Generic;
    };
    tracing::info!(%provider, endpoint = base_url, engine = engine.as_str(), "detected the engine");
    remember_detected(provider, base_url, engine);
    engine
}

/// The engine the server's answers name, `Generic` when it answered but named
/// none, `None` when it did not answer at all or answered its model list with
/// a server error (a server still starting, or a proxy in front of one that
/// is not up).
async fn detect_now(
    provider: BackendProtocol,
    base_url: &str,
    api_key: Option<&SecretString>,
) -> Option<Engine> {
    let server = adapter::Server::new(provider, base_url, api_key);
    detect_with(&server, may_probe(base_url)).await
}

/// Detection through `server`: its model list first, then, on a local
/// server (`local`), the probes.
pub(crate) async fn detect_with(server: &adapter::Server<'_>, local: bool) -> Option<Engine> {
    let (status, headers, body) = server.get("v1/models", &[]).await?;
    if status >= 500 {
        return None;
    }
    if status == 200 {
        if let Ok(models) = serde_json::from_str(&body) {
            if let Some(engine) = detect::from_models(&models, &headers) {
                return Some(engine);
            }
        }
    }
    if !local {
        return Some(Engine::Generic);
    }
    for (path, shape) in detect::PROBES {
        if let Some((status, _, body)) = server.get(path, &[]).await {
            if detect::probe_matches(shape, status, &body) {
                return Some(shape.engine());
            }
        }
    }
    Some(Engine::Generic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &str) -> String {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/engines")
                .join(path),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    /// A loopback server answering each path from `routes` (path → body), and
    /// every other path with `fallback` (LM Studio answers 200 to anything).
    async fn serve_routes(routes: Vec<(&'static str, String)>, fallback: (u16, String)) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind the route server");
        let addr = listener.local_addr().expect("listener addr");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = vec![0_u8; 8 * 1024];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let (status, body) = routes
                    .iter()
                    .find(|(route, _)| *route == path)
                    .map_or(fallback.clone(), |(_, body)| (200, body.clone()));
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1")
    }

    /// Detection over the wire: a model list that names its server settles
    /// it with no probe; one that does not falls to the probes, and only an
    /// answer with the engine's own shape counts, even from a server that
    /// answers 200 to every path.
    #[tokio::test]
    async fn detection_reads_the_model_list_then_the_probes() {
        let key = SecretString::from("k");
        let omlx = serve_routes(
            vec![("/v1/models", fixture("omlx/models.json"))],
            (404, String::new()),
        )
        .await;
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &omlx,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Omlx
        );
        let lm_studio = serve_routes(
            vec![
                ("/v1/models", fixture("lmstudio/models.json")),
                ("/api/v1/models", fixture("lmstudio/api-v1-models.json")),
            ],
            (200, "{\"error\":\"Unexpected endpoint\"}".to_string()),
        )
        .await;
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &lm_studio,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::LmStudio
        );
        // LocalAI has no adapter: probed first, recognised by its well-known
        // document, and left generic rather than taken for Ollama.
        let localai = serve_routes(
            vec![
                ("/v1/models", fixture("generic/localai-models.json")),
                (
                    "/.well-known/localai.json",
                    fixture("generic/localai-well-known.json"),
                ),
                ("/", fixture("ollama/root.txt")),
            ],
            (404, String::new()),
        )
        .await;
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &localai,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Generic,
            "LocalAI answers Ollama's root, and is no Ollama"
        );
        // Ollama with only namespaced models: its root text, probed last.
        let namespaced = serde_json::json!({
            "data": [{ "id": "hf.co/org/model", "object": "model", "owned_by": "org" }]
        })
        .to_string();
        let ollama = serve_routes(
            vec![
                ("/v1/models", namespaced),
                ("/", fixture("ollama/root.txt")),
            ],
            (404, String::new()),
        )
        .await;
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &ollama,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Ollama
        );
    }

    #[test]
    fn probes_go_only_to_local_or_private_endpoints() {
        for url in [
            "http://localhost:8000/v1",
            "http://127.0.0.1:1234",
            "http://[::1]:8080/v1",
            "http://192.168.0.55:11434",
            "http://10.0.0.2:8000/v1",
            "http://172.20.1.3:30000",
            "http://studio.local:1234/v1",
            "http://[fd00::5]:8000/v1",
            "HTTP://LOCALHOST:8000",
        ] {
            assert!(may_probe(url), "{url}");
        }
        for url in [
            "http://[2001:db8::1]:8000/v1",
            "http://10.example.com/v1",
            "http://192.168.example.com/v1",
            "http://127.example.com/v1",
            "https://api.openai.com/v1",
            "https://openrouter.ai/api/v1",
            "http://172.32.0.1:8000",
            "https://example.com/v1",
        ] {
            assert!(!may_probe(url), "{url}");
        }
    }

    /// A named engine skips detection; the official cloud is its provider's
    /// engine; neither sends a request.
    #[tokio::test]
    async fn a_named_engine_or_the_cloud_skips_detection() {
        let key = SecretString::from("k");
        // Nothing listens here: any request would fail and fall to Generic.
        let unreachable = "http://127.0.0.1:9/v1";
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                unreachable,
                &key,
                EngineChoice::Named(Engine::Vllm),
                false
            )
            .await,
            Engine::Vllm
        );
        assert_eq!(
            known_engine(BackendProtocol::OpenAi, unreachable),
            Some(Engine::Vllm)
        );
        assert_eq!(
            ensure_detected(
                BackendProtocol::Anthropic,
                "http://127.0.0.1:9",
                &key,
                EngineChoice::Auto,
                true
            )
            .await,
            Engine::Anthropic
        );
    }

    /// An engine named in config is used, but never reported as detected:
    /// back on `auto`, the endpoint is detected again.
    #[tokio::test]
    async fn a_named_engine_is_not_a_detected_one() {
        let key = SecretString::from("k");
        let omlx = serve_routes(
            vec![("/v1/models", fixture("omlx/models.json"))],
            (404, String::new()),
        )
        .await;
        ensure_detected(
            BackendProtocol::OpenAi,
            &omlx,
            &key,
            EngineChoice::Named(Engine::Ollama),
            false,
        )
        .await;
        assert_eq!(
            known_engine(BackendProtocol::OpenAi, &omlx),
            Some(Engine::Ollama)
        );
        assert_eq!(detected_engine(BackendProtocol::OpenAi, &omlx), None);
        // Back on `auto`, a server that does not answer leaves no engine at
        // all, not the one named before.
        let asleep = "http://127.0.0.1:9/named-then-auto/v1";
        ensure_detected(
            BackendProtocol::OpenAi,
            asleep,
            &key,
            EngineChoice::Named(Engine::Ollama),
            false,
        )
        .await;
        ensure_detected(
            BackendProtocol::OpenAi,
            asleep,
            &key,
            EngineChoice::Auto,
            false,
        )
        .await;
        assert_eq!(known_engine(BackendProtocol::OpenAi, asleep), None);
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &omlx,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Omlx,
            "auto detects again"
        );
        assert_eq!(
            detected_engine(BackendProtocol::OpenAi, &omlx),
            Some(Engine::Omlx)
        );
    }

    /// A server that does not answer is generic for now, and not remembered:
    /// it may start later, and the next model switch tries again.
    #[tokio::test]
    async fn an_unreachable_server_is_generic() {
        let key = SecretString::from("k");
        let endpoint = "http://127.0.0.1:9/unreachable/v1";
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                endpoint,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Generic
        );
        assert_eq!(detected_engine(BackendProtocol::OpenAi, endpoint), None);
    }

    /// A server that answers its model list with a server error is not up
    /// yet: generic for now, not remembered, so a later reading detects it.
    #[tokio::test]
    async fn a_server_error_at_detection_is_not_remembered() {
        let key = SecretString::from("k");
        let endpoint = serve_routes(Vec::new(), (503, String::new())).await;
        assert_eq!(
            ensure_detected(
                BackendProtocol::OpenAi,
                &endpoint,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::Generic
        );
        assert_eq!(detected_engine(BackendProtocol::OpenAi, &endpoint), None);
    }

    /// What config names (or the official cloud is) is known at once; a
    /// detection is kept when config leaves it to detection, a named engine
    /// that config no longer names is dropped.
    #[test]
    fn settling_takes_what_config_says_and_keeps_a_detection() {
        let open_ai = BackendProtocol::OpenAi;
        let detected = "http://settle-detected.test/v1";
        remember_detected(open_ai, detected, Engine::Omlx);
        assert_eq!(
            settle_known_engine(open_ai, detected, EngineChoice::Auto, false),
            None
        );
        assert_eq!(known_engine(open_ai, detected), Some(Engine::Omlx));

        let named = "http://settle-named.test/v1";
        assert_eq!(
            settle_known_engine(open_ai, named, EngineChoice::Named(Engine::Ollama), false),
            Some(Engine::Ollama)
        );
        assert_eq!(known_engine(open_ai, named), Some(Engine::Ollama));
        assert_eq!(
            detected_engine(open_ai, named),
            None,
            "named is no detection"
        );
        assert_eq!(
            settle_known_engine(open_ai, named, EngineChoice::Auto, false),
            None
        );
        assert_eq!(known_engine(open_ai, named), None);

        assert_eq!(
            settle_known_engine(
                BackendProtocol::Anthropic,
                "https://cloud.test",
                EngineChoice::Auto,
                true
            ),
            Some(Engine::Anthropic)
        );
    }
}

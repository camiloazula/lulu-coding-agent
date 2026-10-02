//! The engine behind an endpoint (`docs/design/engines.md`).
//!
//! Engine knowledge lives here and nowhere else: what each server answers,
//! where it keeps its limits, how it words its errors. Each engine is detected
//! from the server's own answers ([`detect`]), once per endpoint, in the
//! background, and cached; a provider section that names an engine skips
//! detection. An engine lulu has no adapter for yet is still named, and is
//! read by the generic adapter ([`generic`]).

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

use model::{Engine, EngineChoice, Provider};
use secrecy::{ExposeSecret, SecretString};

pub(crate) mod adapter;
pub(crate) mod cloud;
pub(crate) mod detect;
pub(crate) mod gateway;
pub(crate) mod generic;
#[cfg(test)]
mod tier1_tests;
#[cfg(test)]
mod tier2_tests;

type EndpointKey = (Provider, String);

static ENGINES: OnceLock<RwLock<HashMap<EndpointKey, Engine>>> = OnceLock::new();

/// How long one detection request may take: detection runs in the
/// background and never holds up a turn.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

fn engines() -> &'static RwLock<HashMap<EndpointKey, Engine>> {
    ENGINES.get_or_init(|| RwLock::new(HashMap::new()))
}

fn key(provider: Provider, endpoint: &str) -> EndpointKey {
    (provider, endpoint.trim_end_matches('/').to_string())
}

/// The engine detected (or configured) for an endpoint, once known.
#[must_use]
pub fn detected_engine(provider: Provider, endpoint: &str) -> Option<Engine> {
    engines()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(provider, endpoint)).copied())
}

/// Remember the engine an endpoint runs, detected or named in config. A
/// session may have read the model list before it knew the engine; a
/// gateway's windows read then were taken as enforced, and are only
/// advertised.
pub(crate) fn remember_engine(provider: Provider, endpoint: &str, engine: Engine) {
    if let Ok(mut guard) = engines().write() {
        guard.insert(key(provider, endpoint), engine);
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
    provider: Provider,
    base_url: &str,
    api_key: &SecretString,
    model: &str,
) -> Option<model::ModelLimits> {
    let engine = detected_engine(provider, base_url)?;
    let server = adapter::Server::new(provider, base_url, api_key);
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
    provider: Provider,
    base_url: &str,
    api_key: &SecretString,
    body: &serde_json::Value,
) -> Option<usize> {
    let engine = detected_engine(provider, base_url)?;
    let endpoint = adapter::count_endpoint(engine, provider)?;
    let mut body = body.clone();
    if let Some(object) = body.as_object_mut() {
        for field in GENERATION_FIELDS {
            object.remove(field);
        }
    }
    adapter::Server::new(provider, base_url, api_key)
        .count(endpoint, &body)
        .await
}

/// Adjust a request for the endpoint's engine before it is sent: `OpenRouter`
/// is told not to compress a prompt that does not fit, so an overflow is an
/// error lulu can see rather than a silent cut.
pub(crate) fn adjust_request(provider: Provider, base_url: &str, body: &mut serde_json::Value) {
    if detected_engine(provider, base_url) == Some(Engine::OpenRouter) {
        gateway::openrouter_disable_compression(body);
    }
}

/// Where a window an endpoint's model list names comes from: the engine's
/// own word (`found`, the generic reading's judgement), or only advertised
/// when the endpoint is a gateway whose catalog it is.
pub(crate) fn listed_source(
    provider: Provider,
    endpoint: &str,
    found: model::LimitSource,
) -> model::LimitSource {
    match detected_engine(provider, endpoint) {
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

/// The engine an endpoint runs, known or detected now: what config names, the
/// official cloud's own, a cached detection, or a detection made now from the
/// server's model list and, on a local endpoint, a few distinctive probes.
/// Anything that fails leaves the engine `Generic`; nothing here blocks a
/// turn (callers run it as background work).
pub async fn ensure_detected(
    provider: Provider,
    base_url: &str,
    api_key: &SecretString,
    choice: EngineChoice,
    official_cloud: bool,
) -> Engine {
    if let Some(engine) = choice.named() {
        remember_engine(provider, base_url, engine);
        return engine;
    }
    if official_cloud {
        let engine = match provider {
            Provider::Anthropic => Engine::Anthropic,
            Provider::OpenAi => Engine::OpenAi,
        };
        remember_engine(provider, base_url, engine);
        return engine;
    }
    if let Some(engine) = detected_engine(provider, base_url) {
        return engine;
    }
    // A server that did not answer is generic for now but not remembered as
    // such: it may be asleep or not started yet, and the next model switch
    // tries again.
    let Some(engine) = detect_now(base_url, api_key).await else {
        return Engine::Generic;
    };
    tracing::info!(%provider, endpoint = base_url, engine = engine.as_str(), "detected the engine");
    remember_engine(provider, base_url, engine);
    engine
}

/// The engine the server's answers name, `Generic` when it answered but named
/// none, `None` when it did not answer at all.
async fn detect_now(base_url: &str, api_key: &SecretString) -> Option<Engine> {
    let client = crate::http::build_client();
    let root = base_url
        .trim_end_matches('/')
        .trim_end_matches("/v1")
        .trim_end_matches('/')
        .to_string();
    let get = |url: String| {
        let request = client
            .get(url)
            .bearer_auth(api_key.expose_secret())
            .timeout(PROBE_TIMEOUT);
        async move {
            let response = request.send().await.ok()?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let body = response.text().await.ok()?;
            Some((status, headers, body))
        }
    };
    let (status, headers, body) = get(format!("{root}/v1/models")).await?;
    if status == 200 {
        if let Ok(models) = serde_json::from_str(&body) {
            if let Some(engine) = detect::from_models(&models, &headers) {
                return Some(engine);
            }
        }
    }
    if !may_probe(base_url) {
        return Some(Engine::Generic);
    }
    for (path, engine) in detect::PROBES {
        if let Some((status, _, body)) = get(format!("{root}/{path}")).await {
            if detect::probe_matches(engine, status, &body) {
                return Some(engine);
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
            ensure_detected(Provider::OpenAi, &omlx, &key, EngineChoice::Auto, false).await,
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
                Provider::OpenAi,
                &lm_studio,
                &key,
                EngineChoice::Auto,
                false
            )
            .await,
            Engine::LmStudio
        );
        // LocalAI: probed first, recognised by its well-known document.
        let localai = serve_routes(
            vec![
                ("/v1/models", fixture("localai/models.json")),
                (
                    "/.well-known/localai.json",
                    fixture("localai/well-known.json"),
                ),
                ("/", fixture("ollama/root.txt")),
            ],
            (404, String::new()),
        )
        .await;
        assert_eq!(
            ensure_detected(Provider::OpenAi, &localai, &key, EngineChoice::Auto, false).await,
            Engine::LocalAi,
            "LocalAI before Ollama, though it answers Ollama's root"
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
            ensure_detected(Provider::OpenAi, &ollama, &key, EngineChoice::Auto, false).await,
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
                Provider::OpenAi,
                unreachable,
                &key,
                EngineChoice::Named(Engine::Vllm),
                false
            )
            .await,
            Engine::Vllm
        );
        assert_eq!(
            detected_engine(Provider::OpenAi, unreachable),
            Some(Engine::Vllm)
        );
        assert_eq!(
            ensure_detected(
                Provider::Anthropic,
                "http://127.0.0.1:9",
                &key,
                EngineChoice::Auto,
                true
            )
            .await,
            Engine::Anthropic
        );
    }

    /// A server that does not answer is generic for now, and not remembered:
    /// it may start later, and the next model switch tries again.
    #[tokio::test]
    async fn an_unreachable_server_is_generic() {
        let key = SecretString::from("k");
        let endpoint = "http://127.0.0.1:9/unreachable/v1";
        assert_eq!(
            ensure_detected(Provider::OpenAi, endpoint, &key, EngineChoice::Auto, false).await,
            Engine::Generic
        );
        assert_eq!(detected_engine(Provider::OpenAi, endpoint), None);
    }
}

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

fn key(protocol: BackendProtocol, endpoint: &str) -> EndpointKey {
    (protocol, endpoint.trim_end_matches('/').to_string())
}

/// The engine detected for an endpoint from the server's own answers, once
/// detection has run. An engine named in config is not one: switching the
/// config back to `auto` detects again.
#[must_use]
pub fn detected_engine(protocol: BackendProtocol, endpoint: &str) -> Option<Engine> {
    engines()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint)).copied())
        .and_then(|(engine, detected)| detected.then_some(engine))
}

/// The engine an endpoint runs, however it is known: detected, named in
/// config, or the official cloud's. What the adapters go by.
pub(crate) fn known_engine(protocol: BackendProtocol, endpoint: &str) -> Option<Engine> {
    engines()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint)).copied())
        .map(|(engine, _)| engine)
}

/// The effort level to send `model` at `endpoint` for a chosen `level`, from
/// the levels it takes ([`effort_levels::effort_levels_of`], the same answer the
/// frontends offer from): none where they are unsupported or unknown, else the
/// level itself or the nearest one the model takes. `declared` are the levels
/// the person gave the provider.
pub(crate) fn effort_for_wire(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    declared: &[String],
    level: &str,
) -> Option<String> {
    effort_levels::level_for_wire(
        protocol,
        endpoint,
        model,
        known_engine(protocol, endpoint),
        declared,
        level,
    )
}

/// What a request for `level` puts on the wire for `model` at `endpoint`, and
/// the level below it, from the same answer as [`effort_for_wire`]
/// ([`effort_levels::step_for_wire`]): `None` where no level is sent.
pub(crate) fn effort_step(
    protocol: BackendProtocol,
    endpoint: &str,
    model: &str,
    declared: &[String],
    level: &str,
) -> Option<model::EffortStep> {
    effort_levels::step_for_wire(
        protocol,
        endpoint,
        model,
        known_engine(protocol, endpoint),
        declared,
        level,
    )
}

/// Remember the engine an endpoint runs as named in config or the official
/// cloud's ([`remember_detected`] for one detected).
pub(crate) fn remember_engine(protocol: BackendProtocol, endpoint: &str, engine: Engine) {
    remember(protocol, endpoint, engine, false);
}

/// Remember the engine detected for an endpoint.
pub(crate) fn remember_detected(protocol: BackendProtocol, endpoint: &str, engine: Engine) {
    remember(protocol, endpoint, engine, true);
}

/// A session may have read the model list before it knew the engine; a
/// gateway's windows read then were taken as enforced, and are only
/// advertised.
fn remember(protocol: BackendProtocol, endpoint: &str, engine: Engine, detected: bool) {
    if let Ok(mut guard) = engines().write() {
        guard.insert(key(protocol, endpoint), (engine, detected));
    }
    if gateway::lists_advertised_windows(engine) {
        crate::context_window::relabel_listed_windows(
            protocol,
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
    protocol: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
) -> Option<model::ModelLimits> {
    let engine = known_engine(protocol, base_url)?;
    let server =
        adapter::Server::new(protocol, base_url, api_key.into()).remembering_thinking(base_url);
    let limits = adapter::limits(engine, &server, model, may_probe(base_url)).await?;
    crate::context_window::remember_limits(protocol, base_url, model, limits);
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
/// where the endpoint's engine has a count endpoint for `protocol`'s
/// protocol (`body` is that protocol's request; the fields that shape only
/// the reply are left out). `None` when it has none or the count fails: the
/// caller keeps its own count.
pub async fn count_request_tokens(
    protocol: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    body: &serde_json::Value,
) -> Option<usize> {
    let engine = known_engine(protocol, base_url)?;
    let endpoint = adapter::count_endpoint(engine, protocol)?;
    let mut body = body.clone();
    if let Some(object) = body.as_object_mut() {
        for field in GENERATION_FIELDS {
            object.remove(field);
        }
    }
    adapter::Server::new(protocol, base_url, api_key.into())
        .count(endpoint, &body)
        .await
}

/// Adjust a request for the endpoint's engine before it is sent: `OpenRouter`
/// is told not to compress a prompt that does not fit, so an overflow is an
/// error lulu can see rather than a silent cut.
pub(crate) fn adjust_request(
    protocol: BackendProtocol,
    base_url: &str,
    body: &mut serde_json::Value,
) {
    if known_engine(protocol, base_url) == Some(Engine::OpenRouter) {
        gateway::openrouter_disable_compression(body);
    }
}

/// Where a window an endpoint's model list names comes from: the engine's
/// own word (`found`, the generic reading's judgement), or only advertised
/// when the endpoint is a gateway whose catalog it is.
pub(crate) fn listed_source(
    protocol: BackendProtocol,
    endpoint: &str,
    found: model::LimitSource,
) -> model::LimitSource {
    match known_engine(protocol, endpoint) {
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
    protocol: BackendProtocol,
    endpoint: &str,
    choice: EngineChoice,
    official_cloud: bool,
) -> Option<Engine> {
    let named = choice.named().or_else(|| {
        official_cloud.then_some(match protocol {
            BackendProtocol::Anthropic => Engine::Anthropic,
            BackendProtocol::OpenAi => Engine::OpenAi,
        })
    });
    if let Some(engine) = named {
        // Not again when already so: remembering relabels a gateway's windows.
        let held = engines()
            .read()
            .ok()
            .and_then(|guard| guard.get(&key(protocol, endpoint)).copied());
        if held != Some((engine, false)) {
            remember_engine(protocol, endpoint, engine);
        }
        return Some(engine);
    }
    if let Ok(mut guard) = engines().write() {
        let key = key(protocol, endpoint);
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
    protocol: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    choice: EngineChoice,
    official_cloud: bool,
) -> Engine {
    if let Some(engine) = settle_known_engine(protocol, base_url, choice, official_cloud) {
        return engine;
    }
    if let Some(engine) = detected_engine(protocol, base_url) {
        return engine;
    }
    // A server that did not answer is generic for now but not remembered as
    // such: it may be asleep or not started yet, and the next model switch
    // tries again.
    let Some(engine) = detect_now(protocol, base_url, api_key.into()).await else {
        return Engine::Generic;
    };
    // The log field stays `provider`: a log label is read outside the code.
    tracing::info!(provider = %protocol, endpoint = base_url, engine = engine.as_str(), "detected the engine");
    remember_detected(protocol, base_url, engine);
    engine
}

/// The engine the server's answers name, `Generic` when it answered but named
/// none, `None` when it did not answer at all or answered its model list with
/// a server error (a server still starting, or a proxy in front of one that
/// is not up).
async fn detect_now(
    protocol: BackendProtocol,
    base_url: &str,
    api_key: Option<&SecretString>,
) -> Option<Engine> {
    let server = adapter::Server::new(protocol, base_url, api_key);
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
mod tests;

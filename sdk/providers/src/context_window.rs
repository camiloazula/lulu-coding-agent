use std::{
    collections::HashMap,
    sync::{OnceLock, RwLock},
};

use model::{BackendProtocol, Limit, LimitSource, ModelLimits};

/// Reject tokenizer sentinels such as `1e30` while leaving room for future
/// million-token models.
pub const MAX_REASONABLE_CONTEXT_WINDOW: u64 = 100_000_000;

/// Accept a context window only if it could plausibly be one.
///
/// Applies to CONFIGURED windows as well as discovered ones. A configured value
/// used to be trusted verbatim, so a typo like `1000000000000000` produced a
/// [`capabilities_core::budget::WindowPlan`] whose every threshold sits beyond
/// any reachable token count — silently disabling auto-compaction, proactive
/// shedding and the pre-flight hard check, with nothing in the UI to show for
/// it. Out-of-range means "unknown" (`None`), which leaves the guards off too
/// but keeps the provider's own overflow response authoritative and lets
/// `/model` settings report a window it did not accept.
#[must_use]
pub fn plausible_context_window(window: usize) -> Option<usize> {
    let n = u64::try_from(window).ok()?;
    (1..=MAX_REASONABLE_CONTEXT_WINDOW)
        .contains(&n)
        .then_some(window)
}

type CacheKey = (BackendProtocol, String, String);

/// What lulu has learned about each endpoint's models: their limits, keyed
/// by provider, endpoint and model id.
static LIMITS: OnceLock<RwLock<HashMap<CacheKey, ModelLimits>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
/// A model an endpoint lists, and the window it named for it, if any, with
/// where that number came from.
pub struct ListedModel {
    pub id: String,
    pub context_window: Option<Limit>,
}

fn cache() -> &'static RwLock<HashMap<CacheKey, ModelLimits>> {
    LIMITS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn normalized_endpoint(endpoint: &str) -> String {
    endpoint.trim_end_matches('/').to_string()
}

fn key(protocol: BackendProtocol, endpoint: &str, model_id: &str) -> CacheKey {
    (
        protocol,
        normalized_endpoint(endpoint),
        model_id.to_string(),
    )
}

/// Remember `limits` for a model, merged with what is already known: each
/// limit keeps the more authoritative source, and a newer value from the same
/// source replaces the older one (a server restarted with another window is
/// learned again). The new limits go first in the merge for that reason.
pub(crate) fn remember_limits(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    limits: ModelLimits,
) {
    if limits == ModelLimits::UNKNOWN {
        return;
    }
    if let Ok(mut guard) = cache().write() {
        let entry = guard
            .entry(key(protocol, endpoint, model_id))
            .or_insert(ModelLimits::UNKNOWN);
        *entry = limits.merged(*entry);
    }
}

/// The windows model lists named as the engine's own, before the endpoint's
/// engine was known: kept so they can be relabelled if it turns out to be a
/// gateway ([`relabel_listed_windows`]).
static LISTED: OnceLock<RwLock<HashMap<CacheKey, usize>>> = OnceLock::new();

fn listed() -> &'static RwLock<HashMap<CacheKey, usize>> {
    LISTED.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Relabel the windows an endpoint's model list named as `source` once the
/// endpoint turns out to be a gateway, each one only while the cache still
/// holds the listed number as the engine's own: a window measured since (an
/// overflow that named another number) is kept.
pub(crate) fn relabel_listed_windows(
    protocol: BackendProtocol,
    endpoint: &str,
    source: LimitSource,
) {
    let endpoint = normalized_endpoint(endpoint);
    let Ok(listed) = listed().read() else {
        return;
    };
    let Ok(mut cache) = cache().write() else {
        return;
    };
    for (listed_key, tokens) in listed.iter() {
        if listed_key.0 != protocol || listed_key.1 != endpoint {
            continue;
        }
        if let Some(entry) = cache.get_mut(listed_key) {
            if entry.window == Some(Limit::new(*tokens, LimitSource::Engine)) {
                entry.window = Some(Limit::new(*tokens, source));
            }
        }
    }
}

/// Remember a window a model list advertised. Discovery reads it as the
/// server's own window (`LimitSource::Engine`); telling a training maximum
/// apart is the engine adapters' job (`docs/design/engines.md`).
pub(crate) fn remember_context_window(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    window: usize,
) {
    if window == 0 {
        return;
    }
    remember_limits(
        protocol,
        endpoint,
        model_id,
        ModelLimits::with_window(window, LimitSource::Engine),
    );
}

/// Remember the windows a model list named. A gateway's list names windows
/// it does not enforce, so once the endpoint is known to be one they are
/// labelled advertised (`engine::listed_source`); before that, each is kept
/// aside to be relabelled when it is ([`relabel_listed_windows`]).
pub(crate) fn remember_model_infos(
    protocol: BackendProtocol,
    endpoint: &str,
    infos: &[ListedModel],
) {
    for info in infos {
        if let Some(window) = info.context_window {
            let source = crate::engine::listed_source(protocol, endpoint, window.source);
            if source == LimitSource::Engine {
                if let Ok(mut listed) = listed().write() {
                    listed.insert(key(protocol, endpoint, &info.id), window.tokens);
                }
            }
            remember_limits(
                protocol,
                endpoint,
                &info.id,
                ModelLimits {
                    window: Some(Limit::new(window.tokens, source)),
                    ..ModelLimits::UNKNOWN
                },
            );
        }
    }
}

/// Everything learned about a model's limits, if anything.
pub(crate) fn cached_limits(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
) -> Option<ModelLimits> {
    cache()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint, model_id)).copied())
}

/// The window learned for a model, if any.
pub(crate) fn cached_context_window(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
) -> Option<usize> {
    cached_limits(protocol, endpoint, model_id)
        .and_then(|limits| limits.window)
        .map(|window| window.tokens)
}

/// A model's limits, by precedence (`docs/design/engines.md`, "`ModelLimits`
/// and `LimitSource`"): what the person configured, then what the endpoint
/// reported, then the official cloud's published facts (`cloud`, `UNKNOWN`
/// for any other endpoint). A configured
/// value has to be plausible, as a discovered one always has.
pub(crate) fn resolve_limits(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    settings: &model::ModelSettings,
    cloud: ModelLimits,
) -> ModelLimits {
    let configured = ModelLimits {
        window: settings
            .context_window
            .and_then(plausible_context_window)
            .map(|tokens| Limit::new(tokens, LimitSource::Configured)),
        input: None,
        // A `max_tokens` of 0 caps nothing: unknown, like a window of 0.
        output_cap: settings
            .max_tokens
            .filter(|tokens| *tokens > 0)
            .and_then(|tokens| usize::try_from(tokens).ok())
            .map(|tokens| Limit::new(tokens, LimitSource::Configured)),
        // A `reasoning_budget` of 0 allows no thinking at all: unset, so the
        // plan's default holds (turning thinking off is `thinking off`).
        reasoning_budget: settings
            .reasoning_budget
            .filter(|tokens| *tokens > 0)
            .map(|tokens| Limit::new(tokens, LimitSource::Configured)),
        training_max: None,
    };
    let discovered = cached_limits(protocol, endpoint, model_id).unwrap_or(ModelLimits::UNKNOWN);
    with_memory_limit(
        configured.merged(discovered).merged(cloud),
        memory_limit(protocol, endpoint, model_id),
    )
}

/// The input limits learned from the server refusing a request for memory
/// ([`model::Model::memory_limit`]), by provider, endpoint and model id. Kept
/// apart from [`LIMITS`]: it caps the input whatever the other sources say,
/// and is forgotten on its own.
static MEMORY: OnceLock<RwLock<HashMap<CacheKey, usize>>> = OnceLock::new();

fn memory() -> &'static RwLock<HashMap<CacheKey, usize>> {
    MEMORY.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Learn (`Some`) or forget (`None`) a model's input limit from a refusal
/// for memory.
pub(crate) fn remember_memory_limit(
    protocol: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    tokens: Option<usize>,
) {
    if let Ok(mut guard) = memory().write() {
        let key = key(protocol, endpoint, model_id);
        match tokens.filter(|tokens| *tokens > 0) {
            Some(tokens) => {
                guard.insert(key, tokens);
            }
            None => {
                guard.remove(&key);
            }
        }
    }
}

fn memory_limit(protocol: BackendProtocol, endpoint: &str, model_id: &str) -> Option<usize> {
    memory()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(protocol, endpoint, model_id)).copied())
}

/// `limits` with a learned memory limit as its input limit, where that is
/// the smaller one.
fn with_memory_limit(limits: ModelLimits, learned: Option<usize>) -> ModelLimits {
    let Some(learned) = learned else {
        return limits;
    };
    if limits.input.is_some_and(|input| input.tokens <= learned) {
        return limits;
    }
    ModelLimits {
        input: Some(Limit::new(learned, LimitSource::Memory)),
        ..limits
    }
}

#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    sync::{OnceLock, RwLock},
};

use model::{BackendProtocol, Limit, LimitSource, ModelLimits};

/// Reject tokenizer sentinels such as `1e30` while leaving room for future
/// million-token models.
pub(crate) const MAX_REASONABLE_CONTEXT_WINDOW: u64 = 100_000_000;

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
pub(crate) fn plausible_context_window(window: usize) -> Option<usize> {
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
pub struct ModelInfo {
    pub id: String,
    pub context_window: Option<Limit>,
}

fn cache() -> &'static RwLock<HashMap<CacheKey, ModelLimits>> {
    LIMITS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn normalized_endpoint(endpoint: &str) -> String {
    endpoint.trim_end_matches('/').to_string()
}

fn key(provider: BackendProtocol, endpoint: &str, model_id: &str) -> CacheKey {
    (
        provider,
        normalized_endpoint(endpoint),
        model_id.to_string(),
    )
}

/// Remember `limits` for a model, merged with what is already known: each
/// limit keeps the more authoritative source, and a newer value from the same
/// source replaces the older one (a server restarted with another window is
/// learned again). The new limits go first in the merge for that reason.
pub(crate) fn remember_limits(
    provider: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    limits: ModelLimits,
) {
    if limits == ModelLimits::UNKNOWN {
        return;
    }
    if let Ok(mut guard) = cache().write() {
        let entry = guard
            .entry(key(provider, endpoint, model_id))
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
    provider: BackendProtocol,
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
        if listed_key.0 != provider || listed_key.1 != endpoint {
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
    provider: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    window: usize,
) {
    if window == 0 {
        return;
    }
    remember_limits(
        provider,
        endpoint,
        model_id,
        ModelLimits::with_window(window, LimitSource::Engine),
    );
}

/// Remember the windows a model list named. A gateway's list names windows
/// it does not enforce, so once the endpoint is known to be one they are
/// labelled advertised (`engine::listed_source`); before that, each is kept
/// aside to be relabelled when it is ([`relabel_listed_windows`]).
pub(crate) fn remember_model_infos(provider: BackendProtocol, endpoint: &str, infos: &[ModelInfo]) {
    for info in infos {
        if let Some(window) = info.context_window {
            let source = crate::engine::listed_source(provider, endpoint, window.source);
            if source == LimitSource::Engine {
                if let Ok(mut listed) = listed().write() {
                    listed.insert(key(provider, endpoint, &info.id), window.tokens);
                }
            }
            remember_limits(
                provider,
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
    provider: BackendProtocol,
    endpoint: &str,
    model_id: &str,
) -> Option<ModelLimits> {
    cache()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(provider, endpoint, model_id)).copied())
}

/// The window learned for a model, if any.
pub(crate) fn cached_context_window(
    provider: BackendProtocol,
    endpoint: &str,
    model_id: &str,
) -> Option<usize> {
    cached_limits(provider, endpoint, model_id)
        .and_then(|limits| limits.window)
        .map(|window| window.tokens)
}

/// A model's limits, by precedence (`docs/design/engines.md`, "`ModelLimits`
/// and `LimitSource`"): what the person configured, then what the endpoint
/// reported, then the official cloud's published facts (`cloud`, `UNKNOWN`
/// for any other endpoint). A configured
/// value has to be plausible, as a discovered one always has.
pub(crate) fn resolve_limits(
    provider: BackendProtocol,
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
    let discovered = cached_limits(provider, endpoint, model_id).unwrap_or(ModelLimits::UNKNOWN);
    with_memory_limit(
        configured.merged(discovered).merged(cloud),
        memory_limit(provider, endpoint, model_id),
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
    provider: BackendProtocol,
    endpoint: &str,
    model_id: &str,
    tokens: Option<usize>,
) {
    if let Ok(mut guard) = memory().write() {
        let key = key(provider, endpoint, model_id);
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

fn memory_limit(provider: BackendProtocol, endpoint: &str, model_id: &str) -> Option<usize> {
    memory()
        .read()
        .ok()
        .and_then(|guard| guard.get(&key(provider, endpoint, model_id)).copied())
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
mod tests {
    use super::*;

    fn cloud_facts(window: usize) -> ModelLimits {
        ModelLimits::with_window(window, LimitSource::CloudFacts)
    }

    /// A model's limits by precedence: configured, then what the endpoint
    /// reported, then the official cloud's facts; a configured `max_tokens`
    /// is the output cap.
    #[test]
    fn limits_resolve_configured_then_engine_then_cloud_facts() {
        let endpoint = "http://precedence/v1";
        let unset = model::ModelSettings::default();
        // Nothing known: the cloud facts, if any.
        assert_eq!(
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &unset,
                cloud_facts(128_000)
            )
            .window,
            Some(Limit::new(128_000, LimitSource::CloudFacts))
        );
        assert_eq!(
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &unset,
                ModelLimits::UNKNOWN
            ),
            ModelLimits::UNKNOWN
        );
        // The endpoint's own window beats the cloud facts.
        remember_context_window(BackendProtocol::OpenAi, endpoint, "m", 32_768);
        assert_eq!(
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &unset,
                cloud_facts(128_000)
            )
            .window,
            Some(Limit::new(32_768, LimitSource::Engine))
        );
        // What the person configured beats both, an implausible value does not.
        let configured = model::ModelSettings {
            context_window: Some(16_384),
            max_tokens: Some(4_096),
            ..model::ModelSettings::default()
        };
        let limits = resolve_limits(
            BackendProtocol::OpenAi,
            endpoint,
            "m",
            &configured,
            cloud_facts(128_000),
        );
        assert_eq!(
            limits.window,
            Some(Limit::new(16_384, LimitSource::Configured))
        );
        assert_eq!(
            limits.output_cap,
            Some(Limit::new(4_096, LimitSource::Configured))
        );
        let implausible = model::ModelSettings {
            context_window: Some(0),
            max_tokens: Some(0),
            ..model::ModelSettings::default()
        };
        assert_eq!(
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &implausible,
                ModelLimits::UNKNOWN
            )
            .output_cap,
            None,
            "a max_tokens of 0 caps nothing"
        );
        assert_eq!(
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &implausible,
                ModelLimits::UNKNOWN
            )
            .window,
            Some(Limit::new(32_768, LimitSource::Engine))
        );
    }

    /// A server restarted with another window is learned again: a newer
    /// value from the same source replaces the older one.
    #[test]
    fn rediscovery_replaces_a_window_from_the_same_source() {
        remember_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m", 4_096);
        remember_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m", 8_192);
        assert_eq!(
            cached_context_window(BackendProtocol::OpenAi, "http://restart/v1", "m"),
            Some(8_192)
        );
    }

    #[test]
    fn cached_window_is_scoped_by_endpoint() {
        remember_context_window(BackendProtocol::OpenAi, "http://one/v1", "m", 4096);
        remember_context_window(BackendProtocol::OpenAi, "http://two/v1", "m", 8192);

        assert_eq!(
            cached_context_window(BackendProtocol::OpenAi, "http://one/v1/", "m"),
            Some(4096)
        );
        assert_eq!(
            cached_context_window(BackendProtocol::OpenAi, "http://two/v1", "m"),
            Some(8192)
        );
    }

    /// A CONFIGURED window gets the same sanity check as a discovered one. A
    /// stray value like `1000000000000000` used to be trusted verbatim and made
    /// every budget threshold unreachable, turning off auto-compaction and the
    /// pre-flight limit check with no visible signal.
    #[test]
    fn implausible_configured_windows_are_rejected() {
        assert_eq!(plausible_context_window(28_672), Some(28_672));
        assert_eq!(plausible_context_window(1), Some(1));
        assert_eq!(
            plausible_context_window(usize::try_from(MAX_REASONABLE_CONTEXT_WINDOW).unwrap()),
            Some(100_000_000)
        );

        assert_eq!(plausible_context_window(0), None);
        assert_eq!(plausible_context_window(100_000_001), None);
        assert_eq!(plausible_context_window(100_000_000_000), None);
        assert_eq!(plausible_context_window(1_000_000_000_000_000), None);
    }

    /// A limit learned from a refusal for memory caps the input whatever the
    /// window's source, a configured one included; a smaller input limit
    /// the server named stays; forgetting it restores what was known.
    #[test]
    fn a_learned_memory_limit_caps_the_input_until_forgotten() {
        let endpoint = "http://memory-limit/v1";
        let configured = model::ModelSettings {
            context_window: Some(24_576),
            ..model::ModelSettings::default()
        };
        let resolve = || {
            resolve_limits(
                BackendProtocol::OpenAi,
                endpoint,
                "m",
                &configured,
                ModelLimits::UNKNOWN,
            )
        };
        assert_eq!(resolve().input, None);

        remember_memory_limit(BackendProtocol::OpenAi, endpoint, "m", Some(13_000));
        let limits = resolve();
        assert_eq!(limits.input, Some(Limit::new(13_000, LimitSource::Memory)));
        assert_eq!(
            limits.window,
            Some(Limit::new(24_576, LimitSource::Configured)),
            "the window stays what config says"
        );
        assert_eq!(
            with_memory_limit(
                ModelLimits {
                    input: Some(Limit::new(8_000, LimitSource::Engine)),
                    ..ModelLimits::UNKNOWN
                },
                Some(13_000)
            )
            .input,
            Some(Limit::new(8_000, LimitSource::Engine)),
            "a smaller limit the server named stays"
        );

        remember_memory_limit(BackendProtocol::OpenAi, endpoint, "m", None);
        assert_eq!(resolve().input, None, "forgotten");
    }
}

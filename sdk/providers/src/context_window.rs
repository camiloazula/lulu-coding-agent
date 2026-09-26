use std::{
    collections::HashMap,
    sync::{OnceLock, RwLock},
};

use model::Provider;
use serde_json::Value;

/// Reject tokenizer sentinels such as `1e30` while leaving room for future
/// million-token models.
const MAX_REASONABLE_CONTEXT_WINDOW: u64 = 100_000_000;

/// Accept a context window only if it could plausibly be one.
///
/// Applies to CONFIGURED windows as well as discovered ones. A configured value
/// used to be trusted verbatim, so a typo like `1000000000000000` produced a
/// [`capabilities_core::budget::BudgetLadder`] whose every threshold sits beyond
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

type CacheKey = (Provider, String, String);

static CONTEXT_WINDOWS: OnceLock<RwLock<HashMap<CacheKey, usize>>> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub context_window: Option<usize>,
}

fn cache() -> &'static RwLock<HashMap<CacheKey, usize>> {
    CONTEXT_WINDOWS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn normalized_endpoint(endpoint: &str) -> String {
    endpoint.trim_end_matches('/').to_string()
}

pub(crate) fn remember_context_window(
    provider: Provider,
    endpoint: &str,
    model_id: &str,
    window: usize,
) {
    if window == 0 {
        return;
    }
    if let Ok(mut guard) = cache().write() {
        guard.insert(
            (
                provider,
                normalized_endpoint(endpoint),
                model_id.to_string(),
            ),
            window,
        );
    }
}

pub(crate) fn remember_model_infos(provider: Provider, endpoint: &str, infos: &[ModelInfo]) {
    for info in infos {
        if let Some(window) = info.context_window {
            remember_context_window(provider, endpoint, &info.id, window);
        }
    }
}

pub(crate) fn cached_context_window(
    provider: Provider,
    endpoint: &str,
    model_id: &str,
) -> Option<usize> {
    cache().read().ok().and_then(|guard| {
        guard
            .get(&(
                provider,
                normalized_endpoint(endpoint),
                model_id.to_string(),
            ))
            .copied()
    })
}

/// Parse a provider model-list response. OpenAI-compatible local servers often
/// include `max_model_len`; Anthropic beta model metadata may include
/// `max_input_tokens`; other servers use nearby names.
pub(crate) fn parse_model_infos(value: &Value) -> Vec<ModelInfo> {
    model_info_items(value)
        .map(|arr| arr.iter().filter_map(model_info_from_item).collect())
        .unwrap_or_default()
}

pub(crate) fn parse_model_infos_with_default_id(value: &Value, default_id: &str) -> Vec<ModelInfo> {
    let infos = parse_model_infos(value);
    if !infos.is_empty() {
        return infos;
    }
    context_window_from_value(value)
        .map(|window| {
            vec![ModelInfo {
                id: default_id.to_string(),
                context_window: Some(window),
            }]
        })
        .unwrap_or_default()
}

fn model_info_items(value: &Value) -> Option<&Vec<Value>> {
    if let Value::Array(arr) = value {
        return Some(arr);
    }
    value
        .get("data")
        .or_else(|| value.get("models"))
        .and_then(Value::as_array)
}

fn model_info_from_item(item: &Value) -> Option<ModelInfo> {
    let id = item
        .get("id")
        .or_else(|| item.get("name"))
        .or_else(|| item.get("model"))
        .and_then(Value::as_str)?
        .to_string();
    Some(ModelInfo {
        id,
        context_window: context_window_from_value(item),
    })
}

fn numeric_field(value: &Value, key: &str) -> Option<usize> {
    let n = value.get(key)?.as_u64()?;
    if (1..=MAX_REASONABLE_CONTEXT_WINDOW).contains(&n) {
        usize::try_from(n).ok()
    } else {
        None
    }
}

pub(crate) fn context_window_from_value(value: &Value) -> Option<usize> {
    for key in [
        "context_window",
        "context_length",
        "max_context_length",
        "max_model_len",
        "max_input_tokens",
        "max_position_embeddings",
        "model_max_length",
        "max_sequence_length",
        "max_seq_len",
        "seq_length",
        "max_context",
        "num_ctx",
        "n_ctx",
        "n_ctx_train",
        "n_positions",
    ] {
        if let Some(window) = numeric_field(value, key) {
            return Some(window);
        }
    }

    for key in [
        "text_config",
        "llm_config",
        "language_config",
        "metadata",
        "details",
        "props",
        "model_info",
        "generation_settings",
        "default_generation_settings",
    ] {
        if let Some(nested) = value.get(key) {
            if let Some(window) = context_window_from_value(nested) {
                return Some(window);
            }
        }
    }

    None
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_endpoint_context_metadata() {
        let value = serde_json::json!({
            "data": [
                { "id": "small", "max_model_len": 8192 },
                { "id": "claude", "max_input_tokens": 200_000 }
            ]
        });
        let infos = parse_model_infos(&value);
        assert_eq!(
            infos,
            vec![
                ModelInfo {
                    id: "small".to_string(),
                    context_window: Some(8192),
                },
                ModelInfo {
                    id: "claude".to_string(),
                    context_window: Some(200_000),
                },
            ]
        );
    }

    #[test]
    fn parses_ollama_native_tags_metadata() {
        let value = serde_json::json!({
            "models": [
                {
                    "name": "qwen3.6:latest",
                    "model": "qwen3.6:latest",
                    "details": {
                        "context_length": 262_144,
                        "embedding_length": 2048
                    }
                }
            ]
        });

        assert_eq!(
            parse_model_infos(&value),
            vec![ModelInfo {
                id: "qwen3.6:latest".to_string(),
                context_window: Some(262_144),
            }]
        );
    }

    #[test]
    fn parses_single_server_props_with_default_id() {
        let value = serde_json::json!({
            "default_generation_settings": {
                "n_ctx": 131_072
            }
        });

        assert_eq!(
            parse_model_infos_with_default_id(&value, "loaded-model"),
            vec![ModelInfo {
                id: "loaded-model".to_string(),
                context_window: Some(131_072),
            }]
        );
    }

    #[test]
    fn ignores_tokenizer_sentinel() {
        let value = serde_json::json!({
            "model_max_length": 1_000_000_000_000_000_019_884_624_838_656_f64
        });
        assert_eq!(context_window_from_value(&value), None);
    }

    #[test]
    fn ignores_zero_because_it_is_the_unknown_sentinel() {
        let value = serde_json::json!({ "context_window": 0 });
        assert_eq!(context_window_from_value(&value), None);
    }

    #[test]
    fn cached_window_is_scoped_by_endpoint() {
        remember_context_window(Provider::OpenAi, "http://one/v1", "m", 4096);
        remember_context_window(Provider::OpenAi, "http://two/v1", "m", 8192);

        assert_eq!(
            cached_context_window(Provider::OpenAi, "http://one/v1/", "m"),
            Some(4096)
        );
        assert_eq!(
            cached_context_window(Provider::OpenAi, "http://two/v1", "m"),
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
}

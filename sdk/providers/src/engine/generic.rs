//! The generic adapter: how lulu reads a server it does not know
//! (`docs/design/engines.md`, "Detection" and "Learning from errors").
//!
//! It looks for a window under the field names servers commonly use. A field
//! that names the limit the server enforces (`max_model_len`, a slot's
//! `n_ctx`, a loaded `context_length`) is read first and reported as the
//! engine's own (`LimitSource::Engine`); a model's training maximum
//! (`max_position_embeddings`, `n_ctx_train`, LM Studio's
//! `max_context_length`) only when nothing better is there, and labelled so
//! (`LimitSource::TrainingMax`). An overflow error that names the window is
//! read too: it is a measurement.

use model::{Limit, LimitSource};
use serde_json::Value;

use crate::context_window::{ModelInfo, MAX_REASONABLE_CONTEXT_WINDOW};

/// Fields that name the window the server enforces, in the order they win
/// when an object has several. A single-model `/info` names `max_total_tokens`
/// (the window) beside `max_input_tokens` (one less, the prompt's share), so
/// the window comes first.
const ENFORCED_KEYS: [&str; 9] = [
    "context_window",
    "max_model_len",
    "max_total_tokens",
    "loaded_context_length",
    "n_ctx",
    "num_ctx",
    "max_context",
    "context_length",
    "max_input_tokens",
];

/// Fields that name a model's training maximum: a ceiling, not what the
/// server accepts.
const TRAINING_KEYS: [&str; 8] = [
    "max_context_length",
    "max_position_embeddings",
    "model_max_length",
    "max_sequence_length",
    "max_seq_len",
    "seq_length",
    "n_ctx_train",
    "n_positions",
];

/// Objects a window may sit inside.
const NESTED_KEYS: [&str; 11] = [
    "text_config",
    "llm_config",
    "language_config",
    "metadata",
    "meta",
    "details",
    "props",
    "model_info",
    "generation_settings",
    "default_generation_settings",
    "config",
];

/// Where the generic adapter looks for a window beyond the model list, on a
/// local endpoint: Ollama's tags, LM Studio's two lists, llama.cpp's `/props`
/// (other servers serve one too) and a single-model server's `/info`. Any
/// server may answer them, so they serve an unknown one.
pub(crate) const NATIVE_PROBES: [&str; 5] = [
    "api/tags",
    "api/v1/models",
    "api/v0/models",
    "props",
    "info",
];

/// Error codes a server sends inside a stream when the model's tool call did
/// not parse: oMLX's, cut off (`incomplete_tool_call`) or malformed
/// (`invalid_tool_call`), over both of its protocols
/// (`docs/design/engines/omlx.md`, "Error bodies"). The server keeps the
/// call's text back, so nothing reaches lulu to repair; the stream is read
/// as [`model::StreamErrorKind::BrokenCall`]. The run loop sends the request
/// again once when a call it offered was delivered, and otherwise keeps the
/// reply's text as the answer: the server took quoted text for a call.
pub(crate) const BROKEN_CALL_CODES: [&str; 2] = ["incomplete_tool_call", "invalid_tool_call"];

/// Error codes that mean the request is over the window (`OpenAI`'s, and the
/// one some compatible servers use for an oversized string).
pub(crate) const OVERFLOW_CODES: [&str; 2] = ["context_length_exceeded", "string_above_max_length"];

/// Where an error object keeps such a code: its `code`, or the typed field a
/// gateway puts the upstream's kind in (`OpenRouter`'s `metadata.error_type`,
/// whose `code` is the HTTP status; its Messages skin's `error_type`).
pub(crate) const OVERFLOW_CODE_FIELDS: [&[&str]; 3] =
    [&["code"], &["error_type"], &["metadata", "error_type"]];

/// Wordings that state a request is over a limit, from the engines that use
/// them (`docs/design/engines/<engine>.md`, "Error bodies"). The shared
/// overflow rule (`http::error`) reads them field by field.
pub(crate) const OVERFLOW_STATEMENTS: [&str; 14] = [
    // LiteLLM's own class for an overflow, whatever the upstream's words.
    "contextwindowexceedederror",
    // LM Studio.
    "does not fit in context",
    // vLLM's prompt-only check, TGI's input validation (both of its checks).
    "maximum model length",
    "`max_new_tokens` must be <=",
    "`inputs` must have less than",
    "context_length_exceeded",
    // llama.cpp's error type.
    "exceed_context_size",
    "maximum context",
    // Anthropic, oMLX.
    "prompt is too long",
    "prompt too long",
    "too many tokens",
    "maximum number of tokens",
    "exceeds the maximum",
    // llama.cpp, LocalAI.
    "exceeds the available context",
];

/// A limit an overflow wording names; an overflow only when an excess word
/// goes with it (`OVERFLOW_EXCESS`). Naming the context alone is advice, not
/// a statement: oMLX's memory guard ends "…or reduce context length".
pub(crate) const OVERFLOW_LIMITS: [&str; 3] = ["context length", "context window", "context size"];

/// Words that say a limit was passed. `overflow`: LM Studio's "…when context
/// the overflows. However, the model is loaded with context length of only N".
pub(crate) const OVERFLOW_EXCESS: [&str; 6] = [
    "exceed",
    "greater than",
    "longer than",
    "too long",
    "too large",
    "overflow",
];

/// Wordings of a server out of memory or capacity (oMLX's prefill guard and
/// "does not fit under", CUDA, Metal).
pub(crate) const OUT_OF_MEMORY: [&str; 7] = [
    "out of memory",
    // Metal and llama.cpp (through Ollama and LocalAI).
    "failed to allocate",
    // llama.cpp's shared KV pool, full with concurrent slots.
    "context size has been exceeded",
    "memory guard",
    "insufficient memory",
    "not enough memory",
    "does not fit under",
];

/// Parse a provider model-list response: each item's id and, when it names
/// one, its window and where that window came from.
pub(crate) fn parse_model_infos(value: &Value) -> Vec<ModelInfo> {
    model_info_items(value)
        .map(|items| items.iter().filter_map(model_info_from_item).collect())
        .unwrap_or_default()
}

/// [`parse_model_infos`], or for a single-model endpoint that answers one
/// object (llama.cpp's `/props`, a single-model `/info`) that object's window under
/// `default_id`.
pub(crate) fn parse_model_infos_with_default_id(value: &Value, default_id: &str) -> Vec<ModelInfo> {
    let infos = parse_model_infos(value);
    if !infos.is_empty() {
        return infos;
    }
    window_from_value(value)
        .map(|window| {
            vec![ModelInfo {
                id: default_id.to_string(),
                context_window: Some(window),
            }]
        })
        .unwrap_or_default()
}

fn model_info_items(value: &Value) -> Option<&Vec<Value>> {
    if let Value::Array(items) = value {
        return Some(items);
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
        context_window: window_from_value(item),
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

fn find(value: &Value, keys: &[&str]) -> Option<usize> {
    keys.iter()
        .find_map(|key| numeric_field(value, key))
        .or_else(|| {
            NESTED_KEYS
                .iter()
                .filter_map(|key| value.get(key))
                .find_map(|nested| find(nested, keys))
        })
}

/// The window an object names: an enforced field anywhere in it first, else
/// a training maximum, labelled as one.
pub(crate) fn window_from_value(value: &Value) -> Option<Limit> {
    find(value, &ENFORCED_KEYS)
        .map(|tokens| Limit::new(tokens, LimitSource::Engine))
        .or_else(|| {
            find(value, &TRAINING_KEYS).map(|tokens| Limit::new(tokens, LimitSource::TrainingMax))
        })
}

/// The window an overflow error names, when it names one: llama.cpp's
/// `n_ctx` field, or the number after the phrase an engine words it with
/// (vLLM and `OpenAI` "maximum context length is N", oMLX "max context window
/// of N", llama.cpp and `LocalAI` "available context size (N tokens)", `SGLang`
/// "context length (N tokens)" and "maximum context length of N", LM Studio
/// "context length of only N" and "context length only supports N", TGI
/// "must be <= N").
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn overflow_window(body: &str) -> Option<usize> {
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let error = value.get("error").unwrap_or(&value);
        if let Some(window) = numeric_field(error, "n_ctx") {
            return Some(window);
        }
    }
    const PHRASES: [&str; 8] = [
        "maximum context length is ",
        "maximum context length of ",
        "context length only supports ",
        "max context window of ",
        "available context size (",
        "context length (",
        "context length of only ",
        "must be <= ",
    ];
    let lower = body.to_lowercase();
    PHRASES.iter().find_map(|phrase| {
        let start = lower.find(phrase)? + phrase.len();
        let digits: String = lower[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == ',')
            .filter(char::is_ascii_digit)
            .collect();
        let window: usize = digits.parse().ok()?;
        (1..=MAX_REASONABLE_CONTEXT_WINDOW)
            .contains(&(window as u64))
            .then_some(window)
    })
}

/// Remember the window an overflow error named as the endpoint's own, so the
/// next request is budgeted against it even where nothing advertised one
/// (a proxy that relays an engine's error, such as Jan's or `LocalAI`'s).
pub(crate) fn learn_from_error(
    provider: model::BackendProtocol,
    endpoint: &str,
    model_id: &str,
    error: &model::ModelError,
) {
    if let model::ModelError::ContextOverflow {
        window: Some(window),
    } = error
    {
        tracing::info!(%provider, endpoint, model_id, window, "learned the window from an overflow");
        crate::context_window::remember_context_window(provider, endpoint, model_id, *window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, tokens: usize, source: LimitSource) -> ModelInfo {
        ModelInfo {
            id: id.to_string(),
            context_window: Some(Limit::new(tokens, source)),
        }
    }

    #[test]
    fn parses_endpoint_context_metadata() {
        let value = serde_json::json!({
            "data": [
                { "id": "small", "max_model_len": 8192 },
                { "id": "claude", "max_input_tokens": 200_000 }
            ]
        });
        assert_eq!(
            parse_model_infos(&value),
            vec![
                info("small", 8192, LimitSource::Engine),
                info("claude", 200_000, LimitSource::Engine),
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
            vec![info("qwen3.6:latest", 262_144, LimitSource::Engine)]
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
            vec![info("loaded-model", 131_072, LimitSource::Engine)]
        );
    }

    /// An enforced field wins over a training maximum in the same object, and
    /// a training maximum alone is labelled as one.
    #[test]
    fn an_enforced_window_wins_over_a_training_maximum() {
        // LM Studio's `/api/v0/models`: the loaded length is enforced.
        let lm_studio = serde_json::json!({
            "id": "m", "max_context_length": 262_144, "loaded_context_length": 8_192
        });
        assert_eq!(
            window_from_value(&lm_studio),
            Some(Limit::new(8_192, LimitSource::Engine))
        );
        // llama.cpp's `/v1/models` item: `meta.n_ctx`, not `meta.n_ctx_train`.
        let llama = serde_json::json!({
            "id": "m", "meta": { "n_ctx_train": 262_144, "n_ctx": 65_536 }
        });
        assert_eq!(
            window_from_value(&llama),
            Some(Limit::new(65_536, LimitSource::Engine))
        );
        // A single-model `/info` (TGI's): the window, not the input limit one below it.
        let tgi = serde_json::json!({ "max_input_tokens": 32_767, "max_total_tokens": 32_768 });
        assert_eq!(
            window_from_value(&tgi),
            Some(Limit::new(32_768, LimitSource::Engine))
        );
        // Only a training maximum: used, but labelled.
        let tabby = serde_json::json!({ "id": "m", "meta": { "n_ctx_train": 131_072 } });
        assert_eq!(
            window_from_value(&tabby),
            Some(Limit::new(131_072, LimitSource::TrainingMax))
        );
    }

    #[test]
    fn ignores_tokenizer_sentinel() {
        let value = serde_json::json!({
            "model_max_length": 1_000_000_000_000_000_019_884_624_838_656_f64
        });
        assert_eq!(window_from_value(&value), None);
    }

    #[test]
    fn ignores_zero_because_it_is_the_unknown_sentinel() {
        let value = serde_json::json!({ "context_window": 0 });
        assert_eq!(window_from_value(&value), None);
    }

    /// The window each engine's recorded overflow error names.
    #[test]
    fn an_overflow_error_names_its_window() {
        let fixture = |path: &str| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/engines")
                    .join(path),
            )
            .expect("read a fixture")
        };
        for (path, window) in [
            ("llamacpp/error-overflow.json", 262_144),
            ("llamacpp/error-overflow-anthropic.json", 262_144),
            ("llamacpp/error-history-over-window.json", 8_192),
            ("vllm/error-overflow.json", 32_768),
            ("omlx/error-overflow.json", 262_144),
            ("generic/localai-error-overflow.json", 8_192),
            ("sglang/error-overflow.json", 32_768),
            ("lmstudio/error-overflow.txt", 30_000),
            ("generic/tgi-error-overflow.json", 32_768),
        ] {
            assert_eq!(overflow_window(&fixture(path)), Some(window), "{path}");
        }
        assert_eq!(overflow_window(r#"{"error":{"message":"too long"}}"#), None);
    }
}

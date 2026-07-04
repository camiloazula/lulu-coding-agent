//! Concrete LLM provider implementations.
//!
//! Each provider owns a connection (base URL + auth + HTTP client) and
//! exposes two faces:
//!
//! - **Inference** — `<Provider>::model(name)` produces a typed
//!   `<Provider>Model` that implements [`model::Model`].
//! - **API** — provider-level operations like `list_models`.
//!
//! The `model` crate owns the [`Model`](model::Model) trait and the
//! shared request/response/stream types. This crate owns concrete
//! impls. Callers depending only on the trait should depend on `model`;
//! callers that need to *construct* a backend depend on this crate.

pub mod anthropic;
pub(crate) mod http;
pub mod instrumented;
pub mod openai;
pub mod resolver;

pub use anthropic::AnthropicProvider;
pub use instrumented::{set_trace_payloads, InstrumentedModel};
pub use openai::OpenAIProvider;
pub use resolver::resolve_model;

use model::{Part, Provider, StopReason};
use serde_json::Value;

/// The reasoning-effort levels a provider accepts. Dispatches to each
/// provider's own list, the same one `Model::effort_levels` returns. "off"
/// (omit the effort param) is universal and not included here.
#[must_use]
pub fn effort_levels(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Anthropic => anthropic::ANTHROPIC_EFFORTS,
        Provider::OpenAi => openai::OPENAI_EFFORTS,
    }
}

/// The reasoning-effort level names the `/thinking` picker shows for a provider,
/// in display order: the universal `"off"` (omit the effort param entirely)
/// followed by the provider's own supported efforts.
#[must_use]
pub fn effort_level_names(provider: Provider) -> Vec<&'static str> {
    std::iter::once("off")
        .chain(effort_levels(provider).iter().copied())
        .collect()
}

pub(crate) fn validate_effort(
    provider: &str,
    effort: Option<&str>,
    valid: &[&str],
) -> Result<(), model::ModelError> {
    let Some(effort) = effort else {
        return Ok(());
    };
    if valid.contains(&effort) {
        return Ok(());
    }
    Err(model::ModelError::InvalidRequest {
        status: 0,
        body: format!(
            "invalid {provider} reasoning effort `{effort}`; valid values: {} (or omit the field for off)",
            valid.join(", ")
        ),
    })
}

/// Parse a provider model-list response of the shape
/// `{ "data": [{ "id": "...", ... }, ...] }` into bare model ids. Anthropic
/// and `OpenAI` both return this shape, so they share one parser.
pub(crate) fn parse_model_list(value: &Value) -> Vec<String> {
    value
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(|v| v.as_str()))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Resolve a completion's stop reason: prefer the provider-reported value (it
/// alone distinguishes a token-limit truncation from a clean stop) and fall
/// back to a content-based guess when the stream reported none.
pub(crate) fn infer_stop_reason(reported: Option<StopReason>, parts: &[Part]) -> StopReason {
    reported.unwrap_or_else(|| {
        if parts.iter().any(|p| matches!(p, Part::ToolCall { .. })) {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        }
    })
}

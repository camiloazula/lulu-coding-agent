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
#[cfg(test)]
mod auth_wire_tests;
pub(crate) mod context_window;
pub mod engine;
pub(crate) mod http;
pub mod instrumented;
pub mod openai;
pub mod probe;
#[cfg(test)]
mod project_request_wire_tests;
#[cfg(test)]
mod reasoning_wire_tests;
mod resolve_error;
pub mod resolver;
#[cfg(test)]
mod test_log;
mod unconfigured;
#[cfg(test)]
mod withheld_key_wire_tests;

pub use anthropic::AnthropicProvider;
pub use context_window::{plausible_context_window, ListedModel, MAX_REASONABLE_CONTEXT_WINDOW};
pub use engine::{detected_engine, ensure_detected};
pub use http::{raw_stream_capture_on, set_raw_stream_sink, RawStreamSink};
pub use instrumented::{set_trace_payloads, trace_payloads_enabled, InstrumentedModel};
pub use openai::OpenAIProvider;
pub use probe::{probe_models, ProbeError, ProbeTarget};
pub use resolve_error::ResolveError;
pub use resolver::{
    check_model_engine, detect_model_engine, model_limits, preload_model_metadata,
    read_model_engine_limits, resolve_model, strict_tools_default, sweep_model_efforts,
    UNSET_MAX_TOKENS,
};
pub use unconfigured::unconfigured_model;

use model::{BackendProtocol, Part, StopReason};

/// The reasoning-effort levels a provider accepts. Dispatches to each
/// provider's own list, the same one `Model::effort_levels` returns. Thinking
/// off is not a level (a separate setting); a provider's own `none` is.
#[must_use]
pub fn effort_levels(protocol: BackendProtocol) -> &'static [&'static str] {
    match protocol {
        BackendProtocol::Anthropic => anthropic::ANTHROPIC_EFFORTS,
        BackendProtocol::OpenAi => openai::OPENAI_EFFORTS,
    }
}

/// The reasoning-effort level names the effort picker shows for a provider, in
/// display order: the provider's own supported efforts, nothing else.
#[must_use]
pub fn effort_level_names(protocol: BackendProtocol) -> Vec<&'static str> {
    effort_levels(protocol).to_vec()
}

/// The error for an official-cloud provider with no key. When the OS keyring
/// gave none, `keyring_note` says why (`Config::keyring_missing_note`:
/// unavailable, or off by choice), since that is why a key the user stored is
/// not here.
pub(crate) fn missing_key_message(provider: &str, keyring_note: Option<&str>) -> String {
    let mut message = format!("no API key configured for {provider}");
    if let Some(note) = keyring_note {
        message.push_str(" (");
        message.push_str(note);
        message.push(')');
    }
    message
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

/// Resolve a completion's stop reason: prefer the provider-reported value (it
/// alone distinguishes a token-limit truncation from a clean stop) and fall
/// back to a content-based guess when the stream reported none.
pub(crate) fn infer_stop_reason(reported: Option<StopReason>, parts: &[Part]) -> StopReason {
    reported.unwrap_or_else(|| {
        if parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { .. }))
        {
            StopReason::ToolUse
        } else {
            StopReason::EndTurn
        }
    })
}

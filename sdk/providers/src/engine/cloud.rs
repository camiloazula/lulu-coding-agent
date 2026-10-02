//! The two official clouds (`docs/design/engines/anthropic.md`,
//! `docs/design/engines/openai.md`): the limits each publishes, and where
//! Anthropic's model list names them.
//!
//! The facts tables are lulu's built-in knowledge (`LimitSource::CloudFacts`),
//! used for the official endpoint only and below anything the endpoint
//! itself reports.

use model::{Limit, LimitSource, ModelLimits};
use serde_json::Value;

/// Anthropic's published limits for `model`. The `[1m]` suffix is
/// Anthropic's marker for the 1M-token window on models that offered it as
/// an option; everything else current is read as 200k (the model list's
/// `max_input_tokens` replaces this where it answers). Output caps: 128k for
/// the current Opus, Sonnet and Fable models; 64k for Haiku, Sonnet 4 and
/// 4.5 and Opus 4.5; 32,000 for Opus 4 and 4.1; 8192 for the Claude 3
/// family. A reasoning request asks for all of it, since the thinking counts
/// against `max_tokens`.
pub(crate) fn anthropic_facts(model: &str) -> ModelLimits {
    let name = model.to_lowercase();
    let window = if name.contains("[1m]") || name.contains("-1m") {
        1_000_000
    } else {
        200_000
    };
    let output = if name.contains("claude-3") {
        8_192
    } else if name.contains("haiku") || name.contains("sonnet-4") || name.contains("opus-4-5") {
        64_000
    } else if name.contains("opus-4") {
        // Opus 4 and 4.1, still served.
        32_000
    } else {
        128_000
    };
    ModelLimits {
        output_cap: Some(Limit::new(output, LimitSource::CloudFacts)),
        ..ModelLimits::with_window(window, LimitSource::CloudFacts)
    }
}

/// `OpenAI`'s published limits for `model`, from its model pages: its API
/// names none. The output cap counts reasoning too, which is why a reasoning
/// request asks for all of it (`BudgetLadder::reasoning_reply`).
pub(crate) fn openai_facts(model: &str) -> ModelLimits {
    let name = model.to_lowercase();
    let (window, input, output) = if name.contains("gpt-6") || name.contains("gpt-5.6") {
        (1_050_000, Some(922_000), 128_000)
    } else if name.contains("gpt-5") {
        (1_050_000, None, 128_000)
    } else if name.starts_with("gpt-4.1") {
        (1_047_576, None, 32_768)
    } else if name.starts_with("o1") || name.starts_with("o3") {
        (200_000, None, 100_000)
    } else {
        // The gpt-4o class.
        (128_000, None, 16_384)
    };
    let fact = |tokens| Limit::new(tokens, LimitSource::CloudFacts);
    ModelLimits {
        window: Some(fact(window)),
        input: input.map(fact),
        output_cap: Some(fact(output)),
    }
}

/// A model in an Anthropic-shaped model list: its `max_input_tokens` (the
/// most a prompt may be; the API rejects more up front) is read as the
/// window, and its `max_tokens` as the most one reply may ask for. Reading
/// the prompt limit as the window is the cautious choice: the reply's
/// reserve then comes out of it, though the API would let the prompt use it
/// all. `source` says whose word that is: the API's own
/// (`LimitSource::Engine`), or a gateway's (`LimitSource::Advertised`).
pub(crate) fn anthropic_list_limits(
    models: &Value,
    model: &str,
    source: LimitSource,
) -> Option<ModelLimits> {
    let item = models
        .get("data")?
        .as_array()?
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;
    let limit = |key: &str| {
        item.get(key)
            .and_then(Value::as_u64)
            .and_then(|tokens| usize::try_from(tokens).ok())
            .filter(|tokens| *tokens > 0)
            .map(|tokens| Limit::new(tokens, source))
    };
    let limits = ModelLimits {
        window: limit("max_input_tokens"),
        input: None,
        output_cap: limit("max_tokens"),
    };
    (limits != ModelLimits::UNKNOWN).then_some(limits)
}

/// The cursor for the next page of an Anthropic model list, if it has one.
pub(crate) fn next_page(models: &Value) -> Option<&str> {
    if models.get("has_more").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    models.get("last_id").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(path: &str) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/fixtures/engines")
                    .join(path),
            )
            .unwrap_or_else(|error| panic!("{path}: {error}")),
        )
        .unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    /// The model list names each model's window and output cap: the API's
    /// own numbers, which replace the published table.
    #[test]
    fn anthropic_list_names_the_window_and_the_output_cap() {
        let models = json("anthropic/models.json");
        let engine = |tokens| Some(Limit::new(tokens, LimitSource::Engine));
        let opus =
            anthropic_list_limits(&models, "claude-opus-5-5", LimitSource::Engine).expect("listed");
        assert_eq!(opus.window, engine(1_000_000), "not the table's 200k");
        assert_eq!(opus.output_cap, engine(128_000));
        let haiku =
            anthropic_list_limits(&models, "claude-haiku-4-5-20251001", LimitSource::Engine)
                .expect("listed");
        assert_eq!(haiku.window, engine(200_000));
        assert_eq!(haiku.output_cap, engine(64_000));
        assert_eq!(
            anthropic_list_limits(&models, "claude-unlisted", LimitSource::Engine),
            None
        );
        assert_eq!(next_page(&models), Some("claude-haiku-4-5-20251001"));
        assert_eq!(next_page(&serde_json::json!({ "has_more": false })), None);
    }

    /// The tables, moved unchanged from the providers.
    #[test]
    fn the_facts_tables_are_unchanged() {
        let fact = |tokens| Some(Limit::new(tokens, LimitSource::CloudFacts));
        assert_eq!(anthropic_facts("claude-opus-5-5").window, fact(200_000));
        assert_eq!(
            anthropic_facts("claude-sonnet-4-5[1m]").window,
            fact(1_000_000)
        );
        assert_eq!(anthropic_facts("claude-3-5-haiku").output_cap, fact(8_192));
        assert_eq!(anthropic_facts("claude-opus-4-1").output_cap, fact(32_000));
        assert_eq!(anthropic_facts("claude-opus-4-5").output_cap, fact(64_000));
        assert_eq!(openai_facts("gpt-6-astra").input, fact(922_000));
        assert_eq!(openai_facts("gpt-5.5").window, fact(1_050_000));
        assert_eq!(openai_facts("gpt-4.1-mini").output_cap, fact(32_768));
        assert_eq!(openai_facts("o3").window, fact(200_000));
        assert_eq!(openai_facts("gpt-4o").output_cap, fact(16_384));
    }
}

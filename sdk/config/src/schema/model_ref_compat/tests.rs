//! The `model` key's errors: the structured form, a flat string, prefixes, misspelt fields.

use crate::schema::Config;
use model::{ModelRef, ProviderName};

#[test]
fn structured_model_parses_and_round_trips() {
    let cfg: Config =
        serde_yaml::from_str("model:\n  provider: openai\n  id: qwen3:latest\n").unwrap();
    assert_eq!(
        cfg.model,
        Some(ModelRef::new(ProviderName::openai(), "qwen3:latest")),
        "an id containing a colon survives intact"
    );

    let written = serde_yaml::to_string(&cfg).unwrap();
    let reparsed: Config = serde_yaml::from_str(&written).unwrap();
    assert_eq!(reparsed.model, cfg.model);
}

#[test]
fn absent_and_null_model_are_both_unset() {
    for yaml in ["profile: agents\n", "model: null\n", "model:\n"] {
        let cfg: Config = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(cfg.model, None, "{yaml:?}");
    }
}

/// The flat spelling is refused, but the refusal has to be ACTIONABLE. One
/// unreadable field fails the whole document, and `load_config` then falls
/// back to `Config::default()` — no providers, no keys — logging only to a
/// file. A bare `invalid type: string` would leave the user with an empty
/// `/model` and no idea why, so the message must name the replacement.
#[test]
fn flat_string_model_is_rejected_with_the_replacement_spelled_out() {
    let error = serde_yaml::from_str::<Config>("model: openai:qwen3:latest\n")
        .expect_err("the flat form must not deserialize")
        .to_string();

    assert!(
        error.contains("no longer a `provider:model` string"),
        "{error}"
    );
    assert!(error.contains("provider: openai"), "{error}");
    // The remainder — colons and all — is offered as the id verbatim.
    assert!(error.contains("id: qwen3:latest"), "{error}");
}

/// For a BARE name the message must not name a provider. The old lenient
/// parser resolved bare names to Anthropic, so suggesting one would either
/// repeat that guess or silently contradict it — the ambiguity is the user's
/// to resolve, and the message says so.
#[test]
fn a_bare_name_is_not_given_a_guessed_provider() {
    let error = serde_yaml::from_str::<Config>("model: claude-local\n")
        .expect_err("the flat form must not deserialize")
        .to_string();

    assert!(error.contains("id: claude-local"), "{error}");
    assert!(
        error.contains("<provider name>"),
        "the choice must be handed back to the user: {error}"
    );
    assert!(
        !error.contains("provider: openai\n") && !error.contains("provider: anthropic\n"),
        "no single provider may be asserted for a bare name: {error}"
    );
}

/// A prefix that is not a valid provider name is a bare name as far as the
/// suggestion goes — `bad/prefix` cannot be a provider, so it has no split.
#[test]
fn a_prefix_that_is_not_a_provider_name_is_not_treated_as_one() {
    let error = serde_yaml::from_str::<Config>("model: bad/prefix:llama\n")
        .expect_err("the flat form must not deserialize")
        .to_string();
    assert!(error.contains("<provider name>"), "{error}");
    assert!(error.contains("id: bad/prefix:llama"), "{error}");
}

/// Any valid name is a provider name, so a flat string with a custom
/// provider (spaces and all) gets its exact replacement.
#[test]
fn a_custom_provider_prefix_gets_the_exact_replacement() {
    let error = serde_yaml::from_str::<Config>("model: Work OpenAI:gpt-5.5\n")
        .expect_err("the flat form must not deserialize")
        .to_string();
    assert!(error.contains("provider: Work OpenAI\n"), "{error}");
    assert!(error.contains("id: gpt-5.5"), "{error}");
}

/// An invalid provider name fails at LOAD time, naming it, rather than
/// resolving to some default deep in the runtime. A valid name that has no
/// entry still loads; using it is the resolver's error (#175).
#[test]
fn an_invalid_provider_name_fails_at_load_time() {
    let error = serde_yaml::from_str::<Config>("model:\n  provider: a:b\n  id: llama\n")
        .expect_err("an invalid provider name must not deserialize")
        .to_string();
    assert!(error.contains("a:b"), "{error}");
    let cfg: Config = serde_yaml::from_str("model:\n  provider: Groq\n  id: llama\n").unwrap();
    assert_eq!(cfg.model.unwrap().provider.as_str(), "Groq");
}

/// A misspelled field is reported as itself, which is why this uses a
/// hand-written visitor instead of `serde(untagged)` — untagged would report
/// only "data did not match any variant".
#[test]
fn misspelled_field_is_named() {
    let error = serde_yaml::from_str::<Config>("model:\n  provider: openai\n  name: gpt-5\n")
        .expect_err("unknown fields are denied")
        .to_string();
    assert!(error.contains("name"), "{error}");
}

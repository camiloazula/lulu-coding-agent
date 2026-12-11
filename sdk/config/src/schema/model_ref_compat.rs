//! Deserializer for `Config::model` whose only job is a good error message.
//!
//! The flat `model: openai:gpt-5` spelling is NOT accepted — a shape that reads
//! two ways is where the next parsing bug hides, and the flat form is the one
//! that cannot be taken apart reliably (model ids carry their own colons).
//!
//! It has to be *rejected loudly*, though, not merely rejected. `parse_file`
//! typed-parses the whole document, so one unreadable field fails the entire
//! file, and `load_config` then falls back to `Config::default()` — no
//! providers, no API keys, no model — reporting it only to a rotating file
//! logger. A bare `invalid type: string, expected struct ModelRef` from derived
//! serde would leave a user staring at `Model: none` and an empty `/model` with
//! no idea their config stopped parsing. So this names the old shape when it
//! sees it and prints the replacement.

use model::{ModelRef, ProviderName};
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::Deserialize;
use std::fmt;

pub(super) fn de_model_ref<'de, D>(deserializer: D) -> Result<Option<ModelRef>, D::Error>
where
    D: Deserializer<'de>,
{
    deserializer.deserialize_option(OptionalModelRef)
}

struct OptionalModelRef;

impl<'de> Visitor<'de> for OptionalModelRef {
    type Value = Option<ModelRef>;

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a model as `provider:` + `id:` keys")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        // Delegate to ModelRef's own derived impl so its field names, its
        // `deny_unknown_fields`, and the `ProviderName` error text are the
        // single source of truth for what a valid map looks like.
        ModelRef::deserialize(de::value::MapAccessDeserializer::new(map)).map(Some)
    }

    /// The pre-`ModelRef` spelling. Rejected — with the exact replacement, since
    /// the alternative is a config that silently stops loading.
    ///
    /// For a value that HAS a recognised `provider:` prefix the replacement is
    /// exact. For a bare name it deliberately is NOT filled in: guessing the
    /// provider is the bug this type exists to remove, and the old lenient parser
    /// resolved bare names to Anthropic — so suggesting any provider here would
    /// either repeat that guess or contradict it. The user is asked instead.
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        let replacement = match value.split_once(':') {
            Some((provider, id)) if ProviderName::new(provider).is_ok() => {
                format!("model:\n  provider: {provider}\n  id: {id}")
            }
            _ => format!(
                "model:\n  provider: <provider name>   # which configured provider serves `{value}`?\n  id: {value}"
            ),
        };
        Err(E::custom(format!(
            "`model` is no longer a `provider:model` string. Replace `model: {value}` with:\n\
             {replacement}\n\
             (a model id can contain colons of its own, so the flat form is ambiguous)"
        )))
    }
}

#[cfg(test)]
mod tests {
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
}

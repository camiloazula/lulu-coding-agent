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
mod tests;

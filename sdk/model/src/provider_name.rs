use std::borrow::Borrow;
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::BackendProtocol;

/// The longest a provider name may be, in characters.
pub const PROVIDER_NAME_MAX: usize = 64;

/// The name a user gave a configured provider: `Local Ollama`, `Work OpenAI`,
/// `Groq`. User data — which wire protocol it speaks is the provider's own
/// `protocol` setting, never read from the name (bar the two legacy names, see
/// [`ProviderName::legacy_protocol`]).
///
/// A name is 1–[`PROVIDER_NAME_MAX`] characters from `[A-Za-z0-9 ._-]`, without
/// a leading or trailing space, and never contains `:`: the colon separates a
/// provider from a model id in [`ModelRef`](crate::ModelRef)'s `Groq:llama-3.3`
/// rendering. Names are case-sensitive and compared exactly. Cloning is cheap.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProviderName(Arc<str>);

/// The legacy name of the Anthropic provider (and the env var scope, see
/// `config::api_key_env_var`).
const LEGACY_ANTHROPIC: &str = "anthropic";
/// The legacy name of the `OpenAI` provider.
const LEGACY_OPENAI: &str = "openai";

impl ProviderName {
    /// Validate and build a name. A name with a leading or trailing space is
    /// rejected, not trimmed: names are compared exactly, so a caller that wants
    /// to forgive stray whitespace (a text field) trims first.
    pub fn new(name: impl AsRef<str>) -> Result<Self, ProviderNameError> {
        let name = name.as_ref();
        if let Some(reason) = invalid_reason(name) {
            return Err(ProviderNameError {
                name: name.to_string(),
                reason,
            });
        }
        Ok(Self(Arc::from(name)))
    }

    /// The default name of the Anthropic provider (`anthropic`).
    #[must_use]
    pub fn anthropic() -> Self {
        Self(Arc::from(LEGACY_ANTHROPIC))
    }

    /// The default name of the `OpenAI` provider (`openai`).
    #[must_use]
    pub fn openai() -> Self {
        Self(Arc::from(LEGACY_OPENAI))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The protocol the two legacy names stand for, so every config written
    /// before providers had a `protocol` setting keeps loading: `anthropic` is
    /// Anthropic-compatible and `openai` is OpenAI-compatible. Every other name
    /// is user data and answers `None`; this is the only place a name is read
    /// as a protocol.
    #[must_use]
    pub fn legacy_protocol(&self) -> Option<BackendProtocol> {
        match &*self.0 {
            LEGACY_ANTHROPIC => Some(BackendProtocol::Anthropic),
            LEGACY_OPENAI => Some(BackendProtocol::OpenAi),
            _ => None,
        }
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn invalid_reason(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("a provider name cannot be empty");
    }
    if name.chars().count() > PROVIDER_NAME_MAX {
        return Some("a provider name is at most 64 characters");
    }
    if name.starts_with(' ') || name.ends_with(' ') {
        return Some("a provider name cannot start or end with a space");
    }
    if name.contains(':') {
        return Some(
            "a provider name cannot contain `:`, it separates the provider from the model id",
        );
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'))
    {
        return Some("a provider name may only use letters, digits, spaces, `.`, `_` and `-`");
    }
    None
}

impl fmt::Display for ProviderName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for ProviderName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl FromStr for ProviderName {
    type Err = ProviderNameError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl AsRef<str> for ProviderName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for ProviderName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl Serialize for ProviderName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

/// Deserializing validates, so a bad key in a hand-edited config is a load
/// error that names it.
impl<'de> Deserialize<'de> for ProviderName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(name).map_err(serde::de::Error::custom)
    }
}

/// Why a string is not a valid [`ProviderName`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderNameError {
    name: String,
    reason: &'static str,
}

impl ProviderNameError {
    /// The rejected text, as given.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn reason(&self) -> &'static str {
        self.reason
    }
}

impl fmt::Display for ProviderNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid provider name `{}`: {}", self.name, self.reason)
    }
}

impl std::error::Error for ProviderNameError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_names_are_accepted_as_written() {
        for name in [
            "anthropic",
            "Local Ollama",
            "Work OpenAI",
            "groq-1",
            "a.b_c",
            "x",
            &"n".repeat(64),
        ] {
            let parsed = ProviderName::new(name).unwrap();
            assert_eq!(parsed.as_str(), name);
            assert_eq!(parsed.to_string(), name);
        }
    }

    #[test]
    fn invalid_names_are_refused_with_the_reason() {
        for (name, fragment) in [
            ("", "empty"),
            (" lead", "start or end"),
            ("trail ", "start or end"),
            ("a:b", "`:`"),
            ("tab\tname", "may only use"),
            ("new\nline", "may only use"),
            ("café", "may only use"),
            ("slash/name", "may only use"),
        ] {
            let error = ProviderName::new(name).unwrap_err();
            assert!(error.to_string().contains(fragment), "{name:?}: {error}");
            assert_eq!(error.name(), name);
        }
        let long = "n".repeat(65);
        let error = ProviderName::new(&long).unwrap_err();
        assert!(error.to_string().contains("at most 64"), "{error}");
    }

    #[test]
    fn names_are_case_sensitive_and_compared_exactly() {
        assert_ne!(
            ProviderName::new("Groq").unwrap(),
            ProviderName::new("groq").unwrap()
        );
    }

    #[test]
    fn only_the_two_legacy_names_stand_for_a_protocol() {
        assert_eq!(
            ProviderName::anthropic().legacy_protocol(),
            Some(BackendProtocol::Anthropic)
        );
        assert_eq!(
            ProviderName::openai().legacy_protocol(),
            Some(BackendProtocol::OpenAi)
        );
        for other in ["OpenAI", "Anthropic", "groq", "openai2", "Work openai"] {
            let name = ProviderName::new(other).unwrap();
            assert_eq!(name.legacy_protocol(), None, "{other}");
        }
    }

    #[test]
    fn serde_is_a_plain_string_and_deserializing_validates() {
        let name = ProviderName::new("Local Ollama").unwrap();
        assert_eq!(serde_json::to_string(&name).unwrap(), "\"Local Ollama\"");
        assert_eq!(
            serde_json::from_str::<ProviderName>("\"Local Ollama\"").unwrap(),
            name
        );
        let error = serde_json::from_str::<ProviderName>("\"a:b\"").unwrap_err();
        assert!(error.to_string().contains("a:b"), "{error}");
    }

    #[test]
    fn a_bad_key_in_a_map_is_an_error_naming_the_key() {
        let error = serde_json::from_str::<std::collections::BTreeMap<ProviderName, u8>>(
            r#"{"ok": 1, "bad:key": 2}"#,
        )
        .unwrap_err();
        assert!(error.to_string().contains("bad:key"), "{error}");
    }

    #[test]
    fn a_name_can_look_up_a_str_keyed_map() {
        let mut map = std::collections::BTreeMap::new();
        map.insert(ProviderName::new("Groq").unwrap(), 1);
        assert_eq!(map.get("Groq"), Some(&1));
    }
}

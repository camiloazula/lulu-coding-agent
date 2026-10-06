use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::provider_name::{ProviderName, ProviderNameError};

/// The wire protocol a configured provider speaks. lulu has two transports and
/// any number of user-named providers on top of them (see
/// [`ProviderName`](crate::ProviderName)).
///
/// Two strings stand for each variant, and they are different on purpose:
/// - [`Self::config_str`] (`openai-compatible` / `anthropic-compatible`) is the
///   config-facing form: the serde representation, [`fmt::Display`] and
///   [`FromStr`]. An unknown value is a LOAD-TIME error naming the valid ones.
/// - [`Self::as_str`] (`openai` / `anthropic`) is the vendor-neutral system id,
///   used for telemetry (`gen_ai.system`) and as the legacy provider names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BackendProtocol {
    #[serde(rename = "anthropic-compatible")]
    Anthropic,
    #[serde(rename = "openai-compatible")]
    OpenAi,
}

impl BackendProtocol {
    pub const ALL: [Self; 2] = [Self::Anthropic, Self::OpenAi];

    /// The system id (`anthropic` / `openai`): telemetry's `gen_ai.system` and
    /// the legacy provider names. Not the config spelling, see
    /// [`Self::config_str`].
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    /// The config spelling of the protocol: `anthropic-compatible` or
    /// `openai-compatible`.
    #[must_use]
    pub const fn config_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic-compatible",
            Self::OpenAi => "openai-compatible",
        }
    }
}

impl fmt::Display for BackendProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.config_str())
    }
}

impl FromStr for BackendProtocol {
    type Err = BackendProtocolParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|protocol| protocol.config_str() == value)
            .ok_or_else(|| BackendProtocolParseError {
                value: value.to_string(),
            })
    }
}

/// A string that is not a protocol's config spelling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendProtocolParseError {
    value: String,
}

impl BackendProtocolParseError {
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for BackendProtocolParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown protocol `{}`; use `openai-compatible` or `anthropic-compatible`",
            self.value
        )
    }
}

impl std::error::Error for BackendProtocolParseError {}

/// Which model to talk to: a provider plus that provider's own model id.
///
/// The single currency for model SELECTION across config, CLI, TUI and ACP.
/// The provider is the user's [`ProviderName`], not a wire protocol. Provider and id are separate FIELDS, never one string that has to be taken
/// apart again — a model id legitimately contains colons of its own
/// (`qwen2.5-14b-instruct-generic-gpu:4`, `qwen3:latest`), so recovering the
/// provider by splitting a bare name is not decidable. Keep it distinct from
/// "which provider is this live client using", which the model object answers via
/// [`crate::Model::provider`]: a test double or out-of-tree model need not
/// correspond to any configured selection.
///
/// Deserialization goes through [`ModelRef::try_new`], so the invariant
/// [`FromStr`] enforces (a non-empty id without whitespace) holds for a
/// hand-edited config too — otherwise `id: ""` would build a client that asks a
/// provider for the empty model and fail as a bare 400 much later.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "UncheckedModelRef")]
pub struct ModelRef {
    pub provider: ProviderName,
    pub id: String,
}

/// The wire shape of [`ModelRef`], before validation. Exists only so
/// `#[serde(try_from)]` has something to deserialize into; never used directly.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedModelRef {
    provider: ProviderName,
    id: String,
}

impl TryFrom<UncheckedModelRef> for ModelRef {
    type Error = ModelRefParseError;

    fn try_from(raw: UncheckedModelRef) -> Result<Self, Self::Error> {
        Self::try_new(raw.provider, raw.id)
    }
}

impl ModelRef {
    /// Build a reference from values the caller already trusts (a literal in
    /// code, a provider's own model listing). Use [`Self::try_new`] for anything
    /// that came from a user.
    pub fn new(provider: ProviderName, id: impl Into<String>) -> Self {
        Self {
            provider,
            id: id.into(),
        }
    }

    /// Build a reference from an untrusted id, rejecting the shapes that would
    /// produce a broken provider client: empty, or carrying whitespace.
    pub fn try_new(
        provider: ProviderName,
        id: impl Into<String>,
    ) -> Result<Self, ModelRefParseError> {
        let id = id.into();
        if id.is_empty() {
            return Err(ModelRefParseError::MissingName);
        }
        if id.chars().any(char::is_whitespace) {
            return Err(ModelRefParseError::InvalidName);
        }
        Ok(Self { provider, id })
    }

    #[must_use]
    pub fn provider(&self) -> &ProviderName {
        &self.provider
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// The canonical string rendering, `provider:id` — for the boundaries that must
/// carry a string (the `-m` flag, the ACP wire, a persisted session label). It is
/// a rendering of the typed value, not the storage format.
impl fmt::Display for ModelRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.provider, self.id)
    }
}

impl FromStr for ModelRef {
    type Err = ModelRefParseError;

    /// Parse the canonical `provider:id` rendering. STRICT by design: the
    /// `provider:` prefix is REQUIRED and only the FIRST colon separates, so
    /// every remaining colon belongs to the id (`openai:qwen3:latest` →
    /// provider `openai` + `qwen3:latest`; `Work OpenAI:gpt-5.5` keeps its
    /// space). A bare name is an error, never a default —
    /// the old lenient parser silently resolved unrecognised bare names to
    /// Anthropic and shipped Anthropic's reasoning effort on `OpenAI` requests.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty() {
            return Err(ModelRefParseError::InvalidName);
        }
        let Some((provider, id)) = value.split_once(':') else {
            return Err(if value.chars().any(char::is_whitespace) {
                ModelRefParseError::InvalidName
            } else {
                ModelRefParseError::MissingProvider
            });
        };
        let provider = ProviderName::new(provider).map_err(ModelRefParseError::InvalidProvider)?;
        Self::try_new(provider, id)
    }
}

/// Why a `provider:id` string is not a valid [`ModelRef`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelRefParseError {
    InvalidName,
    MissingProvider,
    MissingName,
    /// The text before the first colon is not a valid provider name.
    InvalidProvider(ProviderNameError),
}

impl fmt::Display for ModelRefParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName => f.write_str("model must be a non-empty name without whitespace"),
            // The prefix is mandatory precisely because model ids contain colons
            // of their own, so the error has to say so — a bare name is not
            // guessable, and guessing it is the bug this type exists to prevent.
            Self::MissingProvider => f.write_str(
                "model must be written `provider:model` (for example `openai:gpt-5`); \
                 a bare name has no provider and is not assumed",
            ),
            Self::MissingName => f.write_str("model name cannot be empty; write `provider:model`"),
            Self::InvalidProvider(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ModelRefParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidProvider(error) => Some(error),
            Self::InvalidName | Self::MissingProvider | Self::MissingName => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_serde_uses_the_config_spelling() {
        assert_eq!(
            serde_json::to_string(&BackendProtocol::OpenAi).unwrap(),
            "\"openai-compatible\""
        );
        assert_eq!(
            serde_json::from_str::<BackendProtocol>("\"anthropic-compatible\"").unwrap(),
            BackendProtocol::Anthropic
        );
        // An unknown protocol is a deserialization error, not a default; the bare
        // legacy words are not a protocol spelling.
        for bad in ["groq", "openai", "anthropic"] {
            let error = serde_json::from_str::<BackendProtocol>(&format!("\"{bad}\"")).unwrap_err();
            assert!(error.to_string().contains(bad), "{error}");
        }
    }

    #[test]
    fn protocol_display_and_from_str_are_inverses_and_as_str_is_the_system_id() {
        for protocol in BackendProtocol::ALL {
            assert_eq!(
                protocol.to_string().parse::<BackendProtocol>(),
                Ok(protocol)
            );
        }
        assert_eq!(BackendProtocol::OpenAi.to_string(), "openai-compatible");
        assert_eq!(BackendProtocol::OpenAi.as_str(), "openai");
        assert_eq!(BackendProtocol::Anthropic.as_str(), "anthropic");
        let error = "openai".parse::<BackendProtocol>().unwrap_err();
        assert!(error.to_string().contains("openai-compatible"), "{error}");
        assert_eq!(error.value(), "openai");
    }

    fn name(value: &str) -> ProviderName {
        ProviderName::new(value).unwrap()
    }

    #[test]
    fn model_ref_round_trips_through_its_canonical_string() {
        let reference = ModelRef::new(name("openai"), "gpt-5");
        assert_eq!(reference.to_string(), "openai:gpt-5");
        assert_eq!(
            "openai:gpt-5".parse::<ModelRef>().unwrap(),
            reference,
            "Display and FromStr must be inverses"
        );
    }

    /// The whole point of the type: a model id may contain colons, and only the
    /// FIRST one separates. Ollama ships such ids (`qwen3:latest`).
    #[test]
    fn only_the_first_colon_separates_so_ids_may_contain_colons() {
        for (input, id) in [
            (
                "openai:qwen2.5-14b-instruct-generic-gpu:4",
                "qwen2.5-14b-instruct-generic-gpu:4",
            ),
            ("openai:qwen3:latest", "qwen3:latest"),
            ("anthropic:a:b:c", "a:b:c"),
        ] {
            let reference: ModelRef = input.parse().unwrap();
            assert_eq!(reference.id(), id, "{input}");
            // Round-tripping a colon-bearing id must not lose or move a colon.
            assert_eq!(reference.to_string(), input);
        }
    }

    /// Regression for the class of bug this type replaces: a bare name used to
    /// resolve to Anthropic, so an `OpenAI` model silently got Anthropic-specific
    /// treatment. It is now an error that says what to write instead.
    #[test]
    fn a_bare_name_is_an_error_and_never_defaults_to_a_provider() {
        for bare in [
            "claude-local",
            "gpt-5",
            "qwen2.5-coder-14b-instruct-generic-gpu",
        ] {
            let error = bare.parse::<ModelRef>().unwrap_err();
            assert_eq!(error, ModelRefParseError::MissingProvider, "{bare}");
            assert!(error.to_string().contains("provider:model"), "{error}");
        }
    }

    #[test]
    fn model_ref_rejects_empty_whitespace_and_unknown_provider() {
        assert_eq!(
            "".parse::<ModelRef>().unwrap_err(),
            ModelRefParseError::InvalidName
        );
        assert_eq!(
            "openai gpt".parse::<ModelRef>().unwrap_err(),
            ModelRefParseError::InvalidName
        );
        assert_eq!(
            "openai:".parse::<ModelRef>().unwrap_err(),
            ModelRefParseError::MissingName
        );
        // A provider is any valid name, so `groq` parses; an invalid one is named.
        assert_eq!(
            "groq:llama".parse::<ModelRef>().unwrap().provider,
            name("groq")
        );
        let error = "bad/name:llama".parse::<ModelRef>().unwrap_err();
        assert!(matches!(error, ModelRefParseError::InvalidProvider(_)));
        assert!(error.to_string().contains("bad/name"), "{error}");
        assert_eq!(
            ":llama".parse::<ModelRef>().unwrap_err().to_string(),
            "invalid provider name ``: a provider name cannot be empty"
        );
    }

    /// A provider name may carry spaces (`Work OpenAI`): the first colon still
    /// separates, and the id keeps its own colons.
    #[test]
    fn a_provider_name_with_spaces_round_trips() {
        let reference: ModelRef = "Work OpenAI:gpt-5.5".parse().unwrap();
        assert_eq!(reference.provider.as_str(), "Work OpenAI");
        assert_eq!(reference.id(), "gpt-5.5");
        assert_eq!(reference.to_string(), "Work OpenAI:gpt-5.5");
        let nested: ModelRef = "Local Ollama:qwen2.5-coder:14b".parse().unwrap();
        assert_eq!(nested.provider.as_str(), "Local Ollama");
        assert_eq!(nested.id(), "qwen2.5-coder:14b");
        // Whitespace is still refused in the id.
        assert_eq!(
            "Local Ollama:a b".parse::<ModelRef>().unwrap_err(),
            ModelRefParseError::InvalidName
        );
        assert_eq!(
            "Local Ollama".parse::<ModelRef>().unwrap_err(),
            ModelRefParseError::InvalidName,
            "a bare name with a space is never read as a provider"
        );
    }

    /// `FromStr` rejects an empty/whitespace id, and DESERIALIZATION must apply
    /// the same rule — a hand-edited `id: ""` would otherwise build a client
    /// that asks the provider for the empty model and fail as a late bare 400.
    #[test]
    fn deserialization_enforces_the_same_id_invariant_as_from_str() {
        for bad in [
            r#"{"provider":"openai","id":""}"#,
            r#"{"provider":"openai","id":"a b"}"#,
            r#"{"provider":"a:b","id":"m"}"#,
        ] {
            assert!(serde_json::from_str::<ModelRef>(bad).is_err(), "{bad}");
        }
        assert_eq!(
            ModelRef::try_new(name("openai"), ""),
            Err(ModelRefParseError::MissingName)
        );
        assert_eq!(
            ModelRef::try_new(name("openai"), "a b"),
            Err(ModelRefParseError::InvalidName)
        );
        assert_eq!(
            ModelRef::try_new(name("openai"), "qwen3:latest").unwrap(),
            ModelRef::new(name("openai"), "qwen3:latest"),
            "a colon-bearing id is still fine — only emptiness/whitespace is rejected"
        );
    }

    /// Config carries the STRUCTURED form only. A bare `provider:id` string is
    /// not a config shape, so it must not deserialize into one.
    #[test]
    fn model_ref_serde_is_the_structured_map_only() {
        let reference: ModelRef =
            serde_json::from_str(r#"{"provider":"openai","id":"qwen3:latest"}"#).unwrap();
        assert_eq!(reference, ModelRef::new(name("openai"), "qwen3:latest"));
        assert_eq!(
            serde_json::to_value(&reference).unwrap(),
            serde_json::json!({"provider": "openai", "id": "qwen3:latest"})
        );

        assert!(serde_json::from_str::<ModelRef>(r#""openai:gpt-5""#).is_err());
        // Typos are named, not silently absorbed into some other shape.
        let error = serde_json::from_str::<ModelRef>(r#"{"provider":"openai","name":"x"}"#)
            .unwrap_err()
            .to_string();
        assert!(error.contains("name"), "{error}");
    }
}

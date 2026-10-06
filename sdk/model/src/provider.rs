use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// The providers lulu can talk to. The enum is the single source of truth: it is
/// also the serde representation (`anthropic` / `openai`), so an unsupported
/// provider in config is a LOAD-TIME error naming the valid values rather than a
/// runtime guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendProtocol {
    Anthropic,
    OpenAi,
}

impl BackendProtocol {
    pub const ALL: [Self; 2] = [Self::Anthropic, Self::OpenAi];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
        }
    }

    pub fn from_id(provider: &str) -> Result<Self, ProviderParseError> {
        match provider {
            "anthropic" => Ok(Self::Anthropic),
            "openai" => Ok(Self::OpenAi),
            other => Err(ProviderParseError {
                provider: other.to_string(),
            }),
        }
    }
}

/// Which model to talk to: a provider plus that provider's own model id.
///
/// The single currency for model SELECTION across config, CLI, TUI and ACP.
/// `BackendProtocol` and id are separate FIELDS, never one string that has to be taken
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
    pub provider: BackendProtocol,
    pub id: String,
}

/// The wire shape of [`ModelRef`], before validation. Exists only so
/// `#[serde(try_from)]` has something to deserialize into; never used directly.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UncheckedModelRef {
    provider: BackendProtocol,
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
    pub fn new(provider: BackendProtocol, id: impl Into<String>) -> Self {
        Self {
            provider,
            id: id.into(),
        }
    }

    /// Build a reference from an untrusted id, rejecting the shapes that would
    /// produce a broken provider client: empty, or carrying whitespace.
    pub fn try_new(
        provider: BackendProtocol,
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
    pub fn provider(&self) -> BackendProtocol {
        self.provider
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
        write!(f, "{}:{}", self.provider.as_str(), self.id)
    }
}

impl FromStr for ModelRef {
    type Err = ModelRefParseError;

    /// Parse the canonical `provider:id` rendering. STRICT by design: the
    /// `provider:` prefix is REQUIRED and only the FIRST colon separates, so
    /// every remaining colon belongs to the id (`openai:qwen3:latest` →
    /// `OpenAi` + `qwen3:latest`). A bare name is an error, never a default —
    /// the old lenient parser silently resolved unrecognised bare names to
    /// Anthropic and shipped Anthropic's reasoning effort on `OpenAI` requests.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty() || value.chars().any(char::is_whitespace) {
            return Err(ModelRefParseError::InvalidName);
        }
        let Some((provider, id)) = value.split_once(':') else {
            return Err(ModelRefParseError::MissingProvider);
        };
        let provider =
            BackendProtocol::from_id(provider).map_err(ModelRefParseError::Unsupported)?;
        Self::try_new(provider, id)
    }
}

impl fmt::Display for BackendProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderParseError {
    provider: String,
}

impl ProviderParseError {
    #[must_use]
    pub fn provider(&self) -> &str {
        &self.provider
    }
}

impl fmt::Display for ProviderParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unsupported provider `{}`; lulu supports only `anthropic` and `openai`",
            self.provider
        )
    }
}

impl std::error::Error for ProviderParseError {}

/// Why a `provider:id` string is not a valid [`ModelRef`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelRefParseError {
    InvalidName,
    MissingProvider,
    MissingName,
    Unsupported(ProviderParseError),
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
            Self::Unsupported(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ModelRefParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unsupported(error) => Some(error),
            Self::InvalidName | Self::MissingProvider | Self::MissingName => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_serde_uses_the_enum_as_the_wire_form() {
        assert_eq!(
            serde_json::to_string(&BackendProtocol::OpenAi).unwrap(),
            "\"openai\""
        );
        assert_eq!(
            serde_json::from_str::<BackendProtocol>("\"anthropic\"").unwrap(),
            BackendProtocol::Anthropic
        );
        // An unsupported provider is a deserialization error, not a default.
        let error = serde_json::from_str::<BackendProtocol>("\"groq\"").unwrap_err();
        assert!(error.to_string().contains("groq"), "{error}");
    }

    #[test]
    fn model_ref_round_trips_through_its_canonical_string() {
        let reference = ModelRef::new(BackendProtocol::OpenAi, "gpt-5");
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
        let error = "groq:llama".parse::<ModelRef>().unwrap_err();
        assert!(matches!(error, ModelRefParseError::Unsupported(_)));
        assert!(error.to_string().contains("unsupported provider `groq`"));
    }

    /// `FromStr` rejects an empty/whitespace id, and DESERIALIZATION must apply
    /// the same rule — a hand-edited `id: ""` would otherwise build a client
    /// that asks the provider for the empty model and fail as a late bare 400.
    #[test]
    fn deserialization_enforces_the_same_id_invariant_as_from_str() {
        for bad in [
            r#"{"provider":"openai","id":""}"#,
            r#"{"provider":"openai","id":"a b"}"#,
        ] {
            assert!(serde_json::from_str::<ModelRef>(bad).is_err(), "{bad}");
        }
        assert_eq!(
            ModelRef::try_new(BackendProtocol::OpenAi, ""),
            Err(ModelRefParseError::MissingName)
        );
        assert_eq!(
            ModelRef::try_new(BackendProtocol::OpenAi, "a b"),
            Err(ModelRefParseError::InvalidName)
        );
        assert_eq!(
            ModelRef::try_new(BackendProtocol::OpenAi, "qwen3:latest").unwrap(),
            ModelRef::new(BackendProtocol::OpenAi, "qwen3:latest"),
            "a colon-bearing id is still fine — only emptiness/whitespace is rejected"
        );
    }

    /// Config carries the STRUCTURED form only. A bare `provider:id` string is
    /// not a config shape, so it must not deserialize into one.
    #[test]
    fn model_ref_serde_is_the_structured_map_only() {
        let reference: ModelRef =
            serde_json::from_str(r#"{"provider":"openai","id":"qwen3:latest"}"#).unwrap();
        assert_eq!(
            reference,
            ModelRef::new(BackendProtocol::OpenAi, "qwen3:latest")
        );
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

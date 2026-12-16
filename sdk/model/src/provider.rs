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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.config_str())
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.provider, self.id)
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
            return Err(ModelRefParseError::MissingProvider);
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName => {
                formatter.write_str("model must be a non-empty name without whitespace")
            }
            // The prefix is mandatory precisely because model ids contain colons
            // of their own, so the error has to say so — a bare name is not
            // guessable, and guessing it is the bug this type exists to prevent.
            Self::MissingProvider => formatter.write_str(
                "model must be written `provider:model` (for example `openai:gpt-5`); \
                 a bare name has no provider and is not assumed",
            ),
            Self::MissingName => {
                formatter.write_str("model name cannot be empty; write `provider:model`")
            }
            Self::InvalidProvider(error) => error.fmt(formatter),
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
mod tests;

//! The inference contract every LLM provider implements.
//!
//! [`Model`] is the polymorphic trait the agent runtime depends on.
//! Concrete implementations live in the sibling `providers` crate
//! (`OpenAI`, Anthropic, …). Request/response shapes and supporting
//! types live here because they're the shared vocabulary providers and
//! callers both speak.

use crate::{
    error::ModelError,
    messages::Message,
    stream::{StreamEvent, Usage},
    tool::ToolDef,
};
use futures::Stream;
use std::pin::Pin;

/// Whether the model may decide about tool calls or is forced to call one.
/// `Auto` is the provider default (the wire param is omitted); `Required` forces
/// at least one tool call this request — the lever to break a weak model out of
/// a no-op / "narrate instead of act" stall. Each provider maps it to its own
/// wire value (`OpenAI` `"required"`, Anthropic `{"type":"any"}`) and omits it
/// for `Auto` or when no tools are advertised.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoice {
    #[default]
    Auto,
    Required,
}

/// What a request means to do about the model's reasoning.
/// How each instruction is written is the provider's and the engine's: the
/// level goes out verbatim where the model takes it, and the engine's adapter
/// writes `Off` and the cap where its profile records them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reasoning {
    /// Reason as little as the engine allows; write nothing the engine does
    /// not honour.
    Off,
    /// Reason at this level: the provider's own value string (Anthropic
    /// `low`..`max`, `OpenAI` `none`..`xhigh`), set by the session's effort
    /// and emitted verbatim.
    Effort(String),
    /// Reason, but for no more than `tokens` tokens, and at `effort` where
    /// the engine honours a level beside its cap (vLLM, Splash, llama.cpp); `None`
    /// where the cap stands in for the level (oMLX ignores it).
    Capped {
        tokens: usize,
        effort: Option<String>,
    },
}

impl Reasoning {
    /// A cap of `tokens` with no effort level beside it.
    #[must_use]
    pub const fn capped(tokens: usize) -> Self {
        Self::Capped {
            tokens,
            effort: None,
        }
    }

    /// The effort level to send, when the instruction carries one.
    #[must_use]
    pub fn effort(&self) -> Option<&str> {
        match self {
            Self::Effort(level)
            | Self::Capped {
                effort: Some(level),
                ..
            } => Some(level),
            Self::Off | Self::Capped { effort: None, .. } => None,
        }
    }

    /// Whether the model is asked to reason (the reply may carry thinking).
    #[must_use]
    pub const fn is_on(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// The word telemetry records: `off`, the level, or `capped`.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Off => "off",
            Self::Effort(level) => level,
            Self::Capped { .. } => "capped",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompletionRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDef>,
    /// What the request means to do about the model's reasoning, or `None`
    /// for no instruction (an auxiliary call): see [`Reasoning`]. Each
    /// provider (and, under it, the engine's adapter) writes it the way its
    /// wire and engine honour.
    pub reasoning: Option<Reasoning>,
    pub max_tokens: Option<u32>,
    /// Whether to force a tool call this request (see [`ToolChoice`]).
    pub tool_choice: ToolChoice,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
}

impl StopReason {
    /// The stable name of the mapped reason, as logs and spans record it.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::EndTurn => "end_turn",
            Self::ToolUse => "tool_use",
            Self::MaxTokens => "max_tokens",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CompletionResponse {
    pub message: Message,
    pub usage: Usage,
    pub stop_reason: StopReason,
}

pub type BoxStream = Pin<Box<dyn Stream<Item = Result<StreamEvent, ModelError>> + Send>>;

/// What a chosen effort level becomes on the wire for one model
/// ([`Model::effort_step`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffortStep {
    /// The level the request carries: the chosen one where the model takes it,
    /// else the nearest level it takes.
    pub sent: &'static str,
    /// The strongest level the model takes that ranks under `sent`, never the
    /// level that turns thinking off; `None` where `sent` is the weakest.
    pub below: Option<&'static str>,
}

/// Polymorphic model interface used by the agent runtime.
///
/// Decorators that wrap [`Model`] (notably `providers::InstrumentedModel`) must
/// manually forward every default-bodied method so trait-object callers keep
/// seeing the concrete provider's metadata and settings.
#[async_trait::async_trait]
pub trait Model: Send + Sync + 'static {
    fn name(&self) -> &str;

    /// The wire protocol this live client speaks. `None` for a test double or
    /// an out-of-tree implementation that is neither.
    ///
    /// The authority for request-time, per-protocol behaviour (the reasoning
    /// effort levels, say). Deliberately NOT derived from [`Self::name`]: a model
    /// name is the provider's own id and may contain colons, so it cannot be
    /// parsed back into a protocol. Distinct from `ModelRef`, which is the
    /// user's *selection* — a live client need not correspond to any configured
    /// entry.
    fn protocol(&self) -> Option<crate::BackendProtocol> {
        None
    }

    /// The configured provider this live client was built for (`Groq`, `Work
    /// OpenAI`), when it was built from one: the key of per-provider state such
    /// as the chosen reasoning effort. `None` for a test double or a client built
    /// outside a configured provider.
    fn provider(&self) -> Option<&crate::ProviderName> {
        None
    }

    /// The `gen_ai.system` span attribute (`OTel` `GenAI` semantic conventions).
    /// A rendering of [`Self::protocol`]; `"unknown"` when there is none, so
    /// out-of-tree implementations still trace. Attribute VALUES are strings by
    /// spec — that is the only reason a string appears here at all.
    fn system(&self) -> &'static str {
        self.protocol()
            .map_or("unknown", crate::BackendProtocol::as_str)
    }

    /// Base URL the provider posts requests to — recorded as the
    /// `gen_ai.request.endpoint` span attribute. Defaults to empty.
    //
    // The `&str` return is deliberately tied to `&self`: the default body
    // is a literal, but real implementors return `&self.base_url`, so a
    // `&'static str` signature (what clippy suggests) would not compile.
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the default is a literal, but real implementors return a field, so a `&'static str` signature would not compile"
    )]
    fn endpoint(&self) -> &str {
        ""
    }

    /// The model's limits ([`crate::ModelLimits`]): its window, a separate
    /// input limit and its output cap, each with where it came from. They
    /// drive the context budget and the CLI gauge. An unknown limit is `None`:
    /// a caller must not enforce a guessed limit or report a percentage.
    /// Providers override this with configured, discovered or authoritative
    /// values; the default deliberately knows nothing.
    fn limits(&self) -> crate::ModelLimits {
        crate::ModelLimits::UNKNOWN
    }

    /// What lulu records about the engine behind this model's endpoint
    /// ([`crate::EngineProfile`]), `UNKNOWN` until the engine is known: the
    /// window plan and the engine's thinking adapter read it. Unknown means
    /// today's behaviour.
    fn engine_profile(&self) -> crate::EngineProfile {
        crate::EngineProfile::UNKNOWN
    }

    /// Learn an input limit from the server refusing a request for memory
    /// (`Some(tokens)`), or forget it (`None`): from then on [`Self::limits`]
    /// reports an input limit no larger, from
    /// [`LimitSource::Memory`](crate::LimitSource::Memory). Providers keep it
    /// beside the limits they discovered for the endpoint and model; the
    /// default has nothing to keep it in and ignores it.
    fn memory_limit(&self, tokens: Option<usize>) {
        let _ = tokens;
    }

    /// The model's configured [`ModelSettings`](crate::settings::ModelSettings)
    /// (temperature, `max_tokens`, …).
    /// Default is an empty bag (nothing sent); providers carry the per
    /// `provider:model` config resolved at construction. Exposed on the trait so
    /// the settings are introspectable through the `Arc<dyn Model>` the agent holds.
    fn settings(&self) -> crate::ModelSettings {
        crate::ModelSettings::default()
    }

    /// The reasoning-effort values this model's provider accepts, in display
    /// order — the single source the `/thinking` picker reads so it shows only
    /// valid levels for the active model. These are the provider's own wire
    /// values; "off" (omit the param) is always available and deliberately NOT
    /// listed here. Default is the cross-provider common set; each provider
    /// overrides with its own (e.g. `OpenAI` adds `none`/`xhigh`, Anthropic `max`).
    fn effort_levels(&self) -> &'static [&'static str] {
        &["low", "medium", "high"]
    }

    /// What a request for effort `level` really puts on the wire for this
    /// model, and the level one step below it: `None` where no level goes out
    /// (the engine ignores the hint, the model takes none, or nothing is known
    /// about it), which is the default. The agent reads it to tell a request
    /// whose effort the engine controls from one that only asks, and to step
    /// the effort down a level without knowing any engine.
    fn effort_step(&self, level: &str) -> Option<EffortStep> {
        let _ = level;
        None
    }

    /// The size of `req`'s prompt in tokens, counted by the server itself
    /// (its tokenizer and chat template), where its engine offers a count
    /// endpoint (`docs/design/engines.md`, "Counting"). `None` where it offers
    /// none or the count fails: the caller keeps its own count. The run asks
    /// only near a context-budget threshold, where the estimate could fall on
    /// the wrong side of it.
    async fn count_tokens(&self, req: &CompletionRequest) -> Option<usize> {
        let _ = req;
        None
    }

    async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError>;

    fn stream(&self, req: CompletionRequest) -> BoxStream;
}

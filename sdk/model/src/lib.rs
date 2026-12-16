//! LLM contract surface — what every backend implements and what every
//! caller agrees on.
//!
//! Concrete provider implementations (`OpenAI`, Anthropic, …) live in the
//! `providers` crate. The agent run-loop, builder, and per-turn types
//! (`Runner`, `RunnerBuilder`, `RunResult`, `RunEvent`, `RunError`)
//! live in the `agent` crate.

pub mod approval;
pub mod engine;
pub mod engine_profile;
pub mod error;
pub mod estimate;
pub mod history;
pub mod inference;
pub mod limits;
pub mod messages;
pub mod provider;
pub mod provider_name;
pub mod settings;
pub mod stream;
pub mod tool;
pub mod tool_display;

pub use approval::{
    ApprovalDecision, ApprovalProvider, CallDecision, DeferredCall, ResumeDecision, RiskFinding,
};
// The name `ResumeDecision` had before, kept for one release.
#[expect(deprecated, reason = "the old name stays exported for one release")]
pub use approval::Decision;
pub use engine::{Engine, EngineChoice, EngineParseError};
pub use engine_profile::{
    Enforcement, EngineProfile, Fact, FactSource, SilentCut, ThinkingControl, TokenCost,
};
pub use error::{ModelError, StreamErrorKind, TemplateError, ToolFault};
pub use history::{normalize_messages_default, MAX_ASSISTANT_TEXT_BYTES};
pub use inference::{
    BoxStream, CompletionRequest, CompletionResponse, EffortStep, Model, Reasoning, StopReason,
    ToolChoice,
};
pub use limits::{Limit, LimitSource, ModelLimits};
pub use messages::{Message, Part, Role, NO_OUTPUT};
pub use provider::{BackendProtocol, BackendProtocolParseError, ModelRef, ModelRefParseError};
pub use provider_name::{ProviderName, ProviderNameError, PROVIDER_NAME_MAX};
pub use settings::{
    ModelSettings, StreamWatchdog, DEFAULT_HARD_LIMIT_SECS, DEFAULT_SILENCE_SECS,
    FIRST_OUTPUT_SECS_PER_1K_TOKENS,
};
pub use stream::{StreamEvent, Usage};
pub use tool::{
    coerce_loose_args, slim_schema, with_object_properties, GuardedArg, GuardedKind, Tool, ToolDef,
};
pub use tool_display::{humanize, LabelTarget, ToolDisplay, ToolLabel, ToolTarget};

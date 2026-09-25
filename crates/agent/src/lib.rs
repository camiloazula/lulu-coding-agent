pub mod bundle;
pub mod runtime;
pub mod session_states;
pub mod system_prompt;
pub mod tool_offload;

pub use bundle::{
    build_agent, preload_model_metadata, AgentBundle, BuildAgentError, BuildAgentOptions,
};
pub use runtime::{
    Agent, AgentBuildError, AgentError, AgentEvent, AgentResult, CapabilitySet, RunEnd, SlashTarget,
};

// The approval data a run exchanges with its caller: the calls a deferred
// run ended on, and the decisions a resumed run takes.
pub use model::{CallDecision, Decision, DeferredCall};
pub use session_states::SessionStates;

// Re-export the core capability types for ergonomic call sites in crates
// that build agents (engine, cli). Capability crates themselves depend on
// `capabilities-core` directly — none of them depend on `agent`.
pub use capabilities_core::{Capability, CapabilityContext};

// The one telemetry payload-capture flag. The engine gates its turn span on
// it through this re-export so every payload site (model decorator, tool
// spans, turn span) reads the same state rather than a copy.
pub use providers::trace_payloads_enabled;

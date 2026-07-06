pub mod bundle;
pub mod runtime;
pub mod system_prompt;
pub mod tool_offload;

pub use bundle::{build_agent, preload_model_metadata, AgentBundle, BuildAgentOptions};
pub use runtime::{Agent, AgentError, AgentEvent, CapabilitySet};

// Re-export the core capability types for ergonomic call sites in crates
// that build agents (engine, cli). Capability crates themselves depend on
// `capabilities-core` directly — none of them depend on `agent`.
pub use capabilities_core::{Capability, CapabilityContext};

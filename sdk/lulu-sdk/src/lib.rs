//! Build a local agent on Lulu: the one crate an agent in this repository
//! depends on.
//!
//! It re-exports the curated part of the `agent` crate (building an agent,
//! running a turn, the messages and decisions a run exchanges), the `#[tool]`
//! macro for the caller's own tools, and Lulu's capabilities behind one
//! feature flag each (see the README for the list). The crates behind it stay
//! free to change; an agent that names only `lulu_sdk` items keeps building.
//!
//! [`builder`] starts an [`AgentBuilder`] with every capability this build
//! enables, in Lulu's order. Add a model and the caller's own tools, build,
//! and run a turn on the bundle's runner:
//!
//! ```no_run
//! use lulu_sdk::prelude::*;
//!
//! /// What the caller's tool takes.
//! #[derive(serde::Deserialize, ToolArgs)]
//! struct Shout {
//!     /// The text to shout.
//!     #[field(description = "The text to shout.")]
//!     text: String,
//! }
//!
//! /// What the caller's tool returns.
//! #[derive(Clone, serde::Serialize, ToolResult)]
//! struct Shouted {
//!     #[field(description = "The text, in upper case.")]
//!     text: String,
//! }
//!
//! #[derive(Clone)]
//! struct Megaphone;
//!
//! impl Megaphone {
//!     #[tool(name = "shout", description = "Upper-case some text.", verb = "Shout", target = "{text}", read_only)]
//!     async fn shout(&self, args: Shout) -> Result<Shouted, ToolFault> {
//!         Ok(Shouted { text: args.text.to_uppercase() })
//!     }
//! }
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let bundle = lulu_sdk::builder()
//!     .model("openai:local-model".parse()?)
//!     .tool(Megaphone.shout_tool())
//!     .build()?;
//! let run = bundle
//!     .runner
//!     .run_request(bundle.stateless_context(), RunRequest::prompt("shout hello"))
//!     .await?;
//! if let RunEnd::Output(answer) = run.end {
//!     println!("{answer}");
//! }
//! # Ok(())
//! # }
//! ```
//!
//! `examples/sdk-agent` is the same agent as a program, with a test that
//! runs it against a loopback fake model.

// Building an agent: the builder, what it takes, and what it builds.
pub use agent::{
    Agent, AgentBuilder, AgentBundle, BackendProtocol, BundleBuildError, Capability, Config,
    ModelRef, ProviderConfig, ProviderName, Registry, StorageDirs,
};

// Provider keys: the stores a client picks, and the key type a host passes to
// `AgentBuilder::provider_key`.
pub use agent::credentials;

// The caller's own tools: `#[tool]` on an async method (its arguments derive
// `ToolArgs` and `serde::Deserialize`, its result `ToolResult`), or a `Tool`
// built by hand.
pub use agent::{CapabilityContext, Tool, ToolDef, ToolFault};
pub use schemars::JsonSchema;
pub use tool_macro::{tool, ToolArgs, ToolResult};

// Running a turn: on the runner (the caller keeps the conversation), or
// through the op queue (`Agent`, `AgentOp` in, `AgentEvent` out).
pub use agent::{
    AgentEvent, AgentOp, ApprovalAnswer, CallDecision, DeferredCall, IncompleteReason, Message,
    Part, ResumeDecision, Role, RunEnd, RunError, RunEvent, RunRequest, RunResult, Runner,
    TurnIncomplete, Usage,
};
// The names `RunError`, `RunResult`, `BundleBuildError` and `ResumeDecision`
// had before, kept for one release.
#[expect(deprecated, reason = "the old names stay exported for one release")]
pub use agent::{AgentError, AgentResult, BuildAgentError, Decision};

pub mod boot;
pub mod capabilities;

/// An [`AgentBuilder`] with every capability this build enables
/// ([`capabilities::enabled`]), in Lulu's order. Like [`Agent::builder`], it
/// reads no configuration file and stores nothing until given a storage
/// directory.
pub fn builder() -> AgentBuilder {
    capabilities::enabled()
        .into_iter()
        .fold(Agent::builder(), AgentBuilder::capability_arc)
}

/// What an agent's source needs in scope: the builder's types, the run's
/// results, and the paths `#[tool]` expands to (`model`, `capabilities_core`,
/// `serde_json`, `schemars`), so a crate that depends on `lulu-sdk` alone can
/// declare tools.
pub mod prelude {
    pub use crate::{
        tool, Agent, AgentBuilder, AgentBundle, BackendProtocol, CapabilityContext, JsonSchema,
        Message, ModelRef, ProviderConfig, ProviderName, RunEnd, RunEvent, RunRequest, StorageDirs,
        Tool, ToolArgs, ToolDef, ToolFault, ToolResult,
    };

    #[doc(hidden)]
    pub use crate::tool_expansion::{capabilities_core, model, schemars, serde_json};
}

/// The paths `#[tool]` expands to, and nothing more: the macro names
/// `model::Tool`, `model::ToolDef`, `model::ToolDisplay`, `model::ToolTarget`
/// (a tool's verb and target), `model::slim_schema` (the schema without its Rust
/// metadata), `capabilities_core::CapabilityContext`,
/// `capabilities_core::ToolIdentity` (for `canonical`), `serde_json` and
/// `schemars::schema_for!`.
#[doc(hidden)]
pub mod tool_expansion {
    pub use schemars;
    pub use serde_json;

    pub mod model {
        pub use agent::model::{slim_schema, Tool, ToolDef, ToolDisplay, ToolTarget};
    }

    pub mod capabilities_core {
        pub use agent::capabilities_core::{
            sealed, CapabilityContext, ToolArgs, ToolIdentity, ToolResult,
        };
    }
}

#[cfg(test)]
mod tests;

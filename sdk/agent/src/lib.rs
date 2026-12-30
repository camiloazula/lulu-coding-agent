//! The agent: everything a frontend needs to drive a model through tools.
//!
//! Build an [`AgentBundle`] in code with [`Agent::builder`] (see
//! [`AgentBuilder`]): the model, the capabilities, the caller's own tools and
//! where to store things, with no config file read and nothing kept in
//! `~/.lulu` unless the caller asks for Lulu's defaults. It resolves the
//! model, loads the capabilities (each agent has its own [`Registry`]), and
//! assembles the [`Runner`]; [`build_bundle`] is the same assembly from
//! [`BundleOptions`]. Then drive it one of three ways, outermost first.
//!
//! - **[`Agent`]**, ops in and events out ([`AgentOp`], [`AgentEvent`]). The
//!   operation queue the terminal and ACP frontends use: a frontend names a
//!   session id on every op and the memory capability keeps its transcript.
//! - **The bundle's conversation layer** ([`AgentBundle::run_turn`] and the
//!   `record_turn`/`save_turn` pair): one turn over a session held in
//!   memory's store, without the queue.
//! - **The runner, stateless.** The caller holds the conversation and sends
//!   it with every run; nothing survives between runs in the process. This
//!   is the path for a host that serves requests (see
//!   `examples/http-host/`).
//!
//! # A stateless host
//!
//! Each run takes a fresh [`AgentBundle::stateless_context`] and the history
//! the caller sent, and returns a [`RunResult`]:
//!
//! - [`RunResult::end`] is [`RunEnd::Output`] (the final text),
//!   [`RunEnd::Deferred`] (the tool calls that need a decision), or
//!   [`RunEnd::Incomplete`] (the model stopped before finishing; no answer).
//! - [`RunResult::messages`] is the caller's history followed by what the
//!   run appended ([`RunResult::new_messages`]). Hand it back unchanged:
//!   the next run takes it as its history.
//! - Live progress arrives as [`RunEvent`]s on the optional sender. A run
//!   error is the `Err` return, never an event.
//!
//! A run is asked for with a [`RunRequest`] and [`Runner::run_request`]. A
//! deferred run is continued by [`RunRequest::resume`] with one
//! [`CallDecision`] per call (approve, approve with edited arguments, deny
//! with a reason) and the deferred run's `messages`. The calls run against
//! their original ids, through the same gates. A writable call defers only
//! when a gate asks for a decision: load the permission capability, or with
//! no gate authorizing it the call is denied instead. [`Message`],
//! [`DeferredCall`], and [`CallDecision`] serialize, so all of this can cross
//! a wire.
//!
//! ```no_run
//! use agent::{Agent, CallDecision, ResumeDecision, Message, RunEnd, RunEvent, RunRequest};
//!
//! # async fn host() -> Result<(), Box<dyn std::error::Error>> {
//! let bundle = Agent::builder()
//!     .model("openai:local-model".parse()?)
//!     .build()?;
//! let history: Vec<Message> = Vec::new(); // what the caller sent
//!
//! let (events, mut received) = tokio::sync::mpsc::channel::<RunEvent<String>>(64);
//! tokio::spawn(async move {
//!     while let Some(event) = received.recv().await {
//!         // Relay text deltas, tool starts and ends, usage to the caller.
//!         let _ = event;
//!     }
//! });
//! let request = RunRequest::prompt("add a README").history(&history);
//! let run = bundle
//!     .runner
//!     .run_request(bundle.stateless_context(), request.events(events))
//!     .await?;
//!
//! if let RunEnd::Deferred(calls) = &run.end {
//!     // Send `calls` and `run.messages` to the caller; its next request
//!     // brings the decisions and the same messages back.
//!     let decisions = calls
//!         .iter()
//!         .map(|call| CallDecision {
//!             call_id: call.call_id.clone(),
//!             decision: ResumeDecision::Approve,
//!         })
//!         .collect();
//!     let request = RunRequest::resume(decisions).history(&run.messages);
//!     let resumed = bundle
//!         .runner
//!         .run_request(bundle.stateless_context(), request)
//!         .await?;
//!     if let RunEnd::Output(text) = &resumed.end {
//!         println!("{text}");
//!     }
//! }
//! # Ok(())
//! # }
//! ```

// The front door for a full frontend. A client (`clients/`, `examples/`)
// depends on this crate or on the curated `lulu-sdk` umbrella, and on no other
// `sdk/` crate; `clients/cli/tests/architecture.rs` checks it.
// The common types are re-exported by name below. The crates beneath are
// re-exported whole, for the rest of what a full frontend reads: the
// configuration file and its schema (`agent::config`), the model interface
// (`agent::model`), the capability contract, history and workspace helpers
// (`agent::capabilities_core`), model listing and effort levels
// (`agent::providers`), and logging and tracing (`agent::telemetry`).
pub use capabilities_core;
pub use capabilities_core::held;
pub use config;
pub use config::credentials;
pub use model;
pub use providers;
pub use telemetry;
pub mod bundle;
pub mod commands;
pub mod conversation;
mod git;
pub mod input;
pub mod op_loop;
pub mod panics;
pub mod present;
pub mod run;
pub mod sessions;
pub mod settings;
pub mod turn;
#[cfg(test)]
mod window_plan_tests;

// The modules that moved into the root's groups, at the paths the clients
// name.
pub use bundle::{
    agent_builder, boot_keys, effort, model_facts, server_keys, session_states, system_prompt,
    tool_offload,
};
pub use commands::{aside, context_report, project, shell, status_report};
pub use conversation::{nudge, sent};
pub use input::{at_expand, field, file_picker, ladder, paste, question, sheet, typed};
pub use present::{start_notices, stream_filter, text};
pub use sessions::{session_folder, title, worktree};
pub use settings::{
    capability_rows, choices, config_writer, mcp_config, model_ops, project_config, provider_form,
    provider_ops, settings_fields,
};

pub use bundle::agent_builder::AgentBuilder;
// `agent_builder` by the name it had before, kept for one release.
pub use bundle::agent_builder as builder;
// `run` and `op_loop` by the names they had before, kept for one release.
pub use bundle::{
    build_bundle, detect_model_engine, preload_model_metadata, read_model_engine_limits,
    AgentBundle, BundleBuildError, BundleOptions, CompactError, RereadWhy, RevertError,
    SessionSettingError, ShellError, SlashError,
};
#[doc(hidden)]
pub use op_loop as session;
#[doc(hidden)]
pub use run as runtime;

// What the builder takes, so an agent described in code needs no other
// crate: the configuration, the storage directories, a provider's settings,
// a model of the caller's own, and the caller's own tools.
pub use bundle::effort::{
    effort_key, effort_levels_for, effort_setting, effort_shown, effort_unavailable,
    reasoning_brief_shown, reasoning_shown, thinking_key, thinking_setting, EffortUnavailable,
    EFFORT_SETTING, THINKING_SETTING,
};
pub use capabilities_core::{profile_setting, PROFILE_SETTING};
pub use commands::context_report::{
    ContextBreakdown, ContextDetail, ContextSegment, ContextSplit, HISTORY_SEGMENT, SYSTEM_SEGMENT,
    TOOLS_SEGMENT,
};
pub use commands::status_report::{StatusReport, StatusRow};
pub use commands::Builtin;
pub use config::{schema::ProviderConfig, Config, StorageDirs};
pub use conversation::{
    HistoryMaintenancePass, SettledTurn, TurnEnd, TurnError, TurnRecord, TurnRequest,
};
pub use model::{
    BackendProtocol, LabelTarget, Model, ProviderName, Tool, ToolDef, ToolDisplay, ToolFault,
    ToolLabel, ToolTarget,
};
pub use present::stream_filter::StreamFilter;
pub use run::{
    first_line, BrokenCall, CapabilitySet, ContextFull, Deps, IncompleteReason, LoopFound,
    RepeatRule, RequestEnding, RunEnd, RunError, RunEvent, RunRequest, RunResult, Runner,
    RunnerBuildError, ShutdownBoundary, StalePeak, StreamBreak, ThinkingRecovery, TopLine,
    TurnIncomplete, TypedOutput, WatchOff, WatchOffWhy, WatchReport, WatchView, WatchedStream,
};

// The names `RunError` and `RunResult` had before, kept for one release.
#[expect(deprecated, reason = "the old names stay exported for one release")]
pub use run::{AgentError, AgentResult};

// The approval data a run exchanges with its caller: the calls a deferred
// run ended on, and the decisions a resumed run takes.
pub use model::{CallDecision, DeferredCall, ResumeDecision};
// The names `build_bundle`, `BundleOptions`, `BundleBuildError` and
// `ResumeDecision` had before, kept for one release.
#[expect(deprecated, reason = "the old names stay exported for one release")]
pub use bundle::{build_agent, BuildAgentError, BuildAgentOptions};
#[expect(deprecated, reason = "the old names stay exported for one release")]
pub use model::Decision;

// The conversation data a host holds and sends back on every run, and the
// model selection a frontend names, so a frontend needs no `model` import.
pub use bundle::session_states::SessionStates;
pub use conversation::nudge::NudgeKind;
pub use held::{GuideFiles, Held};
pub use model::{Message, ModelRef, Part, Role, Usage};
pub use op_loop::{Agent, AgentErrorSource, AgentEvent, AgentOp, AgentTask, ApprovalAnswer};

// Re-export the core capability types for ergonomic call sites in the
// frontends (cli, acp). Capability crates themselves depend on
// `capabilities-core` directly — none of them depend on `agent`.
pub use capabilities_core::{
    Capability, CapabilityContext, CommandScope, LiveSetting, Registry, SlashCommandSpec,
};

// The one telemetry payload-capture flag. The session layer gates its turn span on
// it through this re-export so every payload site (model decorator, tool
// spans, turn span) reads the same state rather than a copy.
pub use providers::trace_payloads_enabled;

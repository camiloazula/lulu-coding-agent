//! The shell a frontend may run one command in.
//!
//! The io capability's `bash` tool is the model's way to a shell. A frontend
//! (the desktop app's review pane running a `git commit`) reaches the same
//! shell through [`Shell`], so the command runs in the session's working
//! directory, under the same timeout and secret-scrubbing rules, and its
//! result is shaped as the model's would be.

use async_trait::async_trait;

use crate::CapabilityContext;

/// The io capability's shell, as a frontend runs one command in it.
///
/// This trait is the io capability's side; a frontend never holds it. It asks
/// the session layer (`AgentOp::RunShell`), which calls this only after the
/// permission gate allowed the command as a `bash` call.
#[async_trait]
pub trait Shell: Send + Sync + 'static {
    /// Run `command` in the session's shell, as the `bash` tool would (same
    /// working directory that persists per session, same timeout/kill rules,
    /// same secret scrubbing, same output shaping), and return the tool's
    /// result string exactly as the model would receive it (the JSON of the
    /// `ToolResponse<BashData>`). Does NOT ask the permission gate: the SDK's
    /// `AgentBundle::run_shell` is the one caller, after the gate.
    async fn run(&self, ctx: &CapabilityContext, command: &str, timeout_secs: u32) -> String;
}

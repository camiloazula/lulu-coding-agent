//! The shell a frontend may run one command in.
//!
//! The io capability's `bash` tool is the model's way to a shell. A frontend
//! (the desktop app's review pane running a `git commit`) reaches the same
//! shell through [`Shell`], so the command runs in the session's working
//! directory, under the same timeout and secret-scrubbing rules, and its
//! result is shaped as the model's would be.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;

use crate::CapabilityContext;

/// The owner of the session's shell state in its `SessionState`.
const STATE_OWNER: &str = "shell";
const CWD_KEY: &str = "cwd";

/// The program every `bash` command line is run with: `$SHELL`, else
/// `/bin/sh`. The io capability runs it, and the permission gate reads the
/// line with the grammar of this same program, so the two cannot disagree.
#[must_use]
pub fn shell_program() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
}

/// The folder the session's next `bash` command runs in. It starts at
/// `root` (the first workspace folder) and the io capability moves it with
/// the `cd` a command ends on. Only the io capability starts it: a reader
/// uses [`shell_cwd_now`].
#[must_use]
pub fn shell_cwd(ctx: &CapabilityContext, root: &Path) -> Arc<Mutex<PathBuf>> {
    ctx.session_state
        .get_or_insert_with(STATE_OWNER, CWD_KEY, || Mutex::new(root.to_path_buf()))
}

/// The folder the session's next `bash` command runs in, when the io
/// capability has started the session's shell; `None` before its first
/// command, when it still runs in the first workspace folder. The permission
/// gate judges a command's relative paths from it.
#[must_use]
pub fn shell_cwd_now(ctx: &CapabilityContext) -> Option<PathBuf> {
    let cwd = ctx
        .session_state
        .get::<Mutex<PathBuf>>(STATE_OWNER, CWD_KEY)?;
    let cwd = cwd.lock().unwrap_or_else(PoisonError::into_inner);
    Some(cwd.clone())
}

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

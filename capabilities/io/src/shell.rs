//! The io capability's shell as a frontend runs one command in it
//! ([`capabilities_core::Shell`]): the `bash` tool's own run, without the model.

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{CapabilityContext, Shell};

use crate::state::Inner;
use crate::tools::bash::{run_bash, BashCaller};

pub(crate) struct IoShell {
    pub(crate) inner: Arc<Inner>,
}

#[async_trait]
impl Shell for IoShell {
    /// [`run_bash`] over the same `Inner` the `bash` tool uses, so the
    /// per-session working directory, the timeout and its guard, the secret
    /// scrubbing and the output shaping are the tool's. The tool's wire form is
    /// `serde_json::to_string_pretty` of the response, which is
    /// [`capabilities_core::ToolResponse::to_json`].
    async fn run(&self, ctx: &CapabilityContext, command: &str, timeout_secs: u32) -> String {
        run_bash(
            &self.inner,
            ctx,
            command.to_string(),
            BashCaller::Shell { timeout_secs },
        )
        .await
        .to_json()
    }
}

#[cfg(test)]
mod tests;

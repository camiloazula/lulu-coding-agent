//! Sanitizer capability: cleans noisy tool output before the model sees it.
//!
//! Colour codes, progress bars redrawn with carriage returns, and the same
//! line printed over and over cost tokens and distract a small model. The
//! `after_tool` step strips terminal escape sequences, collapses each redrawn
//! line to its final state, and folds runs of identical lines into a count,
//! for every tool: `bash`, MCP, browser, web fetch. It logs every clean-up
//! with its counts. Folding a test run's passing tests needs the command and
//! exit code, so the `io` capability's `bash` does that part itself.
//!
//! Text the model copies into an edit must match the file byte for byte, so
//! results that carry file text are never touched: `read`, `write`, `edit`,
//! `text_search`, `ast_search`, and a `bash` command that only inspects files
//! (`cat`, `grep`, …). Tool call arguments are never touched either: the hook
//! only ever sees them read-only.
//!
//! It is tidiness, not a guarantee, so it is its own capability (separate
//! from redaction) and can be switched off in `/capabilities`. `lulu`
//! registers it before `redaction`, which runs before `grounding`: redaction
//! then scrubs the cleaned text (a colour code can split a secret so no rule
//! matches it), and grounding records what the model is shown.

mod clean;

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    is_shell_inspection_command, Capability, CapabilityContext, CapabilityKind, ToolIdentity,
};
use serde_json::Value;

pub struct SanitizerCapability {}

#[async_trait]
impl Capability for SanitizerCapability {
    fn name(&self) -> &'static str {
        "sanitizer"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Cleans noisy tool output (colour codes, progress bars, repeated lines)."
    }

    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        if carries_file_text(name, args) {
            return;
        }
        let cleaned = clean::clean_result(result);
        if !cleaned.is_empty() {
            tracing::info!(
                tool = name,
                colour_codes = cleaned.colour_codes,
                progress_lines = cleaned.progress_lines,
                repeated_lines = cleaned.repeated_lines,
                "cleaned tool output"
            );
        }
    }
}

/// Whether the result of this call carries file text the model may copy into
/// an edit, which must reach it exactly as the file holds it.
fn carries_file_text(name: &str, args: &Value) -> bool {
    match ToolIdentity::parse(name) {
        Some(
            ToolIdentity::Read
            | ToolIdentity::Write
            | ToolIdentity::Edit
            | ToolIdentity::TextSearch
            | ToolIdentity::AstSearch,
        ) => true,
        Some(ToolIdentity::Bash) => args
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(is_shell_inspection_command),
        _ => false,
    }
}

/// Build the sanitizer capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SanitizerCapability {})
}

#[cfg(test)]
mod tests;

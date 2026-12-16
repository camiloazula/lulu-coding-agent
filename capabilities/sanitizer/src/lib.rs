//! Sanitizer capability: cleans noisy tool output before the model sees it,
//! and the model's final answer before it is kept.
//!
//! Colour codes, progress bars redrawn with carriage returns, and the same
//! line printed over and over cost tokens and distract a small model. The
//! `after_tool` step strips terminal escape sequences, collapses each redrawn
//! line to its final state, and folds runs of identical lines into a count,
//! for every tool: `bash`, MCP, web fetch. It logs every clean-up
//! with its counts. Folding a test run's passing tests needs the command and
//! exit code, so the `io` capability's `bash` does that part itself.
//!
//! Text the model copies into an edit must match the file byte for byte, so
//! results that carry file text are never touched: `read`, `write`, `edit`,
//! `text_search`, `ast_search`, and a `bash` command that prints file text
//! (`cat`, `grep`, `sed -n`, `git show`, …). Tool call arguments are never
//! touched either: the hook
//! only ever sees them read-only.
//!
//! The `after_finish` step tidies the accepted final answer: it collapses
//! runs of 3 or more blank lines, trims trailing spaces, removes control and
//! zero-width characters, and drops tool markup the model wrote as text,
//! never inside a fenced code block. It runs only after the stall checks and
//! every `before_finish` have judged the raw reply (a run of blank lines
//! can be the clue that a call went missing), and the provider's raw capture
//! keeps the reply as the model sent it.
//!
//! It is tidiness, not a guarantee, so it is its own capability (separate
//! from redaction) and can be switched off in `/capabilities`. `lulu`
//! registers it before `redaction`, which runs before `grounding`: redaction
//! then scrubs the cleaned text (a colour code can split a secret so no rule
//! matches it), and grounding records what the model is shown.

mod answer;
mod capability;
mod clean;
mod file_text;

use std::sync::Arc;

use capabilities_core::Capability;

pub use capability::SanitizerCapability;

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "sanitizer";

/// Build the sanitizer capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(SanitizerCapability {})
}

#[cfg(test)]
mod tests;

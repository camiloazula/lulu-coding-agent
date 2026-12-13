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
//! every `before_finish` have judged the raw reply (the blank lines of #38
//! were the clue that a call went missing), and the provider's raw capture
//! keeps the reply as the model sent it.
//!
//! It is tidiness, not a guarantee, so it is its own capability (separate
//! from redaction) and can be switched off in `/capabilities`. `lulu`
//! registers it before `redaction`, which runs before `grounding`: redaction
//! then scrubs the cleaned text (a colour code can split a secret so no rule
//! matches it), and grounding records what the model is shown.

mod answer;
mod clean;

use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    first_shell_command, runs_inspection_program, Capability, CapabilityContext, CapabilityKind,
    FinishHooks, Hooks, ToolIdentity, ToolResultHooks,
};
use serde_json::Value;

pub struct SanitizerCapability {}

impl Capability for SanitizerCapability {
    fn name(&self) -> &'static str {
        ID
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Open
    }

    fn description(&self) -> &'static str {
        "Cleans tool output and answers"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl FinishHooks for SanitizerCapability {
    async fn after_finish(&self, _ctx: &CapabilityContext, answer: &mut String) {
        let Some((clean, cleaned)) = answer::clean_answer(answer) else {
            return;
        };
        tracing::info!(
            blank_lines = cleaned.blank_lines,
            trailing_spaces = cleaned.trailing_spaces,
            control_chars = cleaned.control_chars,
            zero_width = cleaned.zero_width,
            markup = cleaned.markup,
            "cleaned the final answer"
        );
        *answer = clean;
    }
}

#[async_trait]
impl ToolResultHooks for SanitizerCapability {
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
            .is_some_and(prints_file_text),
        _ => false,
    }
}

/// Commands besides [`SHELL_INSPECTION_COMMANDS`] that print file text: a
/// weak model often reads a range with `sed -n 10,60p f`. Kept here, not in
/// that list, which also drives the gathering streak.
///
/// [`SHELL_INSPECTION_COMMANDS`]: capabilities_core::SHELL_INSPECTION_COMMANDS
const FILE_PRINTING_COMMANDS: &[&str] =
    &["sed", "awk", "nl", "diff", "cmp", "xxd", "od", "hexdump"];

/// `git` subcommands that print file text or patches.
const FILE_PRINTING_GIT: &[&str] = &["show", "diff", "blame", "cat-file"];

/// Whether a `bash` command's first command (after a leading `cd dir &&`)
/// prints file text: an inspection command such as `cat`, one of
/// [`FILE_PRINTING_COMMANDS`], or `git show`/`diff`/`blame`/`cat-file`/`log -p`.
fn prints_file_text(command: &str) -> bool {
    // The program alone, not "only reads": `cat f | tee g` writes a file and
    // still prints the text to the model, which must reach it exactly.
    if runs_inspection_program(command) {
        return true;
    }
    let words = first_shell_command(command);
    match words.split_first() {
        Some((&"git", rest)) => git_prints_file_text(rest),
        Some((program, _)) => FILE_PRINTING_COMMANDS.contains(program),
        None => false,
    }
}

/// Whether `git <rest>` prints file text. Global options before the
/// subcommand are skipped, with the value of `-C` and `-c`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn git_prints_file_text(rest: &[&str]) -> bool {
    let mut words = rest.iter();
    let subcommand = loop {
        match words.next() {
            Some(&("-C" | "-c")) => {
                words.next();
            }
            Some(word) if word.starts_with('-') => {}
            Some(word) => break *word,
            None => return false,
        }
    };
    FILE_PRINTING_GIT.contains(&subcommand)
        || (subcommand == "log" && words.any(|w| matches!(*w, "-p" | "-u" | "--patch")))
}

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

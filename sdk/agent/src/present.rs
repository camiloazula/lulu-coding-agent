//! The words every frontend says about a turn (design spec §8, §9.6, §9.10):
//! durations, token counts, the turn footer, a step's size and a failure's
//! rows, the file change an edit reports, and the problem titles with the
//! commands that fix them. Every frontend takes them from here (the TUI
//! first; ACP and one-shot as they show these parts of a turn), so an
//! editor and the terminal read a turn in the same words; how each lays
//! them out (colours, keys, rows) stays in the frontend.
//!
//! The group also holds the notices a client says once at its start, text
//! measured in terminal cells (`text`), and the live filter between the model's
//! text and the screen (`stream_filter`).

/// The status glyphs a turn's words carry in every frontend (design spec
/// §5). The TUI's `Glyph` vocabulary draws these same symbols; one meaning
/// each.
pub mod glyph {
    /// Failed, followed by a cause and the next step.
    pub const FAILED: &str = "✗";
    /// Attention: the turn stopped before finishing.
    pub const INCOMPLETE: &str = "▲";
    /// A draft rejected and retried.
    pub const RETRIED: &str = "↻";
    /// A notice from Lulu.
    pub const NOTICE: &str = "→";
}

/// What lulu is, said after its version in the terminal's welcome and in the
/// app's About.
pub const TAGLINE: &str = "coding agent for local LLMs";

/// Between facts on one row: `5.4s · 1.8k in · 312 out`.
pub const FACT_SEPARATOR: &str = " · ";

/// What a first `esc` on an idle input with text says the second does: the
/// words the TUI's status row and the app's tray both show while it is armed
/// (the esc ladder's last step).
pub const ESC_AGAIN_TO_CLEAR: &str = "press esc again to clear";

/// What a first `ctrl+c` on an idle, empty input says the second does.
pub const CTRL_C_AGAIN_TO_EXIT: &str = "press ctrl+c again to exit";

/// What a pill that holds an error offers: to show, and to hide, the raw words
/// behind it (an MCP server's status, a provider's failed model list or
/// connection test).
pub const SHOW_ERROR_LABEL: &str = "Show error";
pub const HIDE_ERROR_LABEL: &str = "Hide error";

/// A secret's stored value, never shown.
pub const SECRET_MASK: &str = "••••••••";

mod approvals;
mod context_words;
mod measure;
mod model_words;
mod notices;
mod problem_words;
mod project_words;
mod provider;
mod session_words;
mod setting_words;
pub mod start_notices;
mod step_words;
pub mod stream_filter;
pub mod text;
mod trace_words;
mod worktree_words;

pub use approvals::*;
pub use context_words::*;
pub use measure::*;
pub use model_words::*;
pub use notices::*;
pub use problem_words::*;
pub use project_words::*;
pub use provider::*;
pub use session_words::*;
pub use setting_words::*;
pub use step_words::*;
pub use trace_words::*;
pub use worktree_words::*;

#[cfg(test)]
mod tests;

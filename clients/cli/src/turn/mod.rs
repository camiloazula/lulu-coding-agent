//! Renderable units of conversation and their per-block rendering helpers.
//!
//! The TUI keeps an append-only stream of `TurnBlock`s; each one is flushed
//! into terminal scrollback via `insert_before` the moment its content
//! boundary closes. The currently-streaming block lives in `App::active_block`
//! until a boundary (new content kind, tool start, turn done) finalizes it.

use ratatui::text::Line;
use serde_json::json;
use serde_json::Value;

pub(crate) mod diff_render;
pub(crate) mod render;
pub(crate) mod step;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ToolStatus {
    Running,
    Done,
    Error,
}

/// Tag used by the scrollback joiner to decide whether to insert a blank
/// line before this block. A blank is inserted when the new block's
/// kind differs from the last one pushed; same-kind cells cluster
/// without separators, so a group of steps, or of notices, reads as one
/// block (§7: one blank row between blocks, none inside one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    UserBar,
    Thinking,
    Text,
    /// Steps, and the rejected drafts between them (the states mockup).
    Steps,
    /// A step drawn with its diff (§9.7): a block of its own, as the diffs
    /// mockup spaces an edit from the step after it.
    Diff,
    Stats,
    /// A turn that ended on a problem (§9.10): stopped, failed, stopped by
    /// you.
    Problem,
    /// Notices and a command's errors.
    System,
}

/// A single renderable unit of conversation. Immutable cells in
/// scrollback, one mutable "active cell" in the inline viewport.
#[derive(Debug, Clone)]
pub(crate) enum TurnBlock {
    /// Echoed user prompt — committed to scrollback at submit time.
    UserBar { text: String },
    /// Model reasoning. During streaming `text` holds the live partial
    /// trailing buffer (same shape as Text); once settled (Thinking →
    /// Text transition, or Done), the full reasoning is retained here
    /// behind a compact `◇ Thought for Xs` row in scrollback
    /// and the user can expand it via the per-block toggle.
    Thinking {
        text: String,
        /// Wall-clock the model spent in this Thinking block. Stamped
        /// when the block settles. `None` while still streaming.
        elapsed_ms: Option<u64>,
        /// View state: `false` shows the compact header row, `true`
        /// shows header + full text body. Blocks default to collapsed and
        /// are flipped per-block by the `Ctrl+R` toggle. Not persisted across
        /// sessions (there is no global compact/expanded preference).
        expanded: bool,
    },
    /// Streaming model reply text. Same semantics as Thinking: `text` is
    /// only the partial trailing line during streaming; complete lines
    /// flow into scrollback as they arrive.
    Text { text: String },
    /// An answer a capability's `before_finish` sent back for another pass.
    /// Its streamed `Text` blocks collapse into this one when the rejection
    /// arrives, so the draft is not mistaken for the final answer. Renders as
    /// a compact `↻ … rejected this draft` row; `expanded` (toggled with
    /// `Ctrl+R`, like `Thinking`) adds the draft text.
    RejectedDraft {
        text: String,
        capability: String,
        /// The capability's feedback to the model; may run to several
        /// lines, and the row shows the first.
        reason: String,
        expanded: bool,
    },
    /// Tool invocation. Single-line render; goes to scrollback as one
    /// unit when `ToolEnd` fires.
    ToolCall {
        call_id: String,
        name: String,
        args: Value,
        status: ToolStatus,
        result: Option<String>,
        /// Wall-clock the tool took, in milliseconds. Stamped when the
        /// call settles (`ToolEnd`); `None` while still running or when
        /// no start instant was captured. Rendered right-aligned + dim on
        /// the header row, mirroring how `Thinking`/`Stats` carry timing.
        elapsed_ms: Option<u64>,
    },
    /// Three or more settled reads (or searches) in a row, folded into one
    /// row (§9.6): `✓ Read    3 files  ▸`. Each is a `ToolCall`.
    Steps { steps: Vec<TurnBlock> },
    /// End-of-turn token / latency line.
    Stats {
        in_tok: u32,
        out_tok: u32,
        elapsed_ms: u64,
    },
    /// The user stopped the turn (Esc), `elapsed_ms` into it. Closes the turn
    /// where `Stats` would have, as `⊘ Stopped by you after 12s`: not an
    /// error, not prose.
    Cancelled { elapsed_ms: u64 },
    /// The turn stopped before the model finished (`AgentEvent::TurnIncomplete`).
    /// A `▲` problem state in place of an answer, so the narration above it
    /// is never read as one: the notice's words as title, cause and keys.
    Incomplete { ending: agent::TurnIncomplete },
    /// The turn failed (`AgentEvent::Error` from the run or the session
    /// layer): a `✗` problem state with the error as its cause.
    Failed {
        source: agent::AgentErrorSource,
        message: String,
    },
    /// In-band system note (slash-command output, status, compactions).
    System { text: String },
    /// A command or the TUI failed (not a turn). Kept distinct from ordinary
    /// system prose so only actual errors receive the error glyph and colour.
    Error { text: String },
}

impl TurnBlock {
    pub(crate) fn kind(&self) -> BlockKind {
        match self {
            TurnBlock::UserBar { .. } => BlockKind::UserBar,
            TurnBlock::Thinking { .. } => BlockKind::Thinking,
            TurnBlock::Text { .. } => BlockKind::Text,
            TurnBlock::ToolCall {
                name,
                status,
                result,
                ..
            } if diff_render::shows_diff(name, status, result.as_deref()) => BlockKind::Diff,
            // A rejected draft is a compact activity row: it joins the steps
            // around it, as the states mockup draws it.
            TurnBlock::ToolCall { .. }
            | TurnBlock::Steps { .. }
            | TurnBlock::RejectedDraft { .. } => BlockKind::Steps,
            TurnBlock::Stats { .. } => BlockKind::Stats,
            TurnBlock::Cancelled { .. }
            | TurnBlock::Incomplete { .. }
            | TurnBlock::Failed { .. } => BlockKind::Problem,
            TurnBlock::System { .. } | TurnBlock::Error { .. } => BlockKind::System,
        }
    }
}

pub(crate) fn local_tool_block(
    name: impl Into<String>,
    args: Value,
    status: ToolStatus,
    summary: impl Into<String>,
    elapsed_ms: Option<u64>,
) -> TurnBlock {
    let summary = summary.into();
    let result = match status {
        ToolStatus::Error => json!({
            "code": "error",
            "error": summary,
        }),
        ToolStatus::Running | ToolStatus::Done => json!({
            "code": "ok",
            "summary": summary,
        }),
    }
    .to_string();
    TurnBlock::ToolCall {
        call_id: "local-command".to_string(),
        name: name.into(),
        args,
        status,
        result: Some(result),
        elapsed_ms,
    }
}

/// A retained transcript block plus its memoized render. `reflow_now` walks
/// every cell on each settled width change; without a cache each pass re-runs
/// pulldown-cmark + highlighting (Text) or serde + `similar` + highlighting (diffs) per
/// cell. Caching the rendered lines keyed by width lets a reflow at an unchanged
/// width — a height-grow, or a `Ctrl+R` thinking-toggle that only mutated one
/// cell — reuse the work. Holds at most ONE generation (overwritten when the
/// width changes), so the cache stays O(transcript), not O(transcript × widths).
#[derive(Debug, Clone)]
pub(crate) struct TranscriptCell {
    pub(crate) block: TurnBlock,
    /// `(width, trailing-blank-trimmed rendered lines)` for the most recent
    /// render width; `None` until first rendered or after [`Self::invalidate`].
    cache: Option<(usize, Vec<Line<'static>>)>,
}

impl TranscriptCell {
    pub(crate) fn new(block: TurnBlock) -> Self {
        Self { block, cache: None }
    }

    /// The block's rendered lines at `width`, computing + caching via `render`
    /// on a miss (width changed or first render). `render` is passed as a
    /// closure so the ratatui render pipeline (`block_to_lines` +
    /// `trim_trailing_blanks`) stays in the `scrollback` module.
    pub(crate) fn rendered(
        &mut self,
        width: usize,
        render: impl FnOnce(&TurnBlock, usize) -> Vec<Line<'static>>,
    ) -> &[Line<'static>] {
        if !matches!(&self.cache, Some((w, _)) if *w == width) {
            self.cache = Some((width, render(&self.block, width)));
        }
        match &self.cache {
            Some((_, lines)) => lines,
            None => &[],
        }
    }

    /// Drop the memoized render — call after mutating `block` in place so the
    /// next reflow re-renders it (e.g. a thinking block's expand/collapse flip).
    pub(crate) fn invalidate(&mut self) {
        self.cache = None;
    }
}

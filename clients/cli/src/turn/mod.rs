//! Renderable units of conversation and their per-block rendering helpers.
//!
//! The TUI keeps an append-only stream of `TurnBlock`s; each one is flushed
//! into terminal scrollback via `insert_before` the moment its content
//! boundary closes. The currently-streaming block lives in `App::active_block`
//! until a boundary (new content kind, tool start, turn done) finalizes it.

use ratatui::text::Line;
use serde_json::json;
use serde_json::Value;

pub(crate) mod detail;
pub(crate) mod diff_render;
pub(crate) mod render;
pub(crate) mod step;

/// What the turn is made of is the SDK's (`agent::turn`): the blocks, a
/// step's state and why a turn failed. This module draws them.
pub(crate) use agent::turn::{Block as TurnBlock, Failure, ToolStatus};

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

/// What the scrollback joiner needs to know of a block beyond what it is.
pub(crate) trait BlockExt {
    fn kind(&self) -> BlockKind;
}

impl BlockExt for TurnBlock {
    fn kind(&self) -> BlockKind {
        match self {
            TurnBlock::UserBar { .. } => BlockKind::UserBar,
            TurnBlock::Thinking { .. } => BlockKind::Thinking,
            TurnBlock::Text { .. } => BlockKind::Text,
            TurnBlock::ToolCall {
                name,
                status,
                result,
                ..
            } if diff_render::shows_diff(name, *status, result.as_deref()) => BlockKind::Diff,
            // A rejected draft is a compact activity row: it joins the steps
            // around it, as the states mockup draws it.
            TurnBlock::ToolCall { .. }
            | TurnBlock::Steps { .. }
            | TurnBlock::RejectedDraft { .. } => BlockKind::Steps,
            TurnBlock::Stats { .. } => BlockKind::Stats,
            TurnBlock::Cancelled { .. }
            | TurnBlock::Incomplete { .. }
            | TurnBlock::Failed { .. }
            | TurnBlock::AgentGone => BlockKind::Problem,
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
    let command = args
        .get("command")
        .or_else(|| args.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("");
    TurnBlock::ToolCall {
        call_id: "local-command".to_string(),
        name: name.into(),
        label: step::local_run_label(command),
        args,
        status,
        result: Some(result),
        elapsed_ms,
    }
}

/// What a width's render of a taken block came to, kept so a reflow at an
/// unchanged width (a height grow) does not run the markdown renderer or the
/// diff again. Keyed by the id the transcript gave the block when it was
/// taken; a block is never mutated once taken, so an entry never goes stale.
/// Holds at most ONE generation per block (overwritten when the width
/// changes), so the cache stays O(transcript), not O(transcript × widths).
#[derive(Debug, Default)]
pub(crate) struct RenderCache {
    lines: std::collections::HashMap<u64, (usize, Vec<Line<'static>>)>,
}

impl RenderCache {
    /// The cell's rendered lines at `width`, computing + caching via `render`
    /// on a miss (width changed or first render). `render` is passed as a
    /// closure so the ratatui render pipeline (`block_to_lines` +
    /// `trim_trailing_blanks`) stays in the `scrollback` module.
    pub(crate) fn rendered(
        &mut self,
        cell: &agent::turn::Cell,
        width: usize,
        render: impl FnOnce(&TurnBlock, usize) -> Vec<Line<'static>>,
    ) -> &[Line<'static>] {
        let entry = self.lines.entry(cell.id);
        let entry = match entry {
            std::collections::hash_map::Entry::Occupied(mut hit) => {
                if hit.get().0 != width {
                    hit.insert((width, render(&cell.block, width)));
                }
                hit.into_mut()
            }
            std::collections::hash_map::Entry::Vacant(miss) => {
                miss.insert((width, render(&cell.block, width)))
            }
        };
        &entry.1
    }

    /// Forget the renders of cells that are no longer in `cells`.
    pub(crate) fn retain(&mut self, cells: &[agent::turn::Cell]) {
        let alive: std::collections::HashSet<u64> = cells.iter().map(|cell| cell.id).collect();
        self.lines.retain(|id, _| alive.contains(id));
    }
}

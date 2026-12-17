//! What a request's scrub keeps of each message, so a message sent again
//! is not scrubbed again.

use std::sync::Arc;

use model::Part;

/// Cache identity of one message part, positional so a per-message entry
/// lines up 1:1 with `Message.parts` regardless of part kind.
pub(crate) enum PartKey {
    /// `Text`/`ToolResult`: the pre-redaction content `Arc`, recognised via
    /// `Arc::ptr_eq` — not value equality, which would cost as much as just
    /// re-redacting — so a later `before_request` call can tell it is looking
    /// at the exact same source message.
    Content(Arc<str>),
    /// `ToolCall`: its (unique) call id. Args are scrubbed too, and history is
    /// append-only, so the id pins the exact call whose scrubbed args the
    /// entry holds.
    Call(String),
    /// `Thinking`/`Image`: passed through untouched by
    /// [`redact_part`](crate::redact_part).
    PassThrough,
}

impl PartKey {
    pub(crate) fn of(part: &Part) -> Self {
        match part {
            Part::Text { content } | Part::ToolResult { content, .. } => {
                Self::Content(Arc::clone(content))
            }
            Part::ToolCall { id, .. } => Self::Call(id.clone()),
            Part::Thinking { .. } | Part::Image { .. } => Self::PassThrough,
        }
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Content(mine), Self::Content(theirs)) => Arc::ptr_eq(mine, theirs),
            (Self::Call(mine), Self::Call(theirs)) => mine == theirs,
            (Self::PassThrough, Self::PassThrough) => true,
            _ => false,
        }
    }
}

/// One message's redaction cache entry: `originals` is the [`PartKey`] of
/// each part, used to recognize that a later `before_request` call is looking
/// at the exact same source message; `redacted` is the already-scrubbed
/// replacement parts to splice back in on a hit.
pub(crate) struct CachedMessage {
    pub(crate) originals: Vec<PartKey>,
    pub(crate) redacted: Vec<Part>,
}

/// Per-message cache scoped by the caller to one active session. Request
/// assembly receives the full accumulated history as a fresh clone every model
/// call; pointer-identical messages can reuse their scrubbed parts without a
/// process-global cache retaining another session's history.
#[derive(Default)]
pub struct RedactionCache {
    pub(crate) messages: Vec<CachedMessage>,
    /// The learned secrets the entries were scrubbed with: one learned since
    /// makes every entry stale.
    pub(crate) learned: u64,
}

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

// The envelope (`ToolResponse`/`ToolCode`) now lives in `capabilities-core` so
// every `capability-*` crate shares one shape. Re-export it here so this
// crate's existing `crate::response::ToolResponse` imports keep working
// unchanged. (Constructors like `ToolResponse::error_with_data` mean callers
// no longer name `ToolCode` directly.)
pub(crate) use capabilities_core::ToolResponse;

// ── Per-tool data shapes ────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct BashData {
    #[field(description = "The command's exit code.")]
    pub exit: i32,
    #[field(
        description = "Combined stdout and stderr, clamped to a head and a tail once it \
                           exceeds the excerpt budget (then `truncated` is set). It used to be a \
                           bare 800-byte tail named `stdout_tail`, which made a `cat` through the \
                           shell silently show the model the end of a file and nothing else."
    )]
    pub output: String,
    #[field(
        description = "`true` when `output` omits a middle section; `total_bytes` is the full \
                           size, so the model can tell a complete result from a clamped one."
    )]
    pub truncated: bool,
    #[field(
        description = "Size in bytes of the combined stdout and stderr, after passing tests are folded into counts and before the head-and-tail clamp."
    )]
    pub total_bytes: usize,
    #[field(
        description = "Up to 10 lines the output scan flagged as errors or failures (error, FAIL, panic, stack-frame and Traceback lines), in pattern order."
    )]
    pub key_lines: Vec<String>,
    #[field(
        description = "Set when the command only inspects files or lists directories (`cat`, \
                           `grep`, `ls`, …): a redirect to the structured tools, which return the \
                           complete result. The command still ran."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(crate) struct ReadData {
    pub path: String,
    pub lines: usize,
    pub bytes: usize,
    /// SHA-256 of the FULL file content (hex). Mirrors `write`/`edit`, which
    /// already carry it, so a read result can be matched against a later
    /// write/edit (staleness / read-before-claim grounding) and the model has a
    /// stable identity for the file it read. Empty for a directory listing.
    pub sha256: String,
    pub excerpt: String,
    pub excerpt_range: (usize, usize),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(crate) struct WriteData {
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
    pub line_count: usize,
    pub created: bool,
    /// File content before this write. `None` when `created == true`
    /// (no pre-existing file). The CLI's diff renderer uses
    /// `before`/`after` to draw a Claude-style unified diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// File content after this write (== the `content` arg, char-capped at
    /// [`MAX_CAPTURE_CHARS`] with `truncated` set when it exceeds the cap).
    /// Empty only when the written content itself is empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// True when `before` and/or `after` were too large for full
    /// capture (capped at [`MAX_CAPTURE_CHARS`]). The diff renderer
    /// falls back to a metadata-only header when this is set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(crate) struct EditData {
    pub path: String,
    pub sha256: String,
    pub bytes: usize,
    pub old_lines: usize,
    pub new_lines: usize,
    /// Full file content before the edit. Used by the CLI's diff
    /// renderer; the model itself rarely needs it but having both
    /// here makes the diff frame self-contained.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// Full file content after the edit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    /// True when `before` and/or `after` were too large for full
    /// capture (capped at [`MAX_CAPTURE_CHARS`]). The diff renderer
    /// falls back to a metadata-only header when this is set.
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

// serde's `skip_serializing_if` requires a `fn(&T) -> bool` signature.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(b: &bool) -> bool {
    !*b
}

/// Max chars per file we capture into the diff-friendly response fields.
/// Above this, we surface a `truncated` flag and the CLI falls back to
/// a metadata-only header rather than rendering a half-broken diff.
pub(crate) const MAX_CAPTURE_CHARS: usize = 200_000;

/// Capture `s` for the diff fields. Returns the captured slice and a
/// flag indicating whether truncation kicked in. We cap on chars (not
/// bytes) so the field length stays predictable across UTF-8.
pub(crate) fn capture_for_diff(s: &str) -> (String, bool) {
    if s.chars().count() <= MAX_CAPTURE_CHARS {
        (s.to_string(), false)
    } else {
        // Truncate to the cap, snapping to a char boundary.
        let captured: String = s.chars().take(MAX_CAPTURE_CHARS).collect();
        (captured, true)
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct ReadData {
    #[field(description = "The path that was read.")]
    pub path: String,
    #[field(
        description = "Number of lines in the file, or of entries in a directory listing. 0 means the file was too large and not read; an empty directory also gives 0."
    )]
    pub lines: usize,
    #[field(
        description = "Size in bytes of the file; for a directory listing, of the listing text."
    )]
    pub bytes: usize,
    #[field(
        description = "SHA-256 of the FULL file content (hex). Mirrors `write`/`edit`, which\n\
                       already carry it, so a read result can be matched against a later\n\
                       write/edit (staleness / read-before-claim grounding) and the model has a\n\
                       stable identity for the file it read. Empty for a directory listing."
    )]
    pub sha256: String,
    #[field(
        description = "The lines returned: the requested range of a file, or a directory's entries."
    )]
    pub excerpt: String,
    #[field(description = "The 1-indexed first and last lines of `excerpt`, inclusive.")]
    pub excerpt_range: (usize, usize),
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct WriteData {
    #[field(description = "The path that was written.")]
    pub path: String,
    #[field(description = "SHA-256 of the written content (hex).")]
    pub sha256: String,
    #[field(description = "Size of the written content in bytes.")]
    pub bytes: usize,
    #[field(description = "Number of lines in the written content.")]
    pub line_count: usize,
    #[field(description = "True when the file did not exist before this write.")]
    pub created: bool,
    #[field(
        description = "File content before this write. `None` when `created == true`\n\
                       (no pre-existing file). The CLI's diff renderer uses\n\
                       `before`/`after` to draw a Claude-style unified diff."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[field(
        description = "File content after this write (== the `content` arg, char-capped at\n\
                       [`MAX_CAPTURE_CHARS`] with `truncated` set when it exceeds the cap).\n\
                       Empty only when the written content itself is empty."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "True when `before` and/or `after` were too large for full\n\
                       capture (capped at [`MAX_CAPTURE_CHARS`]). The diff renderer\n\
                       falls back to a metadata-only header when this is set."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct EditData {
    #[field(description = "The path that was edited.")]
    pub path: String,
    #[field(description = "SHA-256 of the file after the edit (hex).")]
    pub sha256: String,
    #[field(description = "Size of the file after the edit, in bytes.")]
    pub bytes: usize,
    #[field(description = "Number of lines in `old_str`, the text that was replaced.")]
    pub old_lines: usize,
    #[field(description = "Number of lines in `new_str`, the text that took its place.")]
    pub new_lines: usize,
    #[field(
        description = "Full file content before the edit. Used by the CLI's diff\n\
                       renderer; the model itself rarely needs it but having both\n\
                       here makes the diff frame self-contained."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[field(description = "Full file content after the edit.")]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "True when `before` and/or `after` were too large for full\n\
                       capture (capped at [`MAX_CAPTURE_CHARS`]). The diff renderer\n\
                       falls back to a metadata-only header when this is set."
    )]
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

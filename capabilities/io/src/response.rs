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
    #[field(
        description = "The command's exit code. 0 is success; any other value means the command \
                       failed, and the envelope's `code` is then `error`."
    )]
    pub exit: i32,
    #[field(
        description = "Stdout, then a `[stderr]` line and the stderr text when the command wrote \
                       any. In a test run, passing tests are replaced by a count line. When \
                       `truncated` is true it is a head and a tail with the middle omitted: to see \
                       the rest, re-run the command through `head`, `tail` or `grep` for the part \
                       you need, or write the output to a file and `read` that."
    )]
    pub output: String,
    #[field(
        description = "`true` when `output` omits a middle section. The command ran, so do not \
                       treat `output` as the whole result: narrow the command before concluding \
                       anything from what is missing. The envelope's `code` is `truncated` in the \
                       same case."
    )]
    pub truncated: bool,
    #[field(
        description = "Full size in bytes of the combined output, before the clamp. Compare it \
                       with the length of `output`: when it is larger, the difference is what \
                       was omitted, and a narrower command shows it."
    )]
    pub total_bytes: usize,
    #[field(
        description = "Up to 10 lines the output scan flagged as errors or failures (error, FAIL, \
                       panic, stack-frame and Traceback lines), in pattern order. When the command \
                       failed, start from these; they are a guide to the failure, not the whole \
                       output, so read `output` for the context around them."
    )]
    pub key_lines: Vec<String>,
    #[field(
        description = "Present only when the command just reads files or lists directories \
                       (`cat`, `grep`, `ls`, …). Use the structured tool it names next time, which \
                       returns the complete numbered result; this result is still valid, and the \
                       command still ran."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct ReadData {
    #[field(description = "The path that was read.")]
    pub path: String,
    #[field(
        description = "Total lines in the file, or entries in a directory. 0 with an empty \
                       `excerpt` means the file was too large to read without a range: call \
                       again with `start_line` and `end_line`. An empty directory also gives 0."
    )]
    pub lines: usize,
    #[field(
        description = "Size in bytes of the file; for a directory listing, of the listing text."
    )]
    pub bytes: usize,
    #[field(
        description = "SHA-256 of the FULL file content (hex), not the excerpt. Keep it: a later \
                       `write` or `edit` of this file is checked against it, so the model can \
                       show it read the current content. Empty for a directory listing."
    )]
    pub sha256: String,
    #[field(
        description = "The numbered lines returned: the requested range of a file, or a \
                       directory's entries. When `code` is `truncated` the excerpt is partial: a \
                       large file's head and tail with the middle elided, a range clamped to its \
                       size budget, or a directory cut at its listing cap. Ask for the omitted \
                       lines with a narrower `start_line`/`end_line` rather than assuming the rest \
                       is empty."
    )]
    pub excerpt: String,
    #[field(
        description = "The 1-indexed first and last lines of `excerpt`, inclusive. Compare it \
                       with `lines` to see how much of the file the excerpt covers, and read the \
                       next range after it to continue."
    )]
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
        description = "The file's content before this write, for showing what changed. Absent \
                       when `created` is true, since there was no file. Only a copy: the write \
                       happened either way."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[field(
        description = "The content now on disk, for showing what changed. Empty only when the \
                       written content itself is empty. When `truncated` is true it is only the \
                       first part of the file, so do not read it as the whole file: `read` the \
                       path for the full content."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "`true` when `before` or `after` was cut at the capture limit. The write \
                       still succeeded and `sha256`, `bytes` and `line_count` describe the whole \
                       file; the envelope's `code` is `truncated` in this case. Do not retry the \
                       write because of it."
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
        description = "The file's content before the edit, for showing what changed. The model \
                       rarely needs it; the edit has already happened."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[field(
        description = "The file's content after the edit, for showing what changed. When \
                       `truncated` is true it is only the first part of the file: `read` the path \
                       for the full content."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "`true` when `before` or `after` was cut at the capture limit. The edit \
                       still succeeded and `sha256` and `bytes` describe the whole file; the \
                       envelope's `code` is `truncated` in this case. Do not retry the edit \
                       because of it."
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

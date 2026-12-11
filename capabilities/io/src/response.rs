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
                       failed, and the envelope's `code` is then `error`. Absent while the \
                       command still runs (`job` is set), and when it was killed."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    #[field(
        description = "Present only while the command runs on in the background, or when it \
                       left a process running: its job number. The output so far is in \
                       `output`; `wait` returns its whole output and the exit code once it \
                       ends, `stop` ends it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u32>,
    #[field(
        description = "Present only in the result of `wait` or `stop`: the command line of the \
                       job the result is about. When `exit` is also present, that command has \
                       ended and this is its result."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[field(
        description = "Present only in the result of `wait` or `stop`: the number of the job \
                       the result is about, whether it ended or still runs. For the frontends, \
                       which link the result to the `bash` step that started the job. Shown to \
                       the person, never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of_job: Option<u32>,
    #[field(
        description = "`true` only when this `bash` call sent the command of the job that still \
                       runs again: the result is that job's status and the command was not \
                       started a second time. For the frontends, which show it with the run \
                       that started the job and not as another job. Shown to the person, \
                       never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    pub again: bool,
    #[field(
        description = "Present only when the command went through other checkouts of this \
                       repository (git worktrees) below the folder it searched or listed: a \
                       `find`, `grep -r`, `ls -R`, `tree` or `du` over a folder that holds \
                       them, which no search goes into unless its `path` names one. Their \
                       copies of the files are in `output`, so a count or a list made from \
                       it is too large: the field names them and how to leave them out. It \
                       is said each time, and not when the command already leaves them out."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nested_worktrees: Option<String>,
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
        description = "Present only on the first command of a turn made of nothing but reading \
                       files or listing directories (`cat`, `grep`, `ls`, …), and never on a line \
                       that redirects output to a file or on a shell line a `read` asked for. Use the structured tool it names next \
                       time, which returns the complete numbered result; this result is still \
                       valid, and the command still ran."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection_hint: Option<String>,
    #[field(
        description = "Present only when the command failed on a permission the OS sandbox it ran \
                       in refused: what the sandbox lets a command do. Running the same command \
                       again fails the same way. A write elsewhere needs the user's approval: ask \
                       for it, naming the path, or change the command to stay inside what is \
                       allowed."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    #[field(
        description = "Present only when a stage of the command's last pipeline, before the \
                       last, exited non-zero (`SIGPIPE`, 141, from `grep … | head`, is not \
                       counted, nor a search's 1, which matched nothing): the exit code of each \
                       stage in order. `exit` is the last stage's, so a failure here did not \
                       change it: `notes` says so when it hid one, and a search stage that \
                       exited 2 or more makes the call an `error`, unless the stages after it \
                       pass its lines on whole and it printed matches, which `notes` says may \
                       be incomplete."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipe_status: Vec<i32>,
    #[field(
        description = "Present only when the result needs a caution the exit code and the output \
                       do not give: an exit of 0 that hid a failed stage or a failed program, \
                       output cut by the line's own `head -N`, one note for each pipeline it \
                       cut (counts from it are floors), a \
                       search that listed the ignored `target/` build folder, or a command that \
                       runs in the background or was killed. One sentence each."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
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
        description = "The lines returned, each as `N: text`: the requested range of a file, or a \
                       directory's entries. When `code` is `truncated` the excerpt is partial: a \
                       large file's head and tail with the middle elided, a range clamped to its \
                       size budget, or a directory cut at its listing cap. Ask for the omitted \
                       lines with a narrower `start_line`/`end_line` rather than assuming the rest \
                       is empty."
    )]
    pub excerpt: String,
    #[field(
        description = "The 1-indexed first and last lines of `excerpt`, inclusive. When \
                       `excerpt_ranges` holds more than one range, the lines between them are \
                       not in the excerpt."
    )]
    pub excerpt_range: (usize, usize),
    #[field(
        description = "The ranges of lines `excerpt` really holds, each the 1-indexed first and \
                       last line, inclusive: one for a requested range, two (head and tail) for \
                       a large file, fewer lines than asked when a range was clamped to its size \
                       budget. Empty for a directory. Compare them with `lines` to see how much \
                       of the file you have seen, and read what is missing with \
                       `start_line`/`end_line` before saying you read the file."
    )]
    #[serde(default)]
    pub excerpt_ranges: Vec<(usize, usize)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct WriteData {
    #[field(description = "The path that was written.")]
    pub path: String,
    #[field(description = "Size of the written content in bytes.")]
    pub bytes: usize,
    #[field(description = "Number of lines in the written content.")]
    pub line_count: usize,
    #[field(description = "True when the file did not exist before this write.")]
    pub created: bool,
    #[field(
        description = "The file's content before this write, for the frontend's diff; absent \
                       when `created` is true, since there was no file. Shown to the person, \
                       never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[field(
        description = "The content now on disk, for the frontend's diff; only the first part of \
                       a file over the capture cap (`truncated`). Shown to the person, never \
                       sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "`true` when `before` or `after` was cut at the capture cap; the write \
                       itself is complete, and the envelope's `code` is `ok`. Shown to the \
                       person, never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    #[field(
        description = "`true` when the file already held exactly this content, so nothing was \
                       written: there is no diff, `created` is false and the summary starts \
                       `UNCHANGED`. For the frontends, which show such a write as unchanged \
                       and not as a new empty file. Shown to the person, never sent to the \
                       model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    pub unchanged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(crate) struct EditData {
    #[field(description = "The path that was edited.")]
    pub path: String,
    #[field(description = "Size of the file after the edit, in bytes.")]
    pub bytes: usize,
    #[field(description = "Number of lines in `old_str`, the text that was replaced.")]
    pub old_lines: usize,
    #[field(description = "Number of lines in `new_str`, the text that took its place.")]
    pub new_lines: usize,
    #[field(
        description = "Present only for an edit of a prose file (`.md`, `.markdown`, `.txt`, \
                       `.rst`) whose block names something in backticks that other lines of \
                       the file name too: those lines, as `N: text`, at most 6. Read them \
                       before you answer: what they say may now contradict the edit."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<String>,
    #[field(
        description = "The file's content before the edit, for the frontend's diff. Shown to the \
                       person, never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[field(
        description = "The file's content after the edit, for the frontend's diff; only the \
                       first part of a file over the capture cap (`truncated`). Shown to the \
                       person, never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
    #[field(
        description = "`true` when `before` or `after` was cut at the capture cap; the edit \
                       itself is complete, and the envelope's `code` is `ok`. Shown to the \
                       person, never sent to the model (`display_only`)."
    )]
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if requires a `fn(&T) -> bool` signature"
)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn capture_for_diff(s: &str) -> (String, bool) {
    if s.chars().count() <= MAX_CAPTURE_CHARS {
        (s.to_string(), false)
    } else {
        // Truncate to the cap, snapping to a char boundary.
        let captured: String = s.chars().take(MAX_CAPTURE_CHARS).collect();
        (captured, true)
    }
}

//! The `read` tool implementation. Reads file contents (with line-range
//! slicing and large-file truncation) or lists a directory. The schema and
//! wiring live with the `#[tool] read` method in `capability.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::ChangeRecord;
use crate::format::EXCERPT_HEAD_CHARS;
use crate::format::{
    clamp_excerpt_chars, LARGE_FILE_HEAD, LARGE_FILE_TAIL, MAX_EXCERPT_CHARS,
    MAX_FILE_PREVIEW_LINES,
};
use crate::response::{ReadData, ToolResponse};
use crate::state::{
    err_summary, Inner, ReadOutput, SandboxError, MAX_FILE_BYTES, MAX_UNRANGED_READ_BYTES,
};
use crate::tools::near_file::{self, Near};
use crate::tools::tool_errors::drive_hint;
use capabilities_core::{ToolCode, LISTING_WORD, MAX_SUMMARY_BYTES};

/// Entries a directory listing shows; a bigger directory is `truncated`.
const DIR_LISTING_CAP: usize = 200;

pub(crate) async fn run_read(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    read_at(inner, record, path, start_line, end_line, true).await
}

/// [`run_read`], reading a missing module's twin in its place when
/// `follow_twin` (and never the twin's own twin: that is the path asked).
async fn read_at(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    start_line: Option<i64>,
    end_line: Option<i64>,
    follow_twin: bool,
) -> ToolResponse<ReadData> {
    let requested = Path::new(&path);
    // The file as a shell line names it: `bash` keeps the directory of an
    // earlier `cd`, so a path relative to the workspace root may not be one
    // there, and an absolute path never reads as an option.
    let on_disk = capabilities_core::workspace_fs::slash_spelled(&inner.resolve(requested));
    // Without a range a large file is refused on its size alone, before any
    // byte is read; with a range the whole file is still needed to count
    // lines, under the hard ceiling.
    let ranged = start_line.is_some() || end_line.is_some();
    let max_bytes = if ranged {
        MAX_FILE_BYTES
    } else {
        MAX_UNRANGED_READ_BYTES
    };
    let result = match inner.read(requested, max_bytes).await {
        Ok(output) => output,
        Err(SandboxError::NotFound) => {
            let summary = err_summary(&SandboxError::NotFound);
            let hint = drive_hint(&path);
            if !hint.is_empty() {
                return ToolResponse::error(summary, format!("{}{hint}", SandboxError::NotFound));
            }
            return match near(inner, requested).await {
                Some(Near::Twin(twin)) if follow_twin => {
                    read_twin(inner, record, &twin, start_line, end_line).await
                }
                Some(Near::Twin(_)) | None => {
                    ToolResponse::error(summary, SandboxError::NotFound.to_string())
                }
                Some(Near::Said(said)) => ToolResponse::error(summary, said),
            };
        }
        Err(error) => return ToolResponse::error(err_summary(&error), error.to_string()),
    };
    match result {
        ReadOutput::TooLarge(size) if ranged => ToolResponse::error(
            "file too large",
            // The path is in the shell line only: an error is kept to 400
            // bytes, and the line is what must arrive whole.
            format!(
                "The file is {size} bytes, over the {MAX_FILE_BYTES}-byte read ceiling. {}",
                through_the_shell(&on_disk)
            ),
        ),
        ReadOutput::TooLarge(size) => {
            // What works depends on the size: a range is served up to the
            // hard ceiling and refused past it, and `text_search` skips a
            // file this large, so neither is named where it would fail.
            let (summary, next) = if size <= MAX_FILE_BYTES {
                (
                    format!("large file ({size} bytes); pass start_line/end_line"),
                    format!(
                        "Nothing was read: the file is too large to read whole. Call `read` \
                         again with `start_line` and `end_line`, at most \
                         {MAX_FILE_PREVIEW_LINES} lines and {MAX_EXCERPT_CHARS} characters at a \
                         time (a range over them stops early and says where to go on), starting \
                         with `start_line` 1 and `end_line` {MAX_FILE_PREVIEW_LINES}. To find a \
                         line first, run `grep -n <word> {}` with `bash`.",
                        shell_word(&on_disk)
                    ),
                )
            } else {
                (
                    format!("large file ({size} bytes); over what read can open"),
                    format!(
                        "Nothing was read: the file is over the {MAX_FILE_BYTES} bytes `read` \
                         can open, with a range too. {}",
                        through_the_shell(&on_disk)
                    ),
                )
            };
            ToolResponse::truncated(
                summary,
                ReadData {
                    path,
                    lines: 0,
                    bytes: size as usize,
                    excerpt: String::new(),
                    excerpt_range: (0, 0),
                    excerpt_ranges: Vec::new(),
                },
                next,
            )
        }
        ReadOutput::Dir(mut entries) => {
            let total = entries.len();
            entries.truncate(DIR_LISTING_CAP);
            let excerpt = entries.join("\n");
            let data = ReadData {
                path: path.clone(),
                lines: total,
                bytes: excerpt.len(),
                excerpt,
                excerpt_range: (1, total.min(DIR_LISTING_CAP)),
                // Entries, not numbered lines of a file.
                excerpt_ranges: Vec::new(),
            };
            if total > DIR_LISTING_CAP {
                ToolResponse::truncated(
                    format!(
                        "{LISTING_WORD} {path} ({total} entries; first {DIR_LISTING_CAP} shown)"
                    ),
                    data,
                    format!(
                        "Not listed: {} more entries, and a second call lists the same \
                         {DIR_LISTING_CAP}. `read` one of the subdirectories, or find a file by \
                         what it holds with `text_search` and `path` set to this directory.",
                        total - DIR_LISTING_CAP
                    ),
                )
            } else {
                ToolResponse::ok(format!("{LISTING_WORD} {path} ({total} entries)"), data)
            }
        }
        ReadOutput::File(bytes) => {
            // What the session saw, for the base of a later write.
            record.saw(&inner.resolve(requested), &bytes);
            format_file(path, &on_disk, bytes, start_line, end_line)
        }
    }
}

/// What [`near_file`] makes of a `read` of a path nothing is at, or `None`
/// for the plain `not found`. The look at the disk is blocking, so it runs
/// off the async threads; if it cannot run, there is nothing to add.
async fn near(inner: &Arc<Inner>, path: &Path) -> Option<Near> {
    let workspace = inner.workspace.clone();
    let asked = inner.resolve(path);
    tokio::task::spawn_blocking(move || near_file::near(&workspace, &asked))
        .await
        .ok()
        .flatten()
}

/// The read of `twin` (absolute), a missing module's other spelling, in the
/// asked path's place: its result as a read of it gives it, with a summary
/// that opens with the one line that says so. `data.path` is the twin, as
/// the file tools take it. A twin that cannot be read after all (gone since,
/// too large) is the error that names it.
async fn read_twin(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    twin: &Path,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let Some(spelled) = inner
        .workspace
        .first()
        .map(|root| capabilities_core::workspace_fs::ToolSpelling::new(root).of(twin))
    else {
        return ToolResponse::error(
            err_summary(&SandboxError::NotFound),
            SandboxError::NotFound.to_string(),
        );
    };
    let read = Box::pin(read_at(
        inner,
        record,
        spelled.clone(),
        start_line,
        end_line,
        false,
    ))
    .await;
    let ToolResponse {
        code,
        summary,
        next,
        data: Some(data),
        error: None,
    } = read
    else {
        // The twin's own error, which is the one the model can act on (too
        // large, not text), after a short note that it was the twin read.
        return twin_failed(&spelled, read);
    };
    // The note comes first, so a cut summary loses the end of the read's own
    // words and never the note; a path too long to leave room for the read's
    // words is left out of it (`data.path` has it).
    let named = format!("No file at that path; {spelled:?} is that module, read in its place. ");
    let note = if named.len() <= MAX_SUMMARY_BYTES / 2 {
        named
    } else {
        "No file at that path; the other file of that module is read in its place. ".to_string()
    };
    // Rebuilt through the constructors, which cut the longer summary.
    let summary = format!("{note}{summary}");
    match (code, next) {
        (ToolCode::Truncated, Some(next)) => ToolResponse::truncated(summary, data, next),
        _ => ToolResponse::ok(summary, data),
    }
}

/// The error of a `read` whose twin `spelled` was read in its place and
/// failed: the twin's own error, after a note that names the twin. The note is
/// dropped when the two together would not fit an error (`MAX_ERROR_BYTES`),
/// so no path is ever cut.
fn twin_failed(spelled: &str, read: ToolResponse<ReadData>) -> ToolResponse<ReadData> {
    let summary = read.summary;
    let error = read
        .error
        .unwrap_or_else(|| SandboxError::NotFound.to_string());
    let note = format!("No file at that path; {spelled:?} is that module, and reading it failed: ");
    let said = if note.len() + error.len() <= capabilities_core::MAX_ERROR_BYTES {
        format!("{note}{error}")
    } else {
        error
    };
    ToolResponse::error(summary, said)
}

/// The answer to a `read` of one of this session's saved outputs asked for in
/// the wrong folder, or `None` when `path` is not that. A spill marker names
/// its file relative to the workspace (`.lulu/sessions/<id>/tool-cache/…`),
/// and a model reads the leading `.lulu` as the home folder's, where the same
/// session id has a transcript and no tool cache. The read is refused with the
/// path to pass, not served: the gate judged the path as written.
///
/// It is that case only when `path` ends with a spill path of `layout`, there
/// is nothing at `path`, and the spill is a file in the workspace.
pub(crate) async fn misplaced_spill(
    inner: &Arc<Inner>,
    layout: Option<&capabilities_core::SessionLayout>,
    path: &str,
) -> Option<ToolResponse<ReadData>> {
    let layout = layout?;
    let parts: Vec<&str> = Path::new(path)
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .collect();
    // A proper tail of the path: the spill path itself is read as it is.
    let spill = (1..parts.len())
        .map(|from| parts[from..].join("/"))
        .find(|tail| layout.is_spill_path(tail))?;
    let is_file = |at: std::path::PathBuf| async move {
        tokio::fs::symlink_metadata(at)
            .await
            .is_ok_and(|found| found.is_file())
    };
    let asked = inner.resolve(Path::new(path));
    let saved = inner.resolve(Path::new(&spill));
    if asked == saved || tokio::fs::symlink_metadata(&asked).await.is_ok() || !is_file(saved).await
    {
        return None;
    }
    let error = format!(
        "No file at that path: the saved output is in the workspace, not there. Pass path \
         \"{spill}\"."
    );
    // A path that cannot arrive whole is not written cut: the plain error.
    (error.len() <= capabilities_core::MAX_ERROR_BYTES)
        .then(|| ToolResponse::error("file not found", error))
}

/// Whether `response` ends with a shell line for the model to run through
/// `bash`: the three remedies below (a file too large for `read` at all, a
/// large one with a `grep -n` to find the line, one line too long to show).
/// Each names the tool, in backticks, as the one to run it with; no other
/// text of a `read` does. The `bash` hint (`shell_hint`) is not said of a
/// line this asked for.
pub(crate) fn names_a_shell_line(response: &ToolResponse<ReadData>) -> bool {
    response
        .next
        .iter()
        .chain(&response.error)
        .any(|text| text.contains("`bash`"))
}

/// `path` as one word of a shell line: in single quotes, a quote in it
/// closed, escaped and reopened.
fn shell_word(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

/// The bytes of one long line a remedy asks the shell for at a time: under
/// the size a tool result is moved to a file at
/// (`capabilities_core::spill::OFFLOAD_THRESHOLD`), so the piece arrives
/// whole.
const LONG_LINE_PIECE_BYTES: usize = 3_000;

/// What to do with a file `read` cannot open at all: the shell prints a
/// range of it, or finds the line. `head`, `tail` and `grep` because the
/// manual mode runs those without a question (it asks about `sed`), and the
/// path once, so the words stay whole in an error, which is kept short.
fn through_the_shell(path: &str) -> String {
    format!(
        "Use `bash`: `head -n 400 {} | tail -n 200` prints lines 201 to 400, and `grep -n \
         <word>` on that file finds a line.",
        shell_word(path)
    )
}

/// The `read` result's `N: ` prefix of an excerpt line: its line number.
fn line_number(line: &str) -> Option<usize> {
    let (digits, _) = line.split_once(": ")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The ranges of file lines `excerpt` holds, read from its `N: ` prefixes:
/// consecutive numbers make one range, so a head and a tail are two. This is
/// what the model was really shown, after the character clamp too: the
/// clamp keeps the start and the end of the text and cuts through a line at
/// each side of the gap, and a line that was cut is not counted as shown (a
/// tail that starts mid-line may even start with digits and a colon).
fn shown_ranges(excerpt: &str) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut numbers: Vec<usize> = Vec::new();
    // The numbers of the lines before a gap, less the last: it may be cut.
    let mut keep = |numbers: &mut Vec<usize>, cut_last: bool| {
        let to = numbers.len().saturating_sub(usize::from(cut_last));
        for &n in numbers.get(..to).unwrap_or(&[]) {
            match ranges.last_mut() {
                Some((_, end)) if *end + 1 == n => *end = n,
                _ => ranges.push((n, n)),
            }
        }
        numbers.clear();
    };
    // The line right after a gap starts mid-line, whatever it looks like.
    let mut after_gap = false;
    for line in excerpt.lines() {
        if line.starts_with("…[") && line.contains("chars omitted") {
            keep(&mut numbers, true);
            after_gap = true;
        } else if std::mem::take(&mut after_gap) {
            continue;
        } else if let Some(n) = line_number(line) {
            numbers.push(n);
        }
    }
    keep(&mut numbers, false);
    ranges
}

fn format_file(
    path: String,
    on_disk: &str,
    bytes: Vec<u8>,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let size = bytes.len();
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => return ToolResponse::error("utf-8 decode", error.to_string()),
    };
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if start_line.is_none() && end_line.is_none() && total > MAX_FILE_PREVIEW_LINES {
        return head_and_tail(path, &lines, size);
    }
    let start = start_line.map_or(1, |n| (n.max(1) as usize).min(total));
    let end = end_line.map_or(total, |n| (n.max(1) as usize).min(total));
    // An inverted request (`start_line > end_line`) or a start past EOF would
    // panic a bare slice. Clamp so `lo <= hi <= total` and use `get`, which
    // yields an empty view instead of blowing up the read tool.
    let lo = start.saturating_sub(1).min(total);
    let hi = end.min(total).max(lo);
    let sliced = lines.get(lo..hi).unwrap_or(&[]);
    let numbered: Vec<String> = sliced
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}", start + i))
        .collect();
    let whole = numbered.join("\n");
    // A range whose text is over the excerpt budget stops at the last line
    // that fits: the excerpt is lines `start` to `last_shown`, with no hole in them, and
    // the next call starts at `k + 1`. One line over the budget alone is
    // clamped, and says how to get it.
    if whole.chars().count() <= MAX_EXCERPT_CHARS {
        let data = ReadData {
            path: path.clone(),
            lines: total,
            bytes: size,
            excerpt_ranges: shown_ranges(&whole),
            excerpt: whole,
            excerpt_range: (start, end),
        };
        return ToolResponse::ok(
            format!("FILE {path} (lines {start}-{end} of {total})"),
            data,
        );
    }
    let fits = fitting_count(&numbered);
    if fits > 0 {
        return fitting_lines(path, &lines, &numbered, fits, (start, end), size);
    }
    long_line(path, on_disk, &whole, (start, end), total, size)
}

/// A file over the preview limit, read with no range: its head and its tail,
/// both under the character budget, and the range to read next.
fn head_and_tail(path: String, lines: &[&str], size: usize) -> ToolResponse<ReadData> {
    let total = lines.len();
    let head = &lines[..LARGE_FILE_HEAD];
    let tail = &lines[total.saturating_sub(LARGE_FILE_TAIL)..];
    let head_str: String = head
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}", i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let tail_str: String = tail
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}", total - LARGE_FILE_TAIL + i + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let elided = total - LARGE_FILE_HEAD - LARGE_FILE_TAIL;
    let body = format!(
        "{head_str}\n--- ({elided} lines elided) ---\n--- last {LARGE_FILE_TAIL} lines ---\n{tail_str}"
    );
    let full_label = format!("--- first {LARGE_FILE_HEAD} lines ---");
    // The head as shown: long lines leave fewer than LARGE_FILE_HEAD of
    // them under the character budget, and the label says so.
    let cut_label = |shown: usize| match shown {
        0 => format!("--- first {LARGE_FILE_HEAD} lines: line 1 is over the budget ---"),
        1 => {
            format!("--- first line (of the first {LARGE_FILE_HEAD}; long lines cut the rest) ---")
        }
        shown => format!(
            "--- first {shown} lines (of the first {LARGE_FILE_HEAD}; long lines cut the rest) ---"
        ),
    };
    let head_end_of = |excerpt: &str| match shown_ranges(excerpt).first() {
        Some(&(1, end)) => end.min(LARGE_FILE_HEAD),
        _ => 0,
    };
    let mut excerpt = clamp_excerpt_chars(&format!("{full_label}\n{body}"));
    let mut head_end = head_end_of(&excerpt);
    if head_end < LARGE_FILE_HEAD {
        // Clamped again under the longer label, so the budget holds; the
        // label is then set to the head that clamp left, which is no
        // longer than the label it replaces and leaves the lines as they
        // are.
        let label = cut_label(head_end);
        excerpt = clamp_excerpt_chars(&format!("{label}\n{body}"));
        head_end = head_end_of(&excerpt);
        excerpt = excerpt.replacen(&label, &cut_label(head_end), 1);
    }
    let excerpt_ranges = shown_ranges(&excerpt);
    // The next range starts after the head as shown and ends where the
    // lines that fit one excerpt end: a range over the character budget
    // would be cut again.
    let next_start = head_end + 1;
    let next_end = fitting_end(
        lines,
        next_start,
        (head_end + MAX_FILE_PREVIEW_LINES).min(total - LARGE_FILE_TAIL),
    );
    ToolResponse::truncated(
        format!(
            "FILE {path} (showing {} of {total} lines, {size} bytes)",
            ranges_text(&excerpt_ranges)
        ),
        ReadData {
            path,
            lines: total,
            bytes: size,
            // The span from the first line shown to the last; the lines
            // between the head and the tail are not in it, and
            // `excerpt_ranges` says which are.
            excerpt_range: (1, total),
            excerpt_ranges,
            excerpt,
        },
        // "At most": the excerpt is clamped by characters as well, so
        // long lines leave it with less than the 150.
        format!(
            "The excerpt holds at most the first {LARGE_FILE_HEAD} and the last \
             {LARGE_FILE_TAIL} of the file's {total} lines. Call `read` again with \
             `start_line` and `end_line` for the part you need, at most \
             {MAX_FILE_PREVIEW_LINES} lines and {MAX_EXCERPT_CHARS} characters at a time, \
             starting with `start_line` {next_start} and `end_line` {next_end}."
        ),
    )
}

/// A range over the excerpt budget: its first `fits` lines of `numbered`, and
/// the range that goes on from them.
fn fitting_lines(
    path: String,
    lines: &[&str],
    numbered: &[String],
    fits: usize,
    (start, end): (usize, usize),
    size: usize,
) -> ToolResponse<ReadData> {
    let total = lines.len();
    let last_shown = start + fits - 1;
    let excerpt = numbered[..fits].join("\n");
    let next_end = fitting_end(lines, last_shown + 1, end);
    let data = ReadData {
        path: path.clone(),
        lines: total,
        bytes: size,
        excerpt_ranges: shown_ranges(&excerpt),
        excerpt,
        excerpt_range: (start, last_shown),
    };
    ToolResponse::truncated(
        format!(
            "FILE {path} (lines {start}-{last_shown} of {total}; asked {start}-{end}, stopped at \
             {MAX_EXCERPT_CHARS} characters)"
        ),
        data,
        format!(
            "Lines {start} to {end} are more than {MAX_EXCERPT_CHARS} characters, so the excerpt \
             stops at line {last_shown}; lines {} to {end} were not shown. Call `read` again with \
             `start_line` {} and `end_line` {next_end}.",
            last_shown + 1,
            last_shown + 1
        ),
    )
}

/// Line `start` alone over the excerpt budget: `whole` clamped, and how to
/// cut the rest of the line with the shell.
fn long_line(
    path: String,
    on_disk: &str,
    whole: &str,
    (start, end): (usize, usize),
    total: usize,
    size: usize,
) -> ToolResponse<ReadData> {
    // Line `start` alone is over the budget. `text_search` shows the start of a
    // matching line and no more, so the rest of one long line is cut out with
    // the shell, a piece small enough to come back whole and not as a spill.
    // With `head` and `tail` alone: the manual mode runs those without a
    // question, and asks about `sed` and `cut`.
    let body = clamp_excerpt_chars(whole);
    let data = ReadData {
        path: path.clone(),
        lines: total,
        bytes: size,
        excerpt_ranges: shown_ranges(&body),
        excerpt: body,
        excerpt_range: (start, end),
    };
    let upto = EXCERPT_HEAD_CHARS - 100 + LONG_LINE_PIECE_BYTES;
    let next = format!(
        "Line {start} alone is more than {MAX_EXCERPT_CHARS} characters, so `read` cannot show it \
         whole and a narrower range does not exist. For the next part of it, run `head -n {start} \
         {} | tail -n 1 | head -c {upto} | tail -c {LONG_LINE_PIECE_BYTES}` with `bash`, then \
         raise the `head -c` number by {LONG_LINE_PIECE_BYTES} each time.",
        shell_word(on_disk)
    );
    ToolResponse::truncated(
        format!("FILE {path} (lines {start}-{end} of {total}; excerpt capped, narrow the range)"),
        data,
        next,
    )
}

/// How many of the `numbered` lines (`N: text`), from the first, fit one
/// excerpt together: joined by line ends, at most [`MAX_EXCERPT_CHARS`].
fn fitting_count(numbered: &[String]) -> usize {
    let mut used = 0;
    for (count, line) in numbered.iter().enumerate() {
        used += line.chars().count() + usize::from(count > 0);
        if used > MAX_EXCERPT_CHARS {
            return count;
        }
    }
    numbered.len()
}

/// The last line of `start..=end` (1-based, of `lines`) a range from `start`
/// can end at and still fit one excerpt; `start` itself when even it does not
/// fit (its own remedy says how to get it), and `end` when all of it fits.
fn fitting_end(lines: &[&str], start: usize, end: usize) -> usize {
    let end = end.min(lines.len());
    if start > end {
        return end;
    }
    let numbered: Vec<String> = lines[start - 1..end]
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}", start + i))
        .collect();
    start + fitting_count(&numbered).max(1) - 1
}

/// `ranges` as a summary shows them: `1-100, 1162-1211`.
fn ranges_text(ranges: &[(usize, usize)]) -> String {
    ranges
        .iter()
        .map(|&(from, to)| {
            if from == to {
                from.to_string()
            } else {
                format!("{from}-{to}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;

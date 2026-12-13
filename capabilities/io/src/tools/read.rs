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
use capabilities_core::{ToolCode, MAX_SUMMARY_BYTES};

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn read_at(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    start_line: Option<i64>,
    end_line: Option<i64>,
    follow_twin: bool,
) -> ToolResponse<ReadData> {
    let p = Path::new(&path);
    // The file as a shell line names it: `bash` keeps the directory of an
    // earlier `cd`, so a path relative to the workspace root may not be one
    // there, and an absolute path never reads as an option.
    let on_disk = inner.resolve(p).display().to_string();
    // Without a range a large file is refused on its size alone, before any
    // byte is read; with a range the whole file is still needed to count
    // lines, under the hard ceiling.
    let ranged = start_line.is_some() || end_line.is_some();
    let max_bytes = if ranged {
        MAX_FILE_BYTES
    } else {
        MAX_UNRANGED_READ_BYTES
    };
    let result = match inner.read(p, max_bytes).await {
        Ok(r) => r,
        Err(SandboxError::NotFound) => {
            let summary = err_summary(&SandboxError::NotFound);
            return match near(inner, p).await {
                Some(Near::Twin(twin)) if follow_twin => {
                    read_twin(inner, record, &twin, start_line, end_line).await
                }
                Some(Near::Twin(_)) | None => {
                    ToolResponse::error(summary, SandboxError::NotFound.to_string())
                }
                Some(Near::Said(said)) => ToolResponse::error(summary, said),
            };
        }
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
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
                    format!("DIR {path} ({total} entries; first {DIR_LISTING_CAP} shown)"),
                    data,
                    format!(
                        "Not listed: {} more entries, and a second call lists the same \
                         {DIR_LISTING_CAP}. `read` one of the subdirectories, or find a file by \
                         what it holds with `text_search` and `path` set to this directory.",
                        total - DIR_LISTING_CAP
                    ),
                )
            } else {
                ToolResponse::ok(format!("DIR {path} ({total} entries)"), data)
            }
        }
        ReadOutput::File(bytes) => {
            // What the session saw, for the base of a later write.
            record.saw(&inner.resolve(p), &bytes);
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn line_number(line: &str) -> Option<usize> {
    let (digits, _) = line.split_once(": ")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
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

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn format_file(
    path: String,
    on_disk: &str,
    bytes: Vec<u8>,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let size = bytes.len();
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => return ToolResponse::error("utf-8 decode", e.to_string()),
    };
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if start_line.is_none() && end_line.is_none() && total > MAX_FILE_PREVIEW_LINES {
        let head = &lines[..LARGE_FILE_HEAD];
        let tail = &lines[total.saturating_sub(LARGE_FILE_TAIL)..];
        let head_str: String = head
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{}: {l}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let tail_str: String = tail
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{}: {l}", total - LARGE_FILE_TAIL + i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let elided = total - LARGE_FILE_HEAD - LARGE_FILE_TAIL;
        let body = format!(
            "{head_str}\n--- ({elided} lines elided) ---\n--- last {LARGE_FILE_TAIL} lines ---\n{tail_str}"
        );
        let full_label = format!("--- first {LARGE_FILE_HEAD} lines ---");
        // The head as shown: long lines leave fewer than LARGE_FILE_HEAD of
        // them under the character budget, and the label says so.
        let cut_label = |shown: usize| {
            match shown {
            0 => format!(
                "--- first {LARGE_FILE_HEAD} lines: line 1 is over the budget ---"
            ),
            1 => format!("--- first line (of the first {LARGE_FILE_HEAD}; long lines cut the rest) ---"),
            shown => format!(
                "--- first {shown} lines (of the first {LARGE_FILE_HEAD}; long lines cut the rest) ---"
            ),
        }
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
            &lines,
            next_start,
            (head_end + MAX_FILE_PREVIEW_LINES).min(total - LARGE_FILE_TAIL),
        );
        return ToolResponse::truncated(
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
        );
    }
    let s = start_line.map_or(1, |n| (n.max(1) as usize).min(total));
    let e = end_line.map_or(total, |n| (n.max(1) as usize).min(total));
    // An inverted request (`start_line > end_line`) or a start past EOF would
    // panic a bare slice. Clamp so `lo <= hi <= total` and use `get`, which
    // yields an empty view instead of blowing up the read tool (M11).
    let lo = s.saturating_sub(1).min(total);
    let hi = e.min(total).max(lo);
    let sliced = lines.get(lo..hi).unwrap_or(&[]);
    let numbered: Vec<String> = sliced
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}: {l}", s + i))
        .collect();
    let whole = numbered.join("\n");
    // A range whose text is over the excerpt budget stops at the last line
    // that fits: the excerpt is lines `s` to `k`, with no hole in them, and
    // the next call starts at `k + 1`. One line over the budget alone is
    // clamped, and says how to get it.
    if whole.chars().count() <= MAX_EXCERPT_CHARS {
        let data = ReadData {
            path: path.clone(),
            lines: total,
            bytes: size,
            excerpt_ranges: shown_ranges(&whole),
            excerpt: whole,
            excerpt_range: (s, e),
        };
        return ToolResponse::ok(format!("FILE {path} (lines {s}-{e} of {total})"), data);
    }
    let fits = fitting_count(&numbered);
    if fits > 0 {
        let k = s + fits - 1;
        let excerpt = numbered[..fits].join("\n");
        let next_end = fitting_end(&lines, k + 1, e);
        let data = ReadData {
            path: path.clone(),
            lines: total,
            bytes: size,
            excerpt_ranges: shown_ranges(&excerpt),
            excerpt,
            excerpt_range: (s, k),
        };
        return ToolResponse::truncated(
            format!(
                "FILE {path} (lines {s}-{k} of {total}; asked {s}-{e}, stopped at \
                 {MAX_EXCERPT_CHARS} characters)"
            ),
            data,
            format!(
                "Lines {s} to {e} are more than {MAX_EXCERPT_CHARS} characters, so the excerpt \
                 stops at line {k}; lines {} to {e} were not shown. Call `read` again with \
                 `start_line` {} and `end_line` {next_end}.",
                k + 1,
                k + 1
            ),
        );
    }
    // Line `s` alone is over the budget. `text_search` shows the start of a
    // matching line and no more, so the rest of one long line is cut out with
    // the shell, a piece small enough to come back whole and not as a spill.
    // With `head` and `tail` alone: the manual mode runs those without a
    // question, and asks about `sed` and `cut`.
    let body = clamp_excerpt_chars(&whole);
    let data = ReadData {
        path: path.clone(),
        lines: total,
        bytes: size,
        excerpt_ranges: shown_ranges(&body),
        excerpt: body,
        excerpt_range: (s, e),
    };
    let upto = EXCERPT_HEAD_CHARS - 100 + LONG_LINE_PIECE_BYTES;
    let next = format!(
        "Line {s} alone is more than {MAX_EXCERPT_CHARS} characters, so `read` cannot show it \
         whole and a narrower range does not exist. For the next part of it, run `head -n {s} \
         {} | tail -n 1 | head -c {upto} | tail -c {LONG_LINE_PIECE_BYTES}` with `bash`, then \
         raise the `head -c` number by {LONG_LINE_PIECE_BYTES} each time.",
        shell_word(on_disk)
    );
    ToolResponse::truncated(
        format!("FILE {path} (lines {s}-{e} of {total}; excerpt capped, narrow the range)"),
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn fitting_end(lines: &[&str], start: usize, end: usize) -> usize {
    let end = end.min(lines.len());
    if start > end {
        return end;
    }
    let numbered: Vec<String> = lines[start - 1..end]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}: {l}", start + i))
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use capabilities_core::ToolCode;
    use std::path::PathBuf;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            // The clock alone is not unique: macOS reports microseconds, so
            // two tests starting together would share (and delete) one dir.
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let mut p = std::env::temp_dir();
            p.push(format!(
                "lulu-read-test-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn workspace() -> (Arc<Inner>, TempDir) {
        let dir = TempDir::new();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.0.clone()]));
        (inner, dir)
    }

    fn lines(n: usize) -> String {
        use std::fmt::Write as _;
        (1..=n).fold(String::new(), |mut out, i| {
            let _ = writeln!(out, "line {i}");
            out
        })
    }

    #[tokio::test]
    async fn a_small_file_comes_back_whole_with_numbered_lines() {
        let (inner, dir) = workspace();
        std::fs::write(dir.0.join("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
        let out = run_read(&inner, &ChangeRecord::default(), "a.txt".into(), None, None).await;
        assert_eq!(out.code, ToolCode::Ok);
        assert_eq!(out.summary, "FILE a.txt (lines 1-3 of 3)");
        let data = out.data.unwrap();
        assert_eq!(data.lines, 3);
        assert_eq!(data.excerpt_range, (1, 3));
        assert_eq!(data.excerpt_ranges, [(1, 3)]);
        assert_eq!(data.excerpt, "1: alpha\n2: beta\n3: gamma");
    }

    /// A `read` is known to have sent the model to the shell exactly when its
    /// result says to run a line with `bash`: a file too large to open whole,
    /// and one line too long to show. A whole read, a head and tail with the
    /// next `read` to make, and a directory do not.
    #[tokio::test]
    async fn only_a_read_that_asks_for_a_shell_line_names_one() {
        let (inner, dir) = workspace();
        let read = |name: &'static str, start: Option<i64>, end: Option<i64>| {
            let inner = inner.clone();
            async move { run_read(&inner, &ChangeRecord::default(), name.into(), start, end).await }
        };
        std::fs::write(dir.0.join("a.txt"), "alpha\n").unwrap();
        assert!(!names_a_shell_line(&read("a.txt", None, None).await));
        assert!(!names_a_shell_line(&read(".", None, None).await));
        std::fs::write(dir.0.join("long.txt"), lines(MAX_FILE_PREVIEW_LINES + 40)).unwrap();
        let capped = read("long.txt", None, None).await;
        assert_eq!(capped.code, ToolCode::Truncated);
        assert!(!names_a_shell_line(&capped), "{:?}", capped.next);

        // Refused on its size: the `grep -n` line.
        let over = MAX_UNRANGED_READ_BYTES as usize + 1;
        std::fs::write(dir.0.join("huge.bin"), vec![b'x'; over]).unwrap();
        let huge = read("huge.bin", None, None).await;
        assert!(names_a_shell_line(&huge), "{:?}", huge.next);
        // One line over the excerpt budget: the `head -n` line.
        let one_line = read("huge.bin", Some(1), Some(1)).await;
        assert!(names_a_shell_line(&one_line), "{:?}", one_line.next);
    }

    #[tokio::test]
    async fn a_line_range_is_clamped_and_never_panics() {
        let (inner, dir) = workspace();
        std::fs::write(dir.0.join("r.txt"), lines(10)).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "r.txt".into(),
            Some(3),
            Some(4),
        )
        .await;
        let data = out.data.unwrap();
        assert_eq!(data.excerpt_range, (3, 4));
        assert_eq!(data.excerpt_ranges, [(3, 4)]);
        assert_eq!(data.excerpt, "3: line 3\n4: line 4");
        // Past the end, below one, and inverted all clamp to something sane.
        let past = run_read(
            &inner,
            &ChangeRecord::default(),
            "r.txt".into(),
            Some(8),
            Some(50),
        )
        .await;
        assert_eq!(past.data.unwrap().excerpt_range, (8, 10));
        let low = run_read(
            &inner,
            &ChangeRecord::default(),
            "r.txt".into(),
            Some(-5),
            Some(2),
        )
        .await;
        assert_eq!(low.data.unwrap().excerpt_range, (1, 2));
        let inverted = run_read(
            &inner,
            &ChangeRecord::default(),
            "r.txt".into(),
            Some(6),
            Some(2),
        )
        .await;
        assert_eq!(inverted.code, ToolCode::Ok);
        assert!(inverted.data.unwrap().excerpt.is_empty());
    }

    #[tokio::test]
    async fn a_long_file_shows_its_head_and_tail_and_says_so() {
        let (inner, dir) = workspace();
        let n = MAX_FILE_PREVIEW_LINES + 40;
        std::fs::write(dir.0.join("long.txt"), lines(n)).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "long.txt".into(),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Truncated);
        // The summary says which lines it shows, not only how many there are.
        assert!(
            out.summary.starts_with(&format!(
                "FILE long.txt (showing 1-{LARGE_FILE_HEAD}, {}-{n} of {n} lines, ",
                n - LARGE_FILE_TAIL + 1
            )),
            "{}",
            out.summary
        );
        // The remedy is the next call, with the first range to ask for.
        let next = out
            .next
            .clone()
            .expect("a capped read says what to do next");
        assert!(
            next.contains(&format!(
                "`start_line` {} and `end_line` {}",
                LARGE_FILE_HEAD + 1,
                n - LARGE_FILE_TAIL
            )),
            "{next}"
        );
        assert!(next.contains(&format!("the file's {n} lines")), "{next}");
        let data = out.data.unwrap();
        assert_eq!(data.lines, n);
        // What was shown is the head and the tail, said as two ranges: the
        // span `excerpt_range` alone would read as the whole file.
        assert_eq!(
            data.excerpt_ranges,
            [(1, LARGE_FILE_HEAD), (n - LARGE_FILE_TAIL + 1, n)]
        );
        assert!(data
            .excerpt
            .starts_with(&format!("--- first {LARGE_FILE_HEAD} lines ---")));
        assert!(data.excerpt.contains(&format!(
            "({} lines elided)",
            n - LARGE_FILE_HEAD - LARGE_FILE_TAIL
        )));
        assert!(data.excerpt.ends_with(&format!("{n}: line {n}")));
        // A range on the same file is served in full.
        let ranged = run_read(
            &inner,
            &ChangeRecord::default(),
            "long.txt".into(),
            Some(1),
            Some(5),
        )
        .await;
        assert_eq!(ranged.code, ToolCode::Ok);
    }

    /// Lines of about 150 characters: the character budget cuts the head
    /// short of 100 lines. The label and the next range say where it ends.
    #[tokio::test]
    async fn a_long_file_of_long_lines_names_the_head_it_shows() {
        let (inner, dir) = workspace();
        let n = MAX_FILE_PREVIEW_LINES + 40;
        use std::fmt::Write as _;
        let text = (1..=n).fold(String::new(), |mut text, i| {
            let _ = writeln!(text, "line {i} {}", "w".repeat(140));
            text
        });
        std::fs::write(dir.0.join("wide.txt"), text).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "wide.txt".into(),
            None,
            None,
        )
        .await;
        let next = out.next.clone().expect("a next range");
        let data = out.data.unwrap();
        let head_end = data.excerpt_ranges[0].1;
        assert_eq!(data.excerpt_ranges[0].0, 1);
        assert!(head_end < LARGE_FILE_HEAD, "{:?}", data.excerpt_ranges);
        assert!(
            data.excerpt.starts_with(&format!(
                "--- first {head_end} lines (of the first {LARGE_FILE_HEAD}; long lines cut the rest) ---"
            )),
            "{}",
            &data.excerpt[..120]
        );
        assert!(
            next.contains(&format!("`start_line` {} and", head_end + 1)),
            "{next}"
        );
        // The relabelled excerpt is no longer than the clamp allows.
        let budget = clamp_excerpt_chars(&"x".repeat(MAX_EXCERPT_CHARS * 2))
            .chars()
            .count();
        assert!(data.excerpt.chars().count() <= budget);

        // A first line over the whole budget: no head line is shown, and the
        // label and the next range say so.
        let text = format!("{}\n{}", "z".repeat(MAX_EXCERPT_CHARS * 2), lines(n - 1));
        std::fs::write(dir.0.join("wider.txt"), text).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "wider.txt".into(),
            None,
            None,
        )
        .await;
        let next = out.next.clone().expect("a next range");
        let data = out.data.unwrap();
        assert!(
            data.excerpt.starts_with(&format!(
                "--- first {LARGE_FILE_HEAD} lines: line 1 is over the budget ---"
            )),
            "{}",
            &data.excerpt[..80]
        );
        assert!(next.contains("`start_line` 1 and"), "{next}");
    }

    #[tokio::test]
    async fn a_huge_file_is_refused_without_a_range() {
        let (inner, dir) = workspace();
        // One byte over the cap: refused on its size, without being read, so
        // there is no content hash; exactly at the cap it is served whole.
        let over = MAX_UNRANGED_READ_BYTES as usize + 1;
        std::fs::write(dir.0.join("huge.bin"), vec![b'x'; over]).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "huge.bin".into(),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Truncated);
        assert!(
            out.summary.contains("pass start_line/end_line"),
            "{}",
            out.summary
        );
        let next = out
            .next
            .clone()
            .expect("a refused read says what to do next");
        assert!(
            next.contains(&format!(
                "`start_line` 1 and `end_line` {MAX_FILE_PREVIEW_LINES}"
            )),
            "{next}"
        );
        // `text_search` skips a file this large, so the remedy does not name it.
        let on_disk = dir.0.join("huge.bin");
        assert!(
            next.contains(&format!("`grep -n <word> '{}'`", on_disk.display())),
            "{next}"
        );
        assert!(!next.contains("text_search"), "{next}");
        let data = out.data.unwrap();
        assert_eq!(data.bytes, over);
        assert!(data.excerpt.is_empty());
        let at_cap = "x".repeat(MAX_UNRANGED_READ_BYTES as usize - 1) + "\n";
        std::fs::write(dir.0.join("at_cap.txt"), &at_cap).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "at_cap.txt".into(),
            None,
            None,
        )
        .await;
        // Served, not refused: its one long line is clamped to the excerpt
        // budget, which makes the read a capped payload, so it is `truncated`.
        assert_eq!(out.code, ToolCode::Truncated);
        assert_eq!(out.data.unwrap().bytes, at_cap.len());
        // A range on the over-cap file is still served (it sits under the
        // hard ceiling), and the ceiling itself is a plain error.
        let ranged = run_read(
            &inner,
            &ChangeRecord::default(),
            "huge.bin".into(),
            Some(1),
            Some(1),
        )
        .await;
        // Its one line is over the excerpt budget, so the served range is clamped.
        assert_eq!(ranged.code, ToolCode::Truncated);
        assert_eq!(ranged.data.unwrap().bytes, over);
        let ceiling = match inner
            .read(Path::new("huge.bin"), MAX_UNRANGED_READ_BYTES)
            .await
            .unwrap()
        {
            ReadOutput::TooLarge(size) => size as usize,
            other => panic!("expected TooLarge, got {other:?}"),
        };
        assert_eq!(ceiling, over);
    }

    #[tokio::test]
    async fn a_range_clamped_to_the_excerpt_budget_is_truncated() {
        // One line over the excerpt budget: a ranged read that serves it
        // clamped is a capped payload, so the code says `truncated`, not `ok`.
        let (inner, dir) = workspace();
        std::fs::write(dir.0.join("wide.txt"), "x".repeat(MAX_EXCERPT_CHARS * 2)).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "wide.txt".into(),
            Some(1),
            Some(1),
        )
        .await;
        assert_eq!(out.code, ToolCode::Truncated, "{}", out.summary);
        assert!(out.summary.contains("narrow the range"), "{}", out.summary);
        // One line has no narrower range, so the remedy is another tool.
        let next = out
            .next
            .clone()
            .expect("a clamped read says what to do next");
        assert!(next.contains("Line 1 alone"), "{next}");
        // By its absolute path, since `bash` may have left the root, and a
        // piece that comes back whole.
        let on_disk = dir.0.join("wide.txt");
        assert!(
            next.contains(&format!(
                "`head -n 1 '{}' | tail -n 1 | head -c 11900 | tail -c 3000`",
                on_disk.display()
            )),
            "{next}"
        );
        let data = out.data.unwrap();
        assert!(data.excerpt.contains("chars omitted"));
        assert_eq!(data.excerpt_range, (1, 1));
        // Both ends of the one line are cut through: no line was shown whole.
        assert!(data.excerpt_ranges.is_empty(), "{:?}", data.excerpt_ranges);
    }

    /// The ranges are read from what the excerpt holds after the size clamp:
    /// the lines at each side of the gap were cut through, so they are not
    /// counted, and every line of a range is in the excerpt whole. A head
    /// and a tail of wide lines is clamped so (a range stops before the
    /// budget instead), and the summary names the ranges it shows.
    #[tokio::test]
    async fn the_ranges_of_a_clamped_excerpt_are_the_lines_it_holds_whole() {
        let (inner, dir) = workspace();
        let n = MAX_FILE_PREVIEW_LINES + 50;
        let line = "y".repeat(200);
        std::fs::write(
            dir.0.join("wide_lines.txt"),
            vec![line.clone(); n].join("\n"),
        )
        .unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "wide_lines.txt".into(),
            None,
            None,
        )
        .await;
        let data = out.data.unwrap();
        let [head, tail] = data.excerpt_ranges[..] else {
            panic!("a head and a tail: {:?}", data.excerpt_ranges);
        };
        assert_eq!(head.0, 1);
        assert_eq!(tail.1, n);
        assert!(
            out.summary.starts_with(&format!(
                "FILE wide_lines.txt (showing 1-{}, {}-{n} of {n} lines",
                head.1, tail.0
            )),
            "{}",
            out.summary
        );
        assert!(head.1 < tail.0 - 1, "a gap lies between: {head:?} {tail:?}");
        for n in (head.0..=head.1).chain(tail.0..=tail.1) {
            assert!(data.excerpt.contains(&format!("{n}: {line}")), "line {n}");
        }
    }

    #[test]
    fn shown_ranges_ignore_what_is_not_a_numbered_line() {
        assert_eq!(shown_ranges(""), []);
        assert_eq!(shown_ranges("1: a\n2: b\n4: d"), [(1, 2), (4, 4)]);
        // A line whose text looks numbered is read by its own prefix; headers
        // and the marker of a gap are not lines.
        let text = "--- first 2 lines ---\n1: 7: x\n2: \n--- (3 lines elided) ---\n6: z";
        assert_eq!(shown_ranges(text), [(1, 2), (6, 6)]);
        // A tail cut mid-line (`247: ` cut to `7: `) is not a line.
        let cut = "1: a\n2: b\n…[40 chars omitted — hint]…\n7: line 247\n248: l";
        assert_eq!(shown_ranges(cut), [(1, 1), (248, 248)]);
    }

    /// A path goes into a shell line as one word, whatever is in it.
    #[test]
    fn a_path_in_a_remedy_is_one_shell_word() {
        assert_eq!(shell_word("a b.txt"), "'a b.txt'");
        assert_eq!(shell_word("it's.txt"), "'it'\\''s.txt'");
        let remedy = through_the_shell("/ws/logs/big one.log");
        assert!(
            remedy.contains("`head -n 400 '/ws/logs/big one.log' | tail -n 200`"),
            "{remedy}"
        );
        // A failed call's error is kept to 400 bytes: with a long path the
        // shell line still arrives whole.
        let long = format!("/{}", "directory/".repeat(20));
        let lead = format!(
            "The file is {} bytes, over the {MAX_FILE_BYTES}-byte read ceiling. ",
            u64::MAX
        );
        assert!(lead.len() + through_the_shell(&long).len() <= 400);
    }

    /// Ten lines over the excerpt budget together: the excerpt is the lines
    /// from the start that fit, with no hole, and the next call starts after
    /// them. Session 1ead766d read five ranges of 270 to 390 lines, and the
    /// clamp left a hole in the middle of each; the next call it named was
    /// the first half of the range, lines it had already shown.
    #[tokio::test]
    async fn a_clamped_range_of_several_lines_stops_at_the_last_line_that_fits() {
        let (inner, dir) = workspace();
        let line = "y".repeat(MAX_EXCERPT_CHARS / 5);
        std::fs::write(dir.0.join("wide_lines.txt"), vec![line; 10].join("\n")).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "wide_lines.txt".into(),
            Some(3),
            Some(10),
        )
        .await;
        assert_eq!(out.code, ToolCode::Truncated, "{}", out.summary);
        assert_eq!(
            out.summary,
            "FILE wide_lines.txt (lines 3-6 of 10; asked 3-10, stopped at 12000 characters)"
        );
        let next = out.next.expect("a clamped read says what to do next");
        assert!(next.contains("lines 7 to 10 were not shown"), "{next}");
        assert!(next.contains("`start_line` 7 and `end_line` 10"), "{next}");
        let data = out.data.unwrap();
        assert_eq!(data.excerpt_range, (3, 6));
        assert_eq!(data.excerpt_ranges, [(3, 6)]);
        assert!(
            !data.excerpt.contains("omitted"),
            "no hole: {}",
            data.excerpt
        );
    }

    #[tokio::test]
    async fn a_directory_over_the_listing_cap_is_truncated() {
        let (inner, dir) = workspace();
        std::fs::create_dir(dir.0.join("many")).unwrap();
        for i in 0..=DIR_LISTING_CAP {
            std::fs::write(dir.0.join(format!("many/f{i:03}.txt")), "").unwrap();
        }
        let out = run_read(&inner, &ChangeRecord::default(), "many".into(), None, None).await;
        assert_eq!(out.code, ToolCode::Truncated, "{}", out.summary);
        // A listing cannot be paged, and the remedy does not pretend it can.
        let next = out
            .next
            .clone()
            .expect("a cut listing says what to do next");
        assert!(next.contains("Not listed: 1 more entries"), "{next}");
        assert!(next.contains("subdirectories"), "{next}");
        let data = out.data.unwrap();
        assert_eq!(data.lines, DIR_LISTING_CAP + 1);
        assert_eq!(data.excerpt_range, (1, DIR_LISTING_CAP));
        assert_eq!(data.excerpt.lines().count(), DIR_LISTING_CAP);
    }

    #[tokio::test]
    async fn a_directory_listing_within_the_cap_is_ok() {
        let (inner, dir) = workspace();
        std::fs::create_dir(dir.0.join("few")).unwrap();
        std::fs::write(dir.0.join("few/a.txt"), "").unwrap();
        let out = run_read(&inner, &ChangeRecord::default(), "few".into(), None, None).await;
        assert_eq!(out.code, ToolCode::Ok);
    }

    #[tokio::test]
    async fn a_directory_lists_its_entries() {
        let (inner, dir) = workspace();
        std::fs::create_dir(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("sub/one.rs"), "").unwrap();
        std::fs::write(dir.0.join("sub/two.rs"), "").unwrap();
        let out = run_read(&inner, &ChangeRecord::default(), "sub".into(), None, None).await;
        assert_eq!(out.code, ToolCode::Ok);
        assert_eq!(out.summary, "DIR sub (2 entries)");
        let data = out.data.unwrap();
        assert!(data.excerpt_ranges.is_empty(), "entries are not file lines");
        assert!(data.excerpt.contains("one.rs") && data.excerpt.contains("two.rs"));
    }

    #[tokio::test]
    async fn missing_and_binary_are_errors_and_outside_is_read() {
        let (inner, dir) = workspace();
        let missing = run_read(
            &inner,
            &ChangeRecord::default(),
            "nope.txt".into(),
            None,
            None,
        )
        .await;
        assert_eq!(missing.code, ToolCode::Error);
        assert!(missing.error.is_some());
        std::fs::write(dir.0.join("bin.dat"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        let binary = run_read(
            &inner,
            &ChangeRecord::default(),
            "bin.dat".into(),
            None,
            None,
        )
        .await;
        assert_eq!(binary.code, ToolCode::Error);
        assert_eq!(binary.summary, "utf-8 decode");
        // Beyond the workspace is the gate's to decide, before the call runs.
        let beside = TempDir::new();
        std::fs::write(beside.0.join("notes.txt"), "beside\n").unwrap();
        let outside = run_read(
            &inner,
            &ChangeRecord::default(),
            beside.0.join("notes.txt").display().to_string(),
            None,
            None,
        )
        .await;
        assert_eq!(outside.code, ToolCode::Ok, "{:?}", outside.error);
        assert!(outside.data.expect("a file").excerpt.contains("beside"));
    }

    /// A saved output asked for under another folder (the home folder's
    /// `.lulu`, as a model reads the marker's relative path) is answered with
    /// the path to pass. Nothing else is: a spill that is not there, a file
    /// that is at the path asked for, another session's spill, the right path.
    #[tokio::test]
    async fn a_saved_output_asked_for_in_the_wrong_folder_names_the_path_to_pass() {
        let (inner, dir) = workspace();
        let layout =
            capabilities_core::SessionLayout::under(Path::new(".lulu/sessions"), "s1").unwrap();
        let spill = ".lulu/sessions/s1/tool-cache/run-1-call_1.txt";
        std::fs::create_dir_all(dir.0.join(".lulu/sessions/s1/tool-cache")).unwrap();
        std::fs::write(dir.0.join(spill), "{}\n").unwrap();
        let home = TempDir::new();
        let asked = |tail: &str| home.0.join(tail).display().to_string();

        let refused = misplaced_spill(&inner, Some(&layout), &asked(spill))
            .await
            .expect("a misplaced spill is refused");
        assert_eq!(refused.code, ToolCode::Error);
        assert_eq!(refused.summary, "file not found");
        assert_eq!(
            refused.error.as_deref(),
            Some(
                "No file at that path: the saved output is in the workspace, not there. Pass \
                 path \".lulu/sessions/s1/tool-cache/run-1-call_1.txt\"."
            )
        );

        // The path as the marker gives it, relative or in full, is read.
        let in_full = dir.0.join(spill).display().to_string();
        for right in [spill, in_full.as_str()] {
            assert!(misplaced_spill(&inner, Some(&layout), right)
                .await
                .is_none());
        }
        // No spill of that name in the workspace: nothing to point at.
        let gone = asked(".lulu/sessions/s1/tool-cache/run-9-call_9.txt");
        assert!(misplaced_spill(&inner, Some(&layout), &gone)
            .await
            .is_none());
        // Another session's spill, and a path that is no spill, are not ours.
        for other in [
            asked(".lulu/sessions/s2/tool-cache/run-1-call_1.txt"),
            asked("src/lib.rs"),
        ] {
            assert!(misplaced_spill(&inner, Some(&layout), &other)
                .await
                .is_none());
        }
        // A file that is where the model asked is the one it gets.
        std::fs::create_dir_all(home.0.join(".lulu/sessions/s1/tool-cache")).unwrap();
        std::fs::write(home.0.join(spill), "there\n").unwrap();
        assert!(misplaced_spill(&inner, Some(&layout), &asked(spill))
            .await
            .is_none());
        // Without a session there is no layout, and no answer of this kind.
        assert!(misplaced_spill(&inner, None, &gone).await.is_none());
    }

    /// What a `read` of `path` says when nothing is there (the plain error is
    /// `not found`).
    async fn said_of(inner: &Arc<Inner>, path: &str) -> String {
        let out = run_read(inner, &ChangeRecord::default(), path.into(), None, None).await;
        assert_eq!(out.code, ToolCode::Error);
        assert_eq!(out.summary, "file not found");
        out.error.expect("an error says why")
    }

    fn touch(dir: &TempDir, path: &str) {
        let at = dir.0.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, "x\n").unwrap();
    }

    /// The read of `path`, a missing module whose twin is there: the twin's
    /// content, with `data.path` the twin and a summary that says so.
    async fn read_in_place_of(inner: &Arc<Inner>, path: &str, twin: &str) {
        let out = run_read(inner, &ChangeRecord::default(), path.into(), None, None).await;
        assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
        assert!(
            out.summary.starts_with(&format!(
                "No file at that path; \"{twin}\" is that module, read in its place. FILE {twin} "
            )),
            "{}",
            out.summary
        );
        let data = out.data.expect("the twin's content");
        assert_eq!(data.path, twin);
        assert!(data.excerpt.contains("1: x"), "{}", data.excerpt);
    }

    #[tokio::test]
    async fn a_module_asked_as_mod_rs_reads_the_file_that_is_there() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime.rs");
        touch(&dir, "src/runtime/turn.rs");
        read_in_place_of(&inner, "src/runtime/mod.rs", "src/runtime.rs").await;
    }

    #[tokio::test]
    async fn a_module_asked_as_a_file_reads_its_mod_rs() {
        let (inner, dir) = workspace();
        touch(&dir, "src/turn/mod.rs");
        read_in_place_of(&inner, "src/turn.rs", "src/turn/mod.rs").await;
    }

    #[tokio::test]
    async fn the_twin_is_named_as_the_file_tools_take_the_path() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime.rs");
        let absolute = dir.0.join("src/runtime/mod.rs").display().to_string();
        // Relative to the workspace, however the path was asked.
        read_in_place_of(&inner, &absolute, "src/runtime.rs").await;
    }

    /// A range asked of the missing module is the range of its twin.
    #[tokio::test]
    async fn a_range_of_a_missing_module_is_the_range_of_its_twin() {
        let (inner, dir) = workspace();
        std::fs::create_dir_all(dir.0.join("src")).unwrap();
        std::fs::write(dir.0.join("src/views.rs"), lines(10)).unwrap();
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "src/views/mod.rs".into(),
            Some(3),
            Some(4),
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
        let data = out.data.expect("the twin's lines");
        assert_eq!(data.path, "src/views.rs");
        assert_eq!(data.excerpt, "3: line 3\n4: line 4");
    }

    #[tokio::test]
    async fn a_near_miss_names_the_sibling() {
        let (inner, dir) = workspace();
        touch(&dir, "src/tool_dispatch.rs");
        touch(&dir, "src/unrelated.rs");
        assert_eq!(
            said_of(&inner, "src/tool_dispatches.rs").await,
            "No file at that path. Similar names in that folder: \"src/tool_dispatch.rs\"."
        );
        // The same stem with another extension is near as well.
        touch(&dir, "docs/guide.md");
        assert_eq!(
            said_of(&inner, "docs/guide.txt").await,
            "No file at that path. Similar names in that folder: \"docs/guide.md\"."
        );
    }

    #[tokio::test]
    async fn two_close_names_come_best_first_and_in_a_stable_order() {
        let (inner, dir) = workspace();
        // Asked: `turn_loop.rs`. The same stem ranks above one edit, and two
        // names of one rank go by name.
        touch(&dir, "src/turn_loops.rs");
        touch(&dir, "src/turn_loop.py");
        touch(&dir, "src/turn_loop.md");
        let said = said_of(&inner, "src/turn_loop.rs").await;
        assert_eq!(
            said,
            "No file at that path. Similar names in that folder: \"src/turn_loop.md\", \
             \"src/turn_loop.py\"."
        );
        assert_eq!(said_of(&inner, "src/turn_loop.rs").await, said);
    }

    #[tokio::test]
    async fn a_folder_close_in_name_is_named_with_a_slash() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime/turn.rs");
        assert_eq!(
            said_of(&inner, "src/runtime.rs").await,
            "No file at that path. Similar names in that folder: \"src/runtime/\"."
        );
    }

    #[tokio::test]
    async fn nothing_close_lists_the_folder() {
        let (inner, dir) = workspace();
        touch(&dir, "src/alpha.rs");
        touch(&dir, "src/omega.rs");
        touch(&dir, "src/views/mod.rs");
        assert_eq!(
            said_of(&inner, "src/tool_dispatch.rs").await,
            "No file at that path, and no close name. \"src\" holds: \"alpha.rs\", \
             \"omega.rs\", \"views/\"."
        );
        // A name too short to compare by edits lists the folder as well.
        touch(&dir, "src/lib.rs");
        assert_eq!(
            said_of(&inner, "src/abc.rs").await,
            "No file at that path, and no close name. \"src\" holds: \"alpha.rs\", \
             \"lib.rs\", \"omega.rs\", \"views/\"."
        );
    }

    /// A folder that is not there lists the nearest one above it.
    #[tokio::test]
    async fn a_missing_folder_lists_the_nearest_folder_above_it() {
        let (inner, dir) = workspace();
        touch(&dir, "src/lib.rs");
        touch(&dir, "src/agent/turn.rs");
        assert_eq!(
            said_of(&inner, "src/agent/runtime/loop.rs").await,
            "No file at that path, and no folder \"src/agent/runtime\". The nearest folder \
             there, \"src/agent\", holds: \"turn.rs\"."
        );
        assert_eq!(
            said_of(&inner, "nowhere/deeper/lib.rs").await,
            "No file at that path, and no folder \"nowhere/deeper\". The nearest folder there, \
             \".\", holds: \"src/\"."
        );
    }

    /// A folder of more names than fit an error lists the first ones and
    /// says how many more there are.
    #[tokio::test]
    async fn a_long_listing_is_cut_to_the_error_and_counts_the_rest() {
        let (inner, dir) = workspace();
        for n in 0..100 {
            touch(&dir, &format!("src/file_{n:03}.txt"));
        }
        let said = said_of(&inner, "src/zz.rs").await;
        assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
        assert!(
            said.starts_with(
                "No file at that path, and no close name. \"src\" holds: \"file_000.txt\", "
            ),
            "{said}"
        );
        let shown = said.matches("file_").count();
        assert!(
            said.ends_with(&format!(" and {} more.", 100 - shown)),
            "{said}"
        );
    }

    #[tokio::test]
    async fn hidden_and_ignored_names_are_not_offered() {
        let (inner, dir) = workspace();
        touch(&dir, "src/.tool_dispatch.rs");
        touch(&dir, "src/tool_dispatch.rs");
        std::fs::write(dir.0.join("src/.gitignore"), "tool_dispatch.rs\n").unwrap();
        assert_eq!(said_of(&inner, "src/tool_dispatches.rs").await, "not found");
    }

    /// The hint is kept to the error size: a name is dropped from the end
    /// until it fits, and one that cannot fit is not written cut.
    #[tokio::test]
    async fn the_hint_is_never_longer_than_an_error_may_be() {
        let (inner, dir) = workspace();
        // Two names of 150 characters in a folder of 100 do not fit one
        // error together; the first does.
        let folder = "d".repeat(100);
        let first = format!("{}a.rs", "n".repeat(150));
        let second = format!("{}b.rs", "n".repeat(150));
        touch(&dir, &format!("{folder}/{first}"));
        touch(&dir, &format!("{folder}/{second}"));
        let said = said_of(&inner, &format!("{folder}/{}c.rs", "n".repeat(150))).await;
        assert!(said.len() <= capabilities_core::MAX_ERROR_BYTES, "{said}");
        assert_eq!(
            said,
            format!("No file at that path. Similar names in that folder: \"{folder}/{first}\".")
        );
        // Not even one name fits: the plain error.
        let folder = "e".repeat(200);
        let long = format!("{}a.rs", "n".repeat(250));
        touch(&dir, &format!("{folder}/{long}"));
        assert_eq!(
            said_of(&inner, &format!("{folder}/{}b.rs", "n".repeat(250))).await,
            "not found"
        );
    }

    #[tokio::test]
    async fn nothing_outside_the_workspace_is_named() {
        let (inner, _dir) = workspace();
        let beside = TempDir::new();
        touch(&beside, "src/runtime.rs");
        touch(&beside, "src/tool_dispatch.rs");
        let asked = |path: &str| beside.0.join(path).display().to_string();
        assert_eq!(
            said_of(&inner, &asked("src/runtime/mod.rs")).await,
            "not found"
        );
        assert_eq!(
            said_of(&inner, &asked("src/tool_dispatches.rs")).await,
            "not found"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlinked_folder_or_file_is_not_named() {
        let (inner, dir) = workspace();
        let beside = TempDir::new();
        touch(&beside, "tool_dispatch.rs");
        touch(&beside, "runtime.rs");
        std::os::unix::fs::symlink(&beside.0, dir.0.join("linked")).unwrap();
        assert_eq!(
            said_of(&inner, "linked/tool_dispatches.rs").await,
            "not found"
        );
        assert_eq!(said_of(&inner, "linked/runtime/mod.rs").await, "not found");
        // A link to a file is not a file to name either: it is not read as
        // the module's twin, and the listing of the folder it is in does not
        // list it (the folder holds `real/` and the links).
        touch(&dir, "real/runtime.rs");
        std::os::unix::fs::symlink(dir.0.join("real/runtime.rs"), dir.0.join("agent.rs")).unwrap();
        assert_eq!(
            said_of(&inner, "agent/mod.rs").await,
            "No file at that path, and no folder \"agent\". The nearest folder there, \".\", \
             holds: \"real/\"."
        );
    }

    /// A link ends the look: the folder it is in is not listed in its place,
    /// and what it leads to is not climbed past to the folder above.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_linked_folder_inside_the_workspace_is_not_listed() {
        let (inner, dir) = workspace();
        touch(&dir, "real/secret.rs");
        touch(&dir, "top.rs");
        std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("alias")).unwrap();
        assert_eq!(said_of(&inner, "alias/gone/x.rs").await, "not found");
    }

    /// A twin that is under the workspace's `.lulu` is not read in the place of
    /// a path that does not name it.
    #[tokio::test]
    async fn a_twin_in_the_lulu_folder_is_not_read() {
        let (inner, dir) = workspace();
        touch(&dir, ".lulu/mod.rs");
        assert_eq!(said_of(&inner, ".lulu.rs").await, "not found");
    }

    /// A twin with a hidden part below the workspace root is not read in the
    /// place of the path asked (the gate judged that path, not this one): it is
    /// named, for a `read` of its own.
    #[tokio::test]
    async fn a_hidden_twin_is_named_and_not_read() {
        let (inner, dir) = workspace();
        touch(&dir, ".hidden/views.rs");
        touch(&dir, "src/.turn/mod.rs");
        touch(&dir, "src/.quiet.rs");
        assert_eq!(
            said_of(&inner, ".hidden/views/mod.rs").await,
            "No file at that path, but \".hidden/views.rs\" is there. Read that."
        );
        assert_eq!(
            said_of(&inner, "src/.turn.rs").await,
            "No file at that path, but \"src/.turn/mod.rs\" is there. Read that."
        );
        assert_eq!(
            said_of(&inner, "src/.quiet/mod.rs").await,
            "No file at that path, but \"src/.quiet.rs\" is there. Read that."
        );
        // The name it gives is one a `read` of reads.
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            ".hidden/views.rs".into(),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok);
    }

    /// A twin that cannot be read in its place says why, in its own words,
    /// after a note that names it.
    #[tokio::test]
    async fn a_twin_that_cannot_be_read_gives_its_own_error() {
        let (inner, dir) = workspace();
        std::fs::create_dir_all(dir.0.join("src")).unwrap();
        std::fs::write(dir.0.join("src/views.rs"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        let own = run_read(
            &inner,
            &ChangeRecord::default(),
            "src/views.rs".into(),
            None,
            None,
        )
        .await;
        assert_eq!(own.code, ToolCode::Error, "{own:?}");
        let own_error = own.error.clone().expect("its own error");
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "src/views/mod.rs".into(),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Error);
        assert_eq!(out.summary, own.summary);
        assert_eq!(
            out.error.expect("an error says why"),
            format!(
                "No file at that path; \"src/views.rs\" is that module, and reading it \
                 failed: {own_error}"
            )
        );
    }

    /// When the note and the twin's error do not fit an error together, the
    /// note is dropped and the twin's error is whole.
    #[tokio::test]
    async fn the_note_is_dropped_before_the_twins_error_is_cut() {
        let (inner, dir) = workspace();
        let folder = ["d".repeat(150), "e".repeat(150)].join("/");
        std::fs::create_dir_all(dir.0.join(&folder)).unwrap();
        std::fs::write(dir.0.join(format!("{folder}/views.rs")), [0xff, 0xfe]).unwrap();
        let own = run_read(
            &inner,
            &ChangeRecord::default(),
            format!("{folder}/views.rs"),
            None,
            None,
        )
        .await;
        let own_error = own.error.expect("its own error");
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            format!("{folder}/views/mod.rs"),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Error);
        assert_eq!(out.error.expect("an error says why"), own_error);
    }

    /// A path too long to leave room for the read's own words is left out of
    /// the note: the note is whole, and `data.path` names the file.
    #[tokio::test]
    async fn a_long_twin_path_keeps_the_note_whole() {
        let (inner, dir) = workspace();
        let folder = "d".repeat(150);
        touch(&dir, &format!("{folder}/views.rs"));
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            format!("{folder}/views/mod.rs"),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok, "{:?}", out.error);
        assert!(
            out.summary.starts_with(
                "No file at that path; the other file of that module is read in its place. FILE "
            ),
            "{}",
            out.summary
        );
        assert_eq!(
            out.data.expect("the twin").path,
            format!("{folder}/views.rs")
        );
    }

    #[tokio::test]
    async fn a_saved_output_path_is_never_helped() {
        let (inner, dir) = workspace();
        touch(&dir, ".lulu/sessions/s1/tool-cache/run-1-call_1.txt");
        touch(&dir, ".lulu/sessions/s1/transcript.rs");
        assert_eq!(
            said_of(&inner, ".lulu/sessions/s1/tool-cache/run-1-call_2.txt").await,
            "not found"
        );
        assert_eq!(
            said_of(&inner, ".lulu/sessions/s1/transcripts.rs").await,
            "not found"
        );
    }

    /// An app worktree is `<repo>/.lulu/worktrees/<name>`: the `.lulu` above
    /// the workspace root is not the session data the guard keeps clear of.
    #[tokio::test]
    async fn a_workspace_below_a_lulu_folder_is_helped() {
        let home = TempDir::new();
        let root = home.0.join(".lulu/worktrees/x");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/runtime.rs"), "x\n").unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![root]));
        read_in_place_of(&inner, "src/runtime/mod.rs", "src/runtime.rs").await;
        // The close names of that layout are not checked: `walk_nofollow`
        // applies the `.gitignore` of `.lulu` above the root, which is `*`.
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_name_with_a_quote_in_it_is_escaped() {
        let (inner, dir) = workspace();
        touch(&dir, "src/tool\"dispatch.rs");
        assert_eq!(
            said_of(&inner, "src/tool_dispatch.rs").await,
            "No file at that path. Similar names in that folder: \"src/tool\\\"dispatch.rs\"."
        );
    }

    #[tokio::test]
    async fn a_file_that_is_there_is_read_not_named() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime.rs");
        touch(&dir, "src/runtime/mod.rs");
        let out = run_read(
            &inner,
            &ChangeRecord::default(),
            "src/runtime/mod.rs".into(),
            None,
            None,
        )
        .await;
        assert_eq!(out.code, ToolCode::Ok);
    }
}

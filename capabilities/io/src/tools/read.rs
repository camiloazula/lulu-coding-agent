//! The `read` tool implementation. Reads file contents (with line-range
//! slicing and large-file truncation) or lists a directory. The schema and
//! wiring live with the `#[tool] read` method in `lib.rs`.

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
use crate::tools::near_file;

/// Entries a directory listing shows; a bigger directory is `truncated`.
const DIR_LISTING_CAP: usize = 200;

pub(crate) async fn run_read(
    inner: &Arc<Inner>,
    record: &ChangeRecord,
    path: String,
    start_line: Option<i64>,
    end_line: Option<i64>,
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
            return ToolResponse::error(
                err_summary(&SandboxError::NotFound),
                not_found_text(inner, p).await,
            )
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
                         again with `start_line` and `end_line`, about \
                         {MAX_FILE_PREVIEW_LINES} lines at a time, starting with `start_line` 1 \
                         and `end_line` {MAX_FILE_PREVIEW_LINES}. To find a line first, run \
                         `grep -n <word> {}` with `bash`.",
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

/// The error of a `read` of a path nothing is at: the plain `not found`, or
/// the file or the names that are there ([`near_file`]). The look at the disk
/// is blocking, so it runs off the async threads; if it cannot run, the plain
/// error is what is said.
async fn not_found_text(inner: &Arc<Inner>, path: &Path) -> String {
    let plain = SandboxError::NotFound.to_string();
    let workspace = inner.workspace.clone();
    let asked = inner.resolve(path);
    tokio::task::spawn_blocking(move || near_file::not_found_error(&workspace, &asked))
        .await
        .ok()
        .flatten()
        .unwrap_or(plain)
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
        let excerpt = clamp_excerpt_chars(&format!(
            "--- first {LARGE_FILE_HEAD} lines ---\n{head_str}\n--- ({elided} lines elided) ---\n--- last {LARGE_FILE_TAIL} lines ---\n{tail_str}"
        ));
        return ToolResponse::truncated(
            format!("FILE {path} ({total} lines, {size} bytes)"),
            ReadData {
                path,
                lines: total,
                bytes: size,
                excerpt,
                excerpt_range: (1, total),
            },
            // "At most": the excerpt is clamped by characters as well, so
            // long lines leave it with less than the 150.
            format!(
                "The excerpt holds at most the first {LARGE_FILE_HEAD} and the last \
                 {LARGE_FILE_TAIL} of the file's {total} lines. Call `read` again with \
                 `start_line` and `end_line` for the part you need, about \
                 {MAX_FILE_PREVIEW_LINES} lines at a time, starting with `start_line` {} and \
                 `end_line` {}.",
                LARGE_FILE_HEAD + 1,
                (LARGE_FILE_HEAD + MAX_FILE_PREVIEW_LINES).min(total - LARGE_FILE_TAIL),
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
    let numbered = sliced
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}: {l}", s + i))
        .collect::<Vec<_>>()
        .join("\n");
    // A range whose text is over the excerpt budget is clamped, so the call
    // is `truncated` like every other capped payload.
    let capped = numbered.chars().count() > MAX_EXCERPT_CHARS;
    let body = clamp_excerpt_chars(&numbered);
    let summary = if capped {
        format!("FILE {path} (lines {s}-{e} of {total}; excerpt capped, narrow the range)")
    } else {
        format!("FILE {path} (lines {s}-{e} of {total})")
    };
    let data = ReadData {
        path,
        lines: total,
        bytes: size,
        excerpt: body,
        excerpt_range: (s, e),
    };
    if capped {
        // Half the range is the next thing to ask for; one line that is over
        // the budget alone has no smaller range, and says so.
        let next = if e > s {
            format!(
                "Lines {s} to {e} are more than {MAX_EXCERPT_CHARS} characters, so the middle of \
                 the excerpt was left out. Ask for fewer lines: call `read` again with \
                 `start_line` {s} and `end_line` {}, then go on from there.",
                s + (e - s) / 2
            )
        } else {
            // `text_search` shows the start of a matching line and no more,
            // so the rest of one long line is cut out with the shell, a
            // piece small enough to come back whole and not as a spill. With
            // `head` and `tail` alone: the manual mode runs those without a
            // question, and asks about `sed` and `cut`.
            let upto = EXCERPT_HEAD_CHARS - 100 + LONG_LINE_PIECE_BYTES;
            format!(
                "Line {s} alone is more than {MAX_EXCERPT_CHARS} characters, so `read` cannot \
                 show it whole and a narrower range does not exist. For the next part of it, \
                 run `head -n {s} {} | tail -n 1 | head -c {upto} | tail -c \
                 {LONG_LINE_PIECE_BYTES}` with `bash`, then raise the `head -c` number by \
                 {LONG_LINE_PIECE_BYTES} each time.",
                shell_word(on_disk)
            )
        };
        ToolResponse::truncated(summary, data, next)
    } else {
        ToolResponse::ok(summary, data)
    }
}

#[cfg(test)]
mod tests {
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

    #[tokio::test]
    async fn a_clamped_range_of_several_lines_names_half_of_it() {
        // Ten lines over the excerpt budget together: the next call is the
        // first half of the range, which a model can send as it stands.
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
        let next = out.next.expect("a clamped read says what to do next");
        assert!(next.contains("`start_line` 3 and `end_line` 6"), "{next}");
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

    #[tokio::test]
    async fn a_module_asked_as_mod_rs_names_the_file_that_is_there() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime.rs");
        touch(&dir, "src/runtime/turn.rs");
        assert_eq!(
            said_of(&inner, "src/runtime/mod.rs").await,
            "No file at that path, but \"src/runtime.rs\" is there. Read that."
        );
    }

    #[tokio::test]
    async fn a_module_asked_as_a_file_names_its_mod_rs() {
        let (inner, dir) = workspace();
        touch(&dir, "src/turn/mod.rs");
        assert_eq!(
            said_of(&inner, "src/turn.rs").await,
            "No file at that path, but \"src/turn/mod.rs\" is there. Read that."
        );
    }

    #[tokio::test]
    async fn the_twin_is_named_as_the_file_tools_take_the_path() {
        let (inner, dir) = workspace();
        touch(&dir, "src/runtime.rs");
        let absolute = dir.0.join("src/runtime/mod.rs").display().to_string();
        // Relative to the workspace, however the path was asked.
        assert_eq!(
            said_of(&inner, &absolute).await,
            "No file at that path, but \"src/runtime.rs\" is there. Read that."
        );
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
    async fn nothing_close_is_the_plain_error() {
        let (inner, dir) = workspace();
        touch(&dir, "src/alpha.rs");
        touch(&dir, "src/omega.rs");
        assert_eq!(said_of(&inner, "src/tool_dispatch.rs").await, "not found");
        // A name too short to compare by edits, and a folder that is not there.
        touch(&dir, "src/lib.rs");
        assert_eq!(said_of(&inner, "src/abc.rs").await, "not found");
        assert_eq!(said_of(&inner, "nowhere/lib.rs").await, "not found");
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
        // A link to a file is not a file to name either.
        touch(&dir, "real/runtime.rs");
        std::os::unix::fs::symlink(dir.0.join("real/runtime.rs"), dir.0.join("agent.rs")).unwrap();
        assert_eq!(said_of(&inner, "agent/mod.rs").await, "not found");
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
        assert_eq!(
            said_of(&inner, "src/runtime/mod.rs").await,
            "No file at that path, but \"src/runtime.rs\" is there. Read that."
        );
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

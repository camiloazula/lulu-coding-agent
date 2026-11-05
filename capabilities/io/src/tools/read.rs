//! The `read` tool implementation. Reads file contents (with line-range
//! slicing and large-file truncation) or lists a directory. The schema and
//! wiring live with the `#[tool] read` method in `lib.rs`.

use std::path::Path;
use std::sync::Arc;

use crate::changes::ChangeRecord;
use crate::format::{
    clamp_excerpt_chars, LARGE_FILE_HEAD, LARGE_FILE_TAIL, MAX_EXCERPT_CHARS,
    MAX_FILE_PREVIEW_LINES,
};
use crate::response::{ReadData, ToolResponse};
use crate::state::{err_summary, Inner, ReadOutput, MAX_FILE_BYTES, MAX_UNRANGED_READ_BYTES};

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
        Err(e) => return ToolResponse::error(err_summary(&e), e.to_string()),
    };
    match result {
        ReadOutput::TooLarge(size) if ranged => ToolResponse::error(
            "file too large",
            format!("{path} is {size} bytes, over the {MAX_FILE_BYTES}-byte read ceiling"),
        ),
        ReadOutput::TooLarge(size) => ToolResponse::truncated(
            format!("large file ({size} bytes); pass start_line/end_line"),
            ReadData {
                path,
                lines: 0,
                bytes: size as usize,
                // Nothing was read, so there is no content to hash.
                sha256: String::new(),
                excerpt: String::new(),
                excerpt_range: (0, 0),
            },
        ),
        ReadOutput::Dir(mut entries) => {
            let total = entries.len();
            entries.truncate(DIR_LISTING_CAP);
            let excerpt = entries.join("\n");
            let data = ReadData {
                path: path.clone(),
                lines: total,
                bytes: excerpt.len(),
                // A directory listing has no file content to hash.
                sha256: String::new(),
                excerpt,
                excerpt_range: (1, total.min(DIR_LISTING_CAP)),
            };
            if total > DIR_LISTING_CAP {
                ToolResponse::truncated(
                    format!("DIR {path} ({total} entries; first {DIR_LISTING_CAP} shown)"),
                    data,
                )
            } else {
                ToolResponse::ok(format!("DIR {path} ({total} entries)"), data)
            }
        }
        ReadOutput::File(bytes) => {
            // What the session saw, for the base of a later write.
            record.saw(&inner.resolve(p), &bytes);
            format_file(path, bytes, start_line, end_line)
        }
    }
}

fn format_file(
    path: String,
    bytes: Vec<u8>,
    start_line: Option<i64>,
    end_line: Option<i64>,
) -> ToolResponse<ReadData> {
    let size = bytes.len();
    // Hash the full file content once, before `bytes` is sliced/decoded below,
    // so every branch can report a stable identity for what was read.
    let sha256 = crate::format::sha256_hex(&bytes);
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
            .map(|(i, l)| format!("{:4}: {l}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let tail_str: String = tail
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{:4}: {l}", total - LARGE_FILE_TAIL + i + 1))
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
                sha256,
                excerpt,
                excerpt_range: (1, total),
            },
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
        .map(|(i, l)| format!("{:4}: {l}", s + i))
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
        sha256,
        excerpt: body,
        excerpt_range: (s, e),
    };
    if capped {
        ToolResponse::truncated(summary, data)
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
        let inner = Arc::new(Inner::new(vec![dir.0.clone()]));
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
        assert_eq!(data.excerpt, "   1: alpha\n   2: beta\n   3: gamma");
        assert_eq!(
            data.sha256.len(),
            64,
            "the full content's hash, for later edits"
        );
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
        assert_eq!(data.excerpt, "   3: line 3\n   4: line 4");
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
        let data = out.data.unwrap();
        assert_eq!(data.bytes, over);
        assert!(data.sha256.is_empty() && data.excerpt.is_empty());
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
        let data = out.data.unwrap();
        assert!(data.excerpt.contains("chars omitted"));
        assert_eq!(data.excerpt_range, (1, 1));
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
        assert!(data.sha256.is_empty());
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
}

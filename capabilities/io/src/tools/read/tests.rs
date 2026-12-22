//! The read tool's tests: whole files, ranges, long and huge files, folders, saved outputs.
use super::*;
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::ToolCode;
use std::path::PathBuf;

mod answers;
mod missing;

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        // The clock alone is not unique: macOS reports microseconds, so
        // two tests starting together would share (and delete) one dir.
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let mut temp_path = std::env::temp_dir();
        temp_path.push(format!(
            "lulu-read-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&temp_path).unwrap();
        Self(temp_path)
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
        next.contains(&format!("`grep -n <word> '{}'`", slash_spelled(&on_disk))),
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
            slash_spelled(&on_disk)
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

//! The state block's reads, errors, request line and size, and the lines read.

use super::*;

#[test]
fn a_failed_read_is_not_an_inspected_file() {
    let events = [
        read_event("r1", "src/a.rs"),
        failed_read_event("r1", "src/views.rs", "file not found"),
    ];
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(state.inspected_files, ["src/a.rs"]);
    let last = last_turn(&[
        events[0].clone(),
        events[1].clone(),
        event("r1", HistoryKind::TurnCompleted, ""),
    ])
    .expect("a run ended");
    assert_eq!(last.inspected_files, ["src/a.rs"]);
}

#[test]
fn a_read_that_succeeds_after_a_failed_one_is_inspected() {
    let events = [
        failed_read_event("r1", "src/views.rs", "file not found"),
        read_event("r1", "src/views.rs"),
    ];
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(state.inspected_files, ["src/views.rs"]);
    let mut ended = events.to_vec();
    ended.push(event("r1", HistoryKind::TurnCompleted, ""));
    let last = last_turn(&ended).expect("a run ended");
    assert_eq!(last.inspected_files, ["src/views.rs"]);
}

#[test]
fn a_truncated_read_is_still_an_inspected_file() {
    let mut truncated = read_event("r1", "big.log");
    truncated.status = Some("truncated".to_string());
    let state = task_state_from_events(&[truncated], &layout("s1"));
    assert_eq!(state.inspected_files, ["big.log"]);
}

#[test]
fn a_tool_error_names_the_path_of_the_call_that_failed() {
    let events = [failed_read_event("r1", "src/views.rs", "file not found")];
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(
        rendered_line(&state, "Recent tool errors"),
        "read src/views.rs: file not found"
    );
    // A call with no path keeps the plain form.
    let state = task_state_from_events(
        &[tool_event_from_result(
            "s1",
            "r1",
            1,
            "bash",
            &serde_json::json!({ "command": "false" }),
            r#"{"code":"error","summary":"exit=1","data":{"exit":1}}"#,
        )],
        &layout("s1"),
    );
    assert_eq!(rendered_line(&state, "Recent tool errors"), "bash: exit=1");
    // A line break in the path stays out of the line.
    let state = task_state_from_events(
        &[failed_read_event("r1", "a\nb.rs", "file not found")],
        &layout("s1"),
    );
    assert_eq!(
        rendered_line(&state, "Recent tool errors"),
        "read a\u{FFFD}b.rs: file not found"
    );
}

#[test]
fn a_long_error_is_cut_after_the_path_not_before_it() {
    let message = "m".repeat(300);
    let events = [failed_read_event("r1", "src/views.rs", &message)];
    let state = task_state_from_events(&events, &layout("s1"));
    let line = rendered_line(&state, "Recent tool errors");
    assert!(line.starts_with("read src/views.rs: mmm"), "{line}");
    assert!(line.ends_with('…'), "{line}");
    assert_eq!(line.chars().count(), 121, "120 characters and the mark");
}

#[test]
fn a_path_is_shown_whole_on_one_line() {
    // A spill path, as the memory capability writes it, is 139 characters;
    // a second workspace root's absolute path can be longer. The model reads
    // them, so none is cut.
    let spill = format!(
        ".lulu/sessions/20261109-134932-app-283e42836f7d468f903e5e4f2b0609ce/tool-cache/run-18e664a7a7dbd1b5-{}.txt",
        "1360-0"
    );
    let long = format!("/Users/someone/other-root/{}/lib.rs", "deep/".repeat(60));
    let state = TaskState {
        modified_files: vec![long.clone(), "src/a.rs".into()],
        artifacts: vec![spill.clone()],
        ..TaskState::default()
    };
    assert_eq!(
        rendered_line(&state, "Modified files"),
        format!("{long}, src/a.rs")
    );
    assert_eq!(rendered_line(&state, "Recoverable artifacts"), spill);
    // A line break or another control character in a path is U+FFFD, so the
    // path stays on its own line and no real path is shown for another.
    let state = TaskState {
        inspected_files: vec![
            "a\nb.rs".into(),
            "c\rd.rs".into(),
            "e\u{1b}[2Jf.rs".into(),
            "g\u{2028}h.rs".into(),
            "tab\tok.rs".into(),
        ],
        ..TaskState::default()
    };
    assert_eq!(
        rendered_line(&state, "Inspected files"),
        "a\u{FFFD}b.rs, c\u{FFFD}d.rs, e\u{FFFD}[2Jf.rs, g\u{FFFD}h.rs, tab\tok.rs"
    );
    // The file lists stay at eight.
    let state = TaskState {
        inspected_files: (1..=10).map(|n| format!("f{n}")).collect(),
        ..TaskState::default()
    };
    assert_eq!(
        rendered_line(&state, "Inspected files"),
        "f3, f4, f5, f6, f7, f8, f9, f10"
    );
}

#[test]
fn the_latest_request_is_one_line_of_at_most_180_characters() {
    let state = TaskState {
        latest_user_request: Some(format!("fix the parser\n\n  then {}\nend", "w".repeat(400))),
        ..TaskState::default()
    };
    let line = rendered_line(&state, "Latest user request");
    assert!(!line.contains('\n'));
    assert!(line.starts_with("fix the parser then www"), "{line}");
    assert_eq!(line.chars().count(), 181, "180 characters and the mark");
    assert!(line.ends_with('…'));
    // A short one is shown as it is.
    let state = TaskState {
        latest_user_request: Some("fix history".into()),
        ..TaskState::default()
    };
    assert_eq!(rendered_line(&state, "Latest user request"), "fix history");
}

#[test]
fn the_block_has_a_size_of_its_own_whatever_the_session_did() {
    let huge = format!("python3 << 'EOF'\n{}\nEOF", "x".repeat(50_000));
    // Paths of the length a spill path has (139 characters).
    let long_path = format!("{}/f.rs", "d/".repeat(67));
    let state = TaskState {
        latest_user_request: Some(huge.clone()),
        inspected_files: vec![long_path.clone(); 50],
        modified_files: (0..50).map(|n| format!("{long_path}{n}")).collect(),
        passed_commands: (0..50).map(|n| format!("{huge}{n}")).collect(),
        failed_commands: (0..50).map(|n| format!("c{n} {huge}")).collect(),
        artifacts: (0..50).map(|n| format!("{long_path}{n}")).collect(),
        recent_errors: vec![huge; 50],
        cancelled_effects: (0..50).map(|n| format!("{long_path}{n}")).collect(),
        ..TaskState::default()
    };
    let size = render_task_state(&state).unwrap().chars().count();
    // 1,800 for all but the paths, and 32 paths of 139 characters and a
    // separator of 2.
    let path_chars = long_path.chars().count() + 2;
    assert_eq!(long_path.chars().count(), 139);
    assert!(size <= 1_800 + 32 * path_chars, "{size}");
    // The paths here carry a number (2 characters at most), so they are not
    // far under it.
    assert!(size > 32 * path_chars, "{size}");
}

/// A journal line keeps a bounded part of a refused call's findings: the
/// first eight, each text cut, and a `more` finding for the rest. Few and
/// short findings are kept as they are.
#[test]
fn a_lines_findings_are_bounded() {
    let finding = |n: usize, text: &str| model::RiskFinding {
        rule: format!("rule_{n}"),
        reason: text.to_string(),
        target: Some(text.to_string()),
        instead: Some(text.to_string()),
    };

    let few = vec![finding(0, "short"), finding(1, "short")];
    assert_eq!(journal_findings(few.clone()), few);
    assert!(journal_findings(Vec::new()).is_empty());

    let long = "é".repeat(5_000);
    let kept = journal_findings((0..40).map(|n| finding(n, &long)).collect());
    assert_eq!(kept.len(), 9, "eight findings and the count of the rest");
    for (n, finding) in kept[..8].iter().enumerate() {
        assert_eq!(
            finding.rule,
            format!("rule_{n}"),
            "the first eight, in order"
        );
        for text in [
            Some(&finding.reason),
            finding.target.as_ref(),
            finding.instead.as_ref(),
        ] {
            let text = text.expect("every text is kept");
            assert!(text.chars().count() <= 162, "{}", text.chars().count());
            assert!(text.ends_with("..."), "a cut says so: {text}");
        }
    }
    assert_eq!(kept[8].rule, "more");
    assert_eq!(kept[8].reason, "and 32 more findings");
    let line = serde_json::to_string(&kept).expect("findings serialize");
    assert!(
        line.len() < 16 * 1024,
        "one line stays small: {}",
        line.len()
    );
}

/// A `read` of `path` as the io tool reports it: `code`, `summary`, the
/// file's `lines` and the `ranges` its excerpt holds.
fn read_of(
    path: &str,
    code: &str,
    summary: &str,
    lines: usize,
    ranges: &[(usize, usize)],
) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        "r1",
        1,
        "read",
        &serde_json::json!({ "path": path }),
        &serde_json::json!({
            "code": code,
            "summary": summary,
            "data": {
                "path": path, "lines": lines, "bytes": 0, "excerpt": "",
                "excerpt_range": [1, lines], "excerpt_ranges": ranges,
            },
        })
        .to_string(),
    )
}

/// A head-and-tail excerpt is not the file: the task state names the lines
/// the model really saw, and a whole read stays a bare path.
#[test]
fn a_partial_read_shows_which_lines_were_read() {
    let events = [
        read_of(
            "Cargo.toml",
            "truncated",
            "FILE Cargo.toml (263 lines)",
            263,
            &[(1, 100), (214, 263)],
        ),
        read_of(
            "AGENTS.md",
            "ok",
            "FILE AGENTS.md (lines 1-40 of 40)",
            40,
            &[(1, 40)],
        ),
        read_of(
            "src/lib.rs",
            "ok",
            "FILE src/lib.rs (lines 441-520 of 895)",
            895,
            &[(441, 520)],
        ),
        read_of(
            "one.rs",
            "ok",
            "FILE one.rs (lines 5-5 of 90)",
            90,
            &[(5, 5)],
        ),
        read_of("empty.txt", "ok", "FILE empty.txt (lines 1-0 of 0)", 0, &[]),
    ];
    assert_eq!(events[0].coverage.as_ref().unwrap().total, 263);
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(
        rendered_line(&state, "Inspected files"),
        "Cargo.toml (lines 1-100, 214-263 of 263), AGENTS.md, \
         src/lib.rs (lines 441-520 of 895), one.rs (line 5 of 90), empty.txt"
    );
}

/// Reads of one file add up: the pieces together may be the whole file, and
/// then it is a bare path.
#[test]
fn reads_of_one_file_add_up() {
    let part = |from, to| read_of("f.rs", "ok", "FILE f.rs", 250, &[(from, to)]);
    let state = task_state_from_events(&[part(1, 100), part(101, 250)], &layout("s1"));
    assert_eq!(rendered_line(&state, "Inspected files"), "f.rs");
    let state = task_state_from_events(&[part(1, 100), part(150, 250)], &layout("s1"));
    assert_eq!(
        rendered_line(&state, "Inspected files"),
        "f.rs (lines 1-100, 150-250 of 250)"
    );
    // A file read in many pieces keeps to one line of the block.
    let pieces: Vec<_> = (0..10).map(|n| part(n * 20 + 1, n * 20 + 5)).collect();
    let state = task_state_from_events(&pieces, &layout("s1"));
    let line = rendered_line(&state, "Inspected files");
    assert_eq!(line, "f.rs (lines 1-5, 21-25, 41-45, 61-65, … of 250)");
}

/// A listing and a map are looked at, not read: `Mapped`, never a file. A
/// `read` that returned no line (too large to open) inspected nothing.
#[test]
fn a_map_and_a_listing_are_not_files_and_an_unopened_file_is_not_read() {
    let map = tool_event_from_result(
        "s1",
        "r1",
        1,
        "repo_map",
        &serde_json::json!({ "path": "." }),
        r#"{"summary":"MAP . (10 files)","data":{"path":"."}}"#,
    );
    let listing = read_of("docs", "ok", "DIR docs (3 entries)", 3, &[]);
    let big = read_of(
        "big.log",
        "truncated",
        "large file (9000000 bytes); pass start_line/end_line",
        0,
        &[],
    );
    assert!(listing.is_listing() && !map.is_listing() && big.read_nothing());
    let file = read_of("a.rs", "ok", "FILE a.rs (lines 1-3 of 3)", 3, &[(1, 3)]);
    let state = task_state_from_events(&[map, listing, big, file], &layout("s1"));
    assert_eq!(state.inspected_files, ["a.rs"]);
    assert_eq!(rendered_line(&state, "Mapped"), "., docs");
}

/// A heading says when its list holds the newest of more: the model reads a
/// block "observed, not summarized" as everything.
#[test]
fn a_list_cut_to_the_newest_says_how_many_there_are() {
    let events: Vec<_> = (1..=9)
        .map(|n| read_of(&format!("f{n}.rs"), "ok", "FILE", 3, &[(1, 3)]))
        .collect();
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(
        heading_of(&state, "Inspected files"),
        "Inspected files (8 of 9, newest shown)"
    );
    // Fewer than the cap: no count, the list is all there is.
    let state = task_state_from_events(&events[..8], &layout("s1"));
    assert_eq!(heading_of(&state, "Inspected files"), "Inspected files");
    let commands: Vec<(String, bool)> = (1..=10).map(|n| (format!("make t{n}"), false)).collect();
    let refs: Vec<(&str, bool)> = commands
        .iter()
        .map(|(command, failed)| (command.as_str(), *failed))
        .collect();
    let state = state_of_commands(&refs);
    assert_eq!(
        heading_of(&state, "Passed commands"),
        "Passed commands (5 of 10, newest shown)"
    );
    assert_eq!(shown_commands(&state, "Passed commands").len(), 5);
    let errors: Vec<(String, bool)> = (1..=6).map(|n| (format!("make e{n}"), true)).collect();
    let refs: Vec<(&str, bool)> = errors
        .iter()
        .map(|(command, failed)| (command.as_str(), *failed))
        .collect();
    let state = state_of_commands(&refs);
    assert_eq!(
        heading_of(&state, "Failed commands"),
        "Failed commands (5 of 6, newest shown)"
    );
    assert_eq!(
        heading_of(&state, "Recent tool errors"),
        "Recent tool errors (4 of 6, newest shown)"
    );
}

//! Turn render tests of a step's body, system rows, errors and notices, and your message's bar.

use super::*;

/// `└` rows only say why a step failed (§9.6): a failed run's last three
/// lines of output, any other failed step its error.
#[test]
fn only_a_failed_step_has_output_rows() {
    let args = serde_json::json!({ "command": "cargo test" });
    let output = "Compiling lulu\nrunning 12 tests\ntest a ... ok\n\ntest b ... FAILED\n\
                  test result: FAILED. 11 passed; 1 failed";
    let failed = serde_json::json!({
        "code": "error",
        "summary": "exit=101: Compiling lulu",
        "error": "command exited with code 101",
        "data": { "exit": 101, "output": output },
    })
    .to_string();
    let lines = step_rows(
        "bash",
        &args,
        ToolStatus::Error,
        Some(&failed),
        Some(6_200),
        100,
    );
    let texts: Vec<String> = lines.iter().map(line_text).collect();
    assert!(texts[0].ends_with("exit 101 · 6.2s"), "{texts:?}");
    assert_eq!(
        texts[1..],
        [
            "    └ test a ... ok",
            "      test b ... FAILED",
            "      test result: FAILED. 11 passed; 1 failed",
        ]
    );
    assert_eq!(lines[1].spans[1].style.fg, Some(theme().hint), "the └");

    let args = serde_json::json!({ "path": "missing.rs" });
    let error = r#"{"code":"error","summary":"not found","error":"missing.rs: no such file"}"#;
    let lines = step_rows("read", &args, ToolStatus::Error, Some(error), None, 100);
    assert_eq!(
        lines.iter().map(line_text).collect::<Vec<_>>(),
        ["  ✗ Read    missing.rs", "    └ missing.rs: no such file"]
    );
    assert_eq!(lines[1].spans[2].style.fg, Some(theme().err));

    let done = serde_json::json!({
        "code": "ok",
        "summary": "exit=0: Compiling lulu",
        "data": { "exit": 0, "output": output },
    })
    .to_string();
    let lines = step_rows("bash", &args, ToolStatus::Done, Some(&done), None, 100);
    assert_eq!(lines.len(), 1, "a run that passed is one row");
}

/// Three or more reads in a row fold into one row: the count, the fold
/// arrow, and the time they took together (§9.6).
#[test]
fn folded_reads_are_one_row_with_their_count_and_time() {
    let read = |path: &str, ms| TurnBlock::ToolCall {
        label: crate::registration::label_of("read", &serde_json::json!({ "path": path })),
        call_id: path.to_string(),
        name: "read".to_string(),
        args: serde_json::json!({ "path": path }),
        status: ToolStatus::Done,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(ms),
    };
    let steps = vec![read("a.rs", 10), read("b.rs", 11), read("c.rs", 10)];
    let lines = block_to_lines(&TurnBlock::Steps { steps }, 60);
    assert_eq!(lines.len(), 1);
    let text = line_text(&lines[0]);
    assert!(text.starts_with("  ✓ Read    3 files  ▸   "), "{text:?}");
    assert!(text.ends_with(" 31ms"), "{text:?}");
    assert_eq!(crate::ui_text::line_width(&lines[0]), 58);
    let search = TurnBlock::ToolCall {
        label: crate::registration::label_of("text_search", &serde_json::json!({ "pattern": "x" })),
        call_id: "s".to_string(),
        name: "text_search".to_string(),
        args: serde_json::json!({ "pattern": "x" }),
        status: ToolStatus::Done,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(5),
    };
    let lines = block_to_lines(
        &TurnBlock::Steps {
            steps: vec![search.clone(), search.clone(), search.clone(), search],
        },
        60,
    );
    assert!(line_text(&lines[0]).starts_with("  ✓ Search  4 searches  ▸"));
}

#[test]
fn local_value_arg_renders_as_plain_summary() {
    let args = serde_json::json!({ "value": "pwd" });
    let lines = step_rows(
        "run",
        &args,
        ToolStatus::Done,
        Some(r#"{"code":"ok","summary":"/tmp/project"}"#),
        Some(12),
        80,
    );
    let rendered = lines.iter().map(line_text).collect::<Vec<_>>().join("\n");

    assert!(rendered.starts_with("  ✓ Run     pwd"), "{rendered}");
    assert!(!rendered.contains("value="), "{rendered}");
    assert!(rendered.contains("/tmp/project"), "{rendered}");
}

#[test]
fn tool_result_body_preserves_newlines() {
    let args = serde_json::json!({ "value": "ls" });
    let lines = step_rows(
        "run",
        &args,
        ToolStatus::Done,
        Some(r#"{"code":"ok","summary":"AGENTS.md\nCargo.toml\n\ncrates"}"#),
        Some(12),
        80,
    );
    let rendered = lines.iter().map(line_text).collect::<Vec<_>>().join("\n");

    assert!(rendered.contains("└ AGENTS.md"), "{rendered}");
    assert!(rendered.contains("\n      Cargo.toml"), "{rendered}");
    assert!(rendered.contains("\n      \n      crates"), "{rendered}");
    assert!(!rendered.contains('+'), "{rendered}");
}

#[test]
fn system_rows_share_turn_gutter() {
    let lines = render_system_block("Profile: claude\n\nInstruction files: CLAUDE.md");

    assert_eq!(lines.len(), 3);
    for line in &lines {
        assert_eq!(line.spans[0].content, "  ");
    }
    assert_eq!(lines[0].spans[1].content, "→ ");
    assert_eq!(lines[0].spans[2].content, "Profile: claude");
    assert_eq!(lines[0].spans[1].style.fg, Some(theme().muted));
    assert_eq!(lines[0].spans[2].style.fg, Some(theme().muted));
    assert_eq!(lines[1].spans[1].content, "  ");
    assert_eq!(lines[2].spans[2].content, "Instruction files: CLAUDE.md");
}

/// A notice is `→` and one line, all in `muted` (§9.9); a command's error is
/// `✗` and a title in `err`, bold (§8's problem shape).
#[test]
fn errors_are_red_and_notices_muted() {
    let ordinary = block_to_lines(
        &TurnBlock::System {
            text: "Saved as default: permission mode bypass".into(),
        },
        80,
    );
    let error = block_to_lines(
        &TurnBlock::Error {
            text: "Provider authentication failed".into(),
        },
        80,
    );

    assert_eq!(
        line_text(&ordinary[0]),
        "  → Saved as default: permission mode bypass"
    );
    assert_eq!(ordinary[0].spans[1].style.fg, Some(theme().muted));
    assert_eq!(ordinary[0].spans[2].style.fg, Some(theme().muted));
    assert_eq!(error.len(), 1, "no cause, no keys: {error:?}");
    assert_eq!(error[0].spans[1].content, "✗ ");
    assert_eq!(error[0].spans[1].style.fg, Some(theme().err));
    assert_eq!(error[0].spans[2].content, "Provider authentication failed");
    assert_eq!(error[0].spans[2].style.fg, Some(theme().err));
    assert!(error[0].spans[2]
        .style
        .add_modifier
        .contains(Modifier::BOLD));
}

/// Your message is marked `▌` in accent, in the content column, on the
/// terminal's own background (§9.4, §4: `bg` is never painted).
#[test]
fn user_bar_is_marked_as_your_message() {
    let line = render_user_bar("hi", None, 10).remove(0);
    assert_eq!(line.spans[0].content, "  ");
    assert_eq!(line.spans[1].content, "▌ ");
    assert_eq!(line.spans[1].style.fg, Some(theme().accent));
    assert_eq!(line.spans[2].content, "hi");
    assert_eq!(line.spans[2].style.fg, Some(theme().text));
    assert!(line.spans.iter().all(|span| span.style.bg.is_none()));
}

/// Every line of your message shows, each behind `▌`: a multi-line prompt is
/// never cut to one row.
#[test]
fn a_multi_line_message_is_shown_in_full() {
    let text = "Add a --json flag to the status command.\n\nKeep the table as the default.";
    let rows: Vec<String> = render_user_bar(text, None, 80)
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(
        rows,
        [
            "  ▌ Add a --json flag to the status command.",
            "  ▌ ",
            "  ▌ Keep the table as the default.",
        ]
    );
    // A long line wraps inside the content column; each row keeps `▌`.
    let long = "Add a --json flag to the status command. Keep the table as the default output, \
                and cover it with a test.";
    let rows: Vec<String> = render_user_bar(long, None, 70)
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(
        rows,
        [
            "  ▌ Add a --json flag to the status command. Keep the table as the",
            "  ▌ default output, and cover it with a test.",
        ]
    );
}

/// Six rows show whole; seven show five, then `… 2 more lines` (§9.4).
#[test]
fn a_message_over_six_rows_folds_after_five() {
    let six = "1\n2\n3\n4\n5\n6";
    assert_eq!(render_user_bar(six, None, 80).len(), 6);
    let seven = "1\n2\n3\n4\n5\n6\n7";
    let lines = render_user_bar(seven, None, 80);
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(
        rows,
        [
            "  ▌ 1",
            "  ▌ 2",
            "  ▌ 3",
            "  ▌ 4",
            "  ▌ 5",
            "  ▌ … 2 more lines"
        ]
    );
    assert_eq!(lines[5].spans[1].style.fg, Some(theme().accent));
    assert_eq!(lines[5].spans[2].style.fg, Some(theme().hint));
}

#[test]
fn a_cancelled_turn_is_halted_not_failed() {
    let line = block_to_lines(&TurnBlock::Cancelled { elapsed_ms: 12_400 }, 80).remove(0);
    assert_eq!(line_text(&line), "  ⊘ Stopped by you after 12.4s");
    assert_eq!(line.spans[1].style.fg, Some(theme().hint));
    assert_eq!(line.spans[2].style.fg, Some(theme().hint));
}

#[test]
fn user_bar_uses_terminal_cells_for_wide_text() {
    let lines = render_user_bar("你好abcdef", None, 12);
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(rows, ["  ▌ 你好", "  ▌ abcdef"]);
    for line in &lines {
        assert!(crate::ui_text::line_width(line) <= 12, "{rows:?}");
    }
}

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use ratatui::style::Modifier;

/// A step's rows for a call of `name(args)`, labelled as the agent labels it.
fn step_rows(
    name: &str,
    args: &serde_json::Value,
    status: ToolStatus,
    result: Option<&str>,
    elapsed_ms: Option<u64>,
    width: usize,
) -> Vec<Line<'static>> {
    let label = crate::registration::label_of(name, args);
    render_tool_call_block(name, &label, status, result, elapsed_ms, width)
}

/// The tool row's meta, the thought header and the turn footer all read a
/// time through the one duration formatter.
#[test]
fn tool_elapsed_formats_ms_seconds_and_minutes() {
    let args = serde_json::json!({ "path": "lib.rs" });
    let meta = |ms| {
        step_rows("read", &args, ToolStatus::Done, None, Some(ms), 80)[0]
            .spans
            .last()
            .unwrap()
            .content
            .to_string()
    };
    for (ms, shown) in [
        (0, "0ms"),
        (40, "40ms"),
        (999, "999ms"),
        (1000, "1s"),
        (4100, "4.1s"),
        (60_000, "1m 00s"),
        (65_000, "1m 05s"),
    ] {
        assert_eq!(meta(ms), shown, "{ms}ms");
    }
    let thought = |ms| line_text(&thinking_row(Some(ms), false));
    assert_eq!(thought(3_200), "  ✻ Thought for 3.2s  ▸");
    assert_eq!(thought(65_000), "  ✻ Thought for 1m 05s  ▸");
    assert_eq!(line_text(&thinking_row(None, true)), "  ✻ Thought  ▾");
}

#[test]
fn the_turn_footer_reads_time_then_tokens_in_and_out() {
    let none = agent::turn::Tally::default();
    let footer = |in_tok, out_tok, ms| line_text(&render_stats_block(in_tok, out_tok, ms, none)[0]);
    assert_eq!(footer(1_800, 312, 5_400), "  5.4s · 1.8k in · 312 out");
    assert_eq!(
        footer(38_000, 1_250, 125_000),
        "  2m 05s · 38k in · 1.2k out"
    );
    assert_eq!(footer(0, 0, 900), "  900ms");
    let line = render_stats_block(1_800, 312, 5_400, none).remove(0);
    assert_eq!(line.spans[0].style.fg, Some(theme().hint), "§9.8: in hint");
}

/// A turn that ran steps says them and the lines its edits changed first,
/// then its time once, then its tokens, all in `hint` (§8).
#[test]
fn the_turn_footer_says_the_work_before_its_time() {
    let work = agent::turn::Tally {
        steps: 6,
        added: 3,
        removed: 3,
    };
    let line = render_stats_block(6_100, 412, 24_800, work).remove(0);
    assert_eq!(
        line_text(&line),
        "  6 steps · +3 −3 · 24.8s · 6.1k in · 412 out"
    );
    assert!(line
        .spans
        .iter()
        .all(|span| span.style.fg == Some(theme().hint)));
    let one = agent::turn::Tally {
        steps: 1,
        ..agent::turn::Tally::default()
    };
    assert_eq!(
        line_text(&render_stats_block(0, 0, 900, one)[0]),
        "  1 step · 900ms"
    );
}

#[test]
fn a_path_argument_is_shortened_from_the_left_to_fit_the_row() {
    let args = serde_json::json!({ "path": "clients/cli/src/slash/status.rs" });
    let header = line_text(&step_rows("read", &args, ToolStatus::Done, None, None, 32)[0]);
    assert_eq!(header, "  ✓ Read    …/slash/status.rs");
    let workspace = std::env::current_dir().unwrap();
    let absolute = workspace.join("src/lib.rs");
    let args = serde_json::json!({ "path": absolute.to_string_lossy() });
    let header = line_text(&step_rows("read", &args, ToolStatus::Done, None, None, 80)[0]);
    assert_eq!(
        header, "  ✓ Read    src/lib.rs",
        "relative to the workspace"
    );
}

#[test]
fn status_glyphs_are_distinct_per_tool_state() {
    let args = serde_json::json!({ "path": "lib.rs" });
    // The status glyph is the second header span (after the 2-col gutter).
    let glyph = |status, elapsed| {
        step_rows("read", &args, status, None, elapsed, 80)[0].spans[1]
            .content
            .to_string()
    };
    assert_eq!(glyph(ToolStatus::Done, Some(40)), "✓ ");
    assert_eq!(glyph(ToolStatus::Running, None), "⊙ ");
    assert_eq!(glyph(ToolStatus::Error, Some(12)), "✗ ");
    // Held by lulu is a notice, not the cross.
    assert_eq!(
        glyph(ToolStatus::Held(agent::Held::Repeated), Some(1)),
        "→ "
    );
}

/// Each state's glyph takes its own token (§5): only a finished step is `ok`.
#[test]
fn each_status_glyph_takes_its_token() {
    use crate::theme::theme;

    let args = serde_json::Value::Null;
    let icon_color = |status| {
        step_rows("command", &args, status, None, None, 80)[0].spans[1]
            .style
            .fg
    };

    assert_eq!(icon_color(ToolStatus::Done), Some(theme().ok));
    assert_eq!(icon_color(ToolStatus::Running), Some(theme().accent));
    assert_eq!(icon_color(ToolStatus::Error), Some(theme().err));
    assert_eq!(
        icon_color(ToolStatus::Held(agent::Held::Repeated)),
        Some(theme().muted)
    );
}

#[test]
fn done_row_ends_with_right_aligned_elapsed() {
    let args = serde_json::json!({ "path": "lib.rs" });
    let width = 80;
    let line = step_rows("read", &args, ToolStatus::Done, None, Some(40), width).remove(0);
    let last = line.spans.last().expect("header has spans");
    assert_eq!(last.content, "40ms");
    // The elapsed's last cell lands at `width - RIGHT_MARGIN`.
    let visual = crate::ui_text::line_width(&line);
    assert_eq!(visual, width - RIGHT_MARGIN as usize);
}

#[test]
fn long_header_drops_elapsed_instead_of_overflowing() {
    // A path long enough to fill any row: it is shortened from the left, and
    // the row never passes the right margin.
    let path = "a/very/deeply/nested/path/that/eats/the/whole/row/module.rs";
    let args = serde_json::json!({ "path": path });
    let row = |width| step_rows("read", &args, ToolStatus::Done, None, Some(40), width).remove(0);
    let line = row(40);
    assert_eq!(line.spans.last().unwrap().content, "40ms");
    assert!(
        line_text(&line).contains("…/row/module.rs"),
        "{}",
        line_text(&line)
    );
    assert_eq!(
        crate::ui_text::line_width(&line),
        40 - RIGHT_MARGIN as usize
    );
    // Too narrow for a useful target beside it: the meta goes, the target
    // stays, and the row still ends inside the margin.
    let line = row(28);
    assert_ne!(
        line.spans.last().unwrap().content,
        "40ms",
        "with no room, the duration is omitted"
    );
    assert!(crate::ui_text::line_width(&line) <= 28 - RIGHT_MARGIN as usize);
}

/// A `wait` names the job it waits for, and the row cuts it by width as it
/// cuts a Run's command.
#[test]
fn a_wait_row_names_its_job_and_is_cut_to_the_width() {
    let label = agent::ToolLabel {
        verb: "Wait".to_string(),
        target: agent::LabelTarget::Text("for cargo test --workspace --all-features".to_string()),
    };
    let row = |width| {
        line_text(
            &render_tool_call_block("wait", &label, ToolStatus::Running, None, None, width)
                .remove(0),
        )
    };
    assert_eq!(
        row(80),
        "  ⊙ Wait    for cargo test --workspace --all-features"
    );
    let cut = row(30);
    assert!(cut.starts_with("  ⊙ Wait    for cargo te"), "{cut}");
    assert!(cut.ends_with('…'), "{cut}");
}

/// A running step shows how long it has run (§9.6, the working mockup's
/// `running 4s`), and nothing when no start was stamped.
#[test]
fn a_running_row_says_how_long_it_has_run() {
    let args = serde_json::json!({ "command": "cargo test -p lulu status" });
    let line = step_rows("bash", &args, ToolStatus::Running, None, None, 80).remove(0);
    assert_eq!(line_text(&line), "  ⊙ Run     cargo test -p lulu status");
    let line = step_rows("bash", &args, ToolStatus::Running, None, Some(4_200), 80).remove(0);
    assert!(
        line_text(&line).ends_with("   running 4s"),
        "{}",
        line_text(&line)
    );
}

/// The verbs (§9.6): a step reads as what it did, in the words its tool
/// declares, never the tool's id; an MCP tool reads as its own name made
/// readable, on its server.
#[test]
fn a_step_row_is_a_verb_a_target_and_its_meta() {
    let rows = [
        (
            "read",
            serde_json::json!({ "path": "clients/cli/src/slash/status.rs" }),
            Some(r#"{"code":"ok","summary":"FILE","data":{"lines":112}}"#),
            "  ✓ Read    clients/cli/src/slash/status.rs",
            "112 lines · 12ms",
        ),
        (
            "text_search",
            serde_json::json!({ "pattern": "print_table", "path": "clients/" }),
            Some(r#"{"code":"ok","summary":"4 hits","data":{"count":4,"truncated":false}}"#),
            "  ✓ Search  \"print_table\" in clients/",
            "4 matches · 12ms",
        ),
        (
            "text_search",
            serde_json::json!({ "pattern": "fn" }),
            Some(
                r#"{"code":"truncated","summary":"200 hits","data":{"count":200,"truncated":true}}"#,
            ),
            "  ✓ Search  \"fn\"",
            "200+ matches · 12ms",
        ),
        (
            "web_fetch",
            serde_json::json!({ "url": "https://example.com" }),
            None,
            "  ✓ Fetch   example.com",
            "12ms",
        ),
        (
            "mcp_call_tool",
            serde_json::json!({ "server": "github", "tool": "list_issues" }),
            None,
            "  ✓ List issues github",
            "12ms",
        ),
        (
            "repo_map",
            serde_json::json!({}),
            None,
            "  ✓ Map     project",
            "12ms",
        ),
        (
            "detect_languages",
            serde_json::json!({ "path": "." }),
            None,
            "  ✓ Detect  languages",
            "12ms",
        ),
        (
            "search_tools",
            serde_json::json!({ "query": "fetch a page" }),
            None,
            "  ✓ Load    tools: fetch a page",
            "12ms",
        ),
    ];
    for (name, args, result, start, meta) in rows {
        let lines = step_rows(name, &args, ToolStatus::Done, result, Some(12), 100);
        assert_eq!(lines.len(), 1, "a done step has no output rows: {name}");
        let text = line_text(&lines[0]);
        assert!(text.starts_with(start), "{name}: {text:?}");
        assert!(text.ends_with(meta), "{name}: {text:?}");
        assert_eq!(crate::ui_text::line_width(&lines[0]), 98, "{name}");
        let verb = &lines[0].spans[2];
        assert!(verb.style.add_modifier.contains(Modifier::BOLD), "{name}");
        assert_eq!(verb.style.fg, Some(theme().text), "{name}: the verb");
        assert_eq!(lines[0].spans[3].style.fg, Some(theme().muted), "{name}");
        assert_eq!(
            lines[0].spans.last().unwrap().style.fg,
            Some(theme().hint),
            "{name}"
        );
    }
}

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

fn incomplete(recovery_spent: bool) -> TurnBlock {
    TurnBlock::Incomplete {
        ending: agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read:".to_string(),
            recovery_spent,
        },
    }
}

#[test]
fn finalized_turn_blocks_share_left_gutter() {
    let blocks = [
        TurnBlock::UserBar {
            text: "a question\nover two lines".into(),
            verb_len: None,
        },
        TurnBlock::Thinking {
            text: "reasoning".into(),
            elapsed_ms: Some(1_000),
        },
        TurnBlock::Text {
            text: "assistant reply".into(),
        },
        rejected_draft(),
        TurnBlock::ToolCall {
            label: crate::registration::label_of(
                "read",
                &serde_json::json!({ "path": "Cargo.toml" }),
            ),
            call_id: "call-1".into(),
            name: "read".into(),
            args: serde_json::json!({ "path": "Cargo.toml" }),
            status: ToolStatus::Done,
            result: None,
            progress: agent::turn::Progress::default(),
            elapsed_ms: Some(12),
        },
        TurnBlock::Stats {
            in_tok: 12,
            out_tok: 34,
            elapsed_ms: 1_200,
            work: agent::turn::Tally::default(),
        },
        TurnBlock::Cancelled { elapsed_ms: 900 },
        incomplete(false),
        TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: "model: request: connection refused".into(),
        },
        TurnBlock::Error {
            text: "Error: failed".into(),
        },
    ];

    for block in blocks {
        for line in block_to_lines(&block, 80)
            .into_iter()
            .filter(|line| !line.spans.is_empty())
        {
            let rendered: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(rendered.starts_with("  "), "{block:?}: {rendered:?}");
        }
    }
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn every_block_kind_is_scrubbed_of_terminal_controls() {
    let hostile = "safe\x1b]0;x\x07\x1b[2J\u{202e}\u{200b}\u{9b}text";
    let tool_result =
        serde_json::json!({ "code": "error", "summary": hostile, "error": hostile }).to_string();
    let tool = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": hostile })),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": hostile }),
        status: ToolStatus::Error,
        result: Some(tool_result),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(5),
    };
    let read = TurnBlock::ToolCall {
        label: crate::registration::label_of("read", &serde_json::json!({ "path": hostile })),
        call_id: "r".to_string(),
        name: "read".to_string(),
        args: serde_json::json!({ "path": hostile }),
        status: ToolStatus::Done,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(5),
    };
    let blocks = vec![
        TurnBlock::UserBar {
            text: hostile.to_string(),
            verb_len: None,
        },
        TurnBlock::Thinking {
            text: hostile.to_string(),
            elapsed_ms: Some(10),
        },
        TurnBlock::Text {
            text: hostile.to_string(),
        },
        TurnBlock::RejectedDraft {
            text: hostile.to_string(),
            capability: hostile.to_string(),
            reason: hostile.to_string(),
            continues: false,
        },
        tool,
        TurnBlock::Steps {
            steps: vec![read.clone(), read.clone(), read],
        },
        TurnBlock::System {
            text: hostile.to_string(),
        },
        TurnBlock::Incomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: hostile.to_string(),
                recovery_spent: false,
            },
        },
        TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: hostile.to_string(),
        },
        TurnBlock::Error {
            text: hostile.to_string(),
        },
    ];
    for block in &blocks {
        // The detail view's row and content too (§9.15): the reasoning and
        // the draft reach the screen only there.
        let detail = [crate::turn::detail::row(block, 80)];
        for line in block_to_lines(block, 80)
            .iter()
            .chain(active_block_to_lines(block, 80).iter())
            .chain(detail.iter())
            .chain(crate::turn::detail::body(block, 80, None).iter())
        {
            let text = line_text(line);
            assert!(
                !text.chars().any(crate::sanitize::is_hostile),
                "{block:?}: {text:?}"
            );
        }
    }
    let rendered = block_to_lines(&blocks[2], 80)
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("safe]0;x[2Jtext"), "{rendered:?}");
}

/// §9.10: `▲ Stopped before finishing` in `warn`, bold; the cause in
/// `muted` under it; then the keys that fix it.
#[test]
fn an_incomplete_turn_is_a_problem_state_with_its_keys() {
    let lines = block_to_lines(&incomplete(false), 120);
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(
        rows,
        [
            "  ▲ Stopped before finishing",
            "    It said \"Let me read:\" but made no tool call.",
            "    enter resume  ·  /retry start over  ·  /model try another model",
        ]
    );
    let title = Style::default()
        .fg(theme().warn)
        .add_modifier(Modifier::BOLD);
    assert_eq!(lines[0].spans[1].style, title);
    assert_eq!(lines[0].spans[2].style, title);
    assert_eq!(lines[1].spans[1].style.fg, Some(theme().muted));
    let keys = &lines[2].spans;
    assert_eq!(keys[1].content, "enter");
    assert_eq!(keys[1].style.fg, Some(theme().text));
    assert!(keys[1].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(keys[3].style.fg, Some(theme().hint));
    assert_eq!(keys[5].content, "/retry");
    assert!(keys[5].style.add_modifier.contains(Modifier::BOLD));

    let again: Vec<String> = block_to_lines(&incomplete(true), 120)
        .iter()
        .map(line_text)
        .collect();
    assert_eq!(again[0], "  ▲ Stopped again before finishing");
    assert_eq!(
        again[2], "    /retry start over  ·  /model try another model",
        "a second strike does not resume"
    );
}

/// §9.10's error: `✗` and a title in `err`, bold, the error as its cause,
/// and `enter try again · /model change provider`.
#[test]
fn a_failed_turn_is_a_problem_state_with_its_keys() {
    let lines = block_to_lines(
        &TurnBlock::Failed {
            failure: crate::turn::Failure::Run,
            message: "model: request: error sending request for url (http://localhost:8000)".into(),
        },
        120,
    );
    let rows: Vec<String> = lines.iter().map(line_text).collect();
    assert_eq!(
        rows,
        [
            "  ✗ The turn failed",
            "    Model: request: error sending request for url (http://localhost:8000).",
            "    enter try again  ·  /model change provider",
        ]
    );
    assert_eq!(lines[0].spans[2].style.fg, Some(theme().err));
    assert!(lines[0].spans[2]
        .style
        .add_modifier
        .contains(Modifier::BOLD));
    let session: Vec<String> = block_to_lines(
        &TurnBlock::Failed {
            failure: crate::turn::Failure::Session,
            message: "failed to load the conversation: gone".into(),
        },
        120,
    )
    .iter()
    .map(line_text)
    .collect();
    assert_eq!(
        session,
        [
            "  ✗ Lulu could not run the turn",
            "    Failed to load the conversation: gone.",
            "    /model change provider",
        ],
        "running it again would fail the same way, so no enter"
    );
}

fn rejected_draft() -> TurnBlock {
    TurnBlock::RejectedDraft {
        text: "There are 12.\n\nAll in src.".to_string(),
        capability: "grounding".to_string(),
        reason: "\nthe count 12 is not supported\nquote the search".to_string(),
        continues: false,
    }
}

#[test]
fn a_collapsed_rejected_draft_is_one_dim_row_naming_the_capability() {
    let lines = block_to_lines(&rejected_draft(), 80);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let row = &lines[0];
    assert_eq!(
        line_text(row),
        "  ↻ Draft rejected by grounding: the count 12 is not supported  ▸"
    );
    assert_eq!(
        row.spans[1].style.fg,
        Some(theme().hint),
        "the retried glyph is hint, like its row"
    );
    assert_eq!(row.spans[2].style.fg, Some(theme().hint));
    assert!(
        !row.spans[2].style.add_modifier.contains(Modifier::ITALIC),
        "§4: italic is for comments and locked only"
    );

    let narrow = block_to_lines(&rejected_draft(), 30);
    assert!(
        crate::ui_text::line_width(&narrow[0]) <= 30 - RIGHT_MARGIN as usize,
        "a long reason is cut to the row: {:?}",
        line_text(&narrow[0])
    );
    assert!(line_text(&narrow[0]).contains('…'));
}

/// The draft opens in the detail view (§9.15), under its row with `▾`: the
/// whole reason in `muted`, then the draft as it streamed.
#[test]
fn the_detail_view_shows_a_rejected_draft_under_its_row() {
    let draft = rejected_draft();
    let row = line_text(&crate::turn::detail::row(&draft, 80));
    assert!(row.ends_with('▾'), "{row:?}");
    let body = crate::turn::detail::body(&draft, 80, None);
    let texts: Vec<String> = body.iter().map(line_text).collect();
    assert_eq!(
        texts,
        [
            "  the count 12 is not supported",
            "  quote the search",
            "",
            "  There are 12.",
            "",
            "  All in src."
        ]
    );
    assert_eq!(body[0].spans[1].style.fg, Some(theme().muted));
}

/// A diff's step row is its `ToolStart` label's words (design spec §9.7),
/// never a word the client picks: change the label and the row follows. A
/// `write` that replaced a file reads `Edit`, as the card asked.
#[test]
fn a_diff_step_row_reads_its_label() {
    let result = r#"{"code":"ok","data":{"path":"src/lib.rs","before":"a\n","after":"b\n"}}"#;
    let row = |name: &str, label: &agent::ToolLabel| {
        let rows = render_tool_call_block(name, label, ToolStatus::Done, Some(result), None, 80);
        rows[0]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    };
    let args = serde_json::json!({ "path": "src/lib.rs" });
    let edit = row("edit", &crate::registration::label_of("edit", &args));
    assert!(edit.starts_with("  ✓ Edit    src/lib.rs"), "{edit}");

    let declared = agent::ToolLabel {
        verb: "Patch".to_string(),
        target: agent::LabelTarget::Text("the parser".to_string()),
    };
    let patched = row("edit", &declared);
    assert!(patched.starts_with("  ✓ Patch   the parser"), "{patched}");
    assert!(!patched.contains("lib.rs"), "{patched}");

    let replaced = row("write", &crate::registration::label_of("write", &args));
    assert!(replaced.starts_with("  ✓ Edit    src/lib.rs"), "{replaced}");
}

/// A table with wide characters (emoji, CJK) in its cells.
const WIDE_TABLE: &str = "| Scenario | Model sees it? |\n|---|---|\n\
    | You rename a file | ❌ No (until restart) |\n\
    | You switch git branch | ✅ Yes (live read) |\n\
    | 漢字 in a cell | ⚠️ maybe |\n";

/// Each row of the table as the terminal draws it: its text and its width
/// in cells (the blank row after the block left out).
fn drawn(lines: &[Line<'static>]) -> Vec<(String, usize)> {
    lines
        .iter()
        .map(|line| {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            let width = crate::ui_text::display_width(&text);
            (text, width)
        })
        .filter(|(text, _)| !text.trim().is_empty())
        .collect()
}

/// Every row of a table is as wide as its borders, wide characters and
/// all: a wide character takes its cells once, never with a blank after it
/// that pushes its row's right border out of line.
#[test]
fn a_table_with_wide_characters_keeps_its_borders_in_line() {
    let rows = drawn(&render_text_block(WIDE_TABLE, 100));
    assert!(rows[0].0.trim_start().starts_with('┌'), "{rows:#?}");
    let width = rows[0].1;
    for (text, cells) in &rows {
        assert_eq!(*cells, width, "{rows:#?}");
        let last = text.trim_end().chars().last();
        assert!(matches!(last, Some('┐' | '│' | '┤' | '┘')), "{text}");
    }
    let row = &rows
        .iter()
        .find(|(text, _)| text.contains('❌'))
        .expect("row")
        .0;
    assert!(
        row.contains("❌ No (until restart)"),
        "one space after: {row}"
    );
}

/// The table being written streams in the live area row by row, drawn as
/// it will be printed: every row it shows so far lines up too.
#[test]
fn a_streaming_table_keeps_its_borders_in_line() {
    let partial = &WIDE_TABLE[..WIDE_TABLE.find("| 漢字").expect("last row")];
    let block = TurnBlock::Text {
        text: partial.to_string(),
    };
    let rows = drawn(&active_block_to_lines(&block, 100));
    assert!(
        rows.iter().any(|(text, _)| text.contains('✅')),
        "{rows:#?}"
    );
    let width = rows[0].1;
    assert!(rows.iter().all(|(_, cells)| *cells == width), "{rows:#?}");
}

/// Too wide for the terminal, a table's columns shrink to fit it exactly:
/// the widest gives first, and no row wraps past the edge to break the
/// borders.
#[test]
fn a_narrow_table_fits_the_terminal() {
    for width in [24, 30, 40, 50, 60] {
        let rows = drawn(&render_text_block(WIDE_TABLE, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        for (_, cells) in &rows {
            assert_eq!(*cells, table_width, "{width}: {rows:#?}");
        }
    }
}

/// A narrow column beside a long one: shrunk in proportion, the narrow one
/// fell under its 4-cell floor and was bumped back, so the table came out
/// wider than the terminal and its rows wrapped.
#[test]
fn a_tiny_column_beside_a_long_one_still_fits() {
    let table = "| id | what it says |\n|---|---|\n\
        | 1 | a sentence long enough to need the whole terminal and then some more |\n";
    for width in 20..=80 {
        let rows = drawn(&render_text_block(table, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        assert!(
            rows.iter().all(|(_, cells)| *cells == table_width),
            "{width}: {rows:#?}"
        );
    }
}

/// Graphemes whose width is not the sum of their characters' (`⚠️`, an
/// emoji with a variation selector) and emoji joined by a joiner, which the
/// sanitiser strips before the table is laid out: at every width, every row
/// is as wide as the borders.
#[test]
fn a_table_lines_up_at_every_width_with_emoji_sequences() {
    let table = "| who | note |\n|---|---|\n\
        | 👨‍💻 coder | ⚠️ maybe ⚠️ maybe ⚠️ maybe |\n\
        | ✅ done | ❌ no 漢字 ⚠️ |\n";
    for width in 16..=70 {
        let rows = drawn(&render_text_block(table, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        assert!(
            rows.iter().all(|(_, cells)| *cells == table_width),
            "{width}: {rows:#?}"
        );
    }
}

/// Your message keeps the input's colours (§9.4): a chip by its shape, an
/// `@path`, a `!cmd` in red, and the command only when submit said it was one,
/// so a pasted path is never dressed as a command.
#[test]
fn your_message_keeps_the_colours_it_was_typed_in() {
    let t = theme();
    let fg_of = |line: &Line<'static>, text: &str| {
        line.spans
            .iter()
            .find(|span| span.content.contains(text))
            .unwrap_or_else(|| panic!("{text:?} in {line:?}"))
            .style
    };
    let line = render_user_bar(
        "fix @src/a.rs with [Pasted text #1 · 9 lines] and [Image #2]",
        None,
        120,
    )
    .remove(0);
    assert_eq!(fg_of(&line, "fix").fg, Some(t.text));
    assert_eq!(fg_of(&line, "@src/a.rs").fg, Some(t.tag_path));
    assert_eq!(
        fg_of(&line, "[Pasted text #1 · 9 lines]").fg,
        Some(t.chip_paste)
    );
    assert_eq!(fg_of(&line, "[Image #2]").fg, Some(t.chip_image));

    let shell = render_user_bar("!pwd [Image #1]", None, 80).remove(0);
    assert_eq!(fg_of(&shell, "!pwd").fg, Some(t.err));
    assert!(fg_of(&shell, "!pwd").add_modifier.contains(Modifier::BOLD));
    assert_eq!(fg_of(&shell, "[Image #1]").fg, Some(t.chip_image));

    let command = render_user_bar("/status [Image #1]", Some(7), 80).remove(0);
    assert_eq!(fg_of(&command, "/status").fg, Some(t.accent));
    assert!(fg_of(&command, "/status")
        .add_modifier
        .contains(Modifier::BOLD));
    let path = render_user_bar("/Users/me/shot.png please", None, 80).remove(0);
    assert_eq!(fg_of(&path, "/Users/me/shot.png").fg, Some(t.text));
}

/// A chip that wraps keeps its colour on both rows, and every char of the
/// message is drawn once.
#[test]
fn a_wrapped_chip_keeps_its_colour_on_both_rows() {
    let t = theme();
    let text = "see [Pasted text #1 · 212 lines] now";
    let lines = render_user_bar(text, None, 2 + 2 + 24 + 2);
    assert!(lines.len() >= 2, "{lines:?}");
    let drawn: String = lines
        .iter()
        .flat_map(|line| {
            line.spans
                .iter()
                .skip(2)
                .map(|span| span.content.to_string())
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(drawn.split_whitespace().collect::<Vec<_>>().join(" "), text);
    for line in &lines {
        for span in line.spans.iter().skip(2) {
            let in_chip = span.content.starts_with('[')
                || span.content.ends_with(']')
                || span.content.contains("text #");
            if in_chip {
                assert_eq!(span.style.fg, Some(t.chip_paste), "{span:?}");
            }
        }
    }
}

/// A prompt with Windows line ends (one recalled from a saved session) keeps
/// its colours on the lines after the first: the stripped `\r` still counts.
#[test]
fn a_crlf_message_keeps_its_colours_on_later_lines() {
    let t = theme();
    let lines = render_user_bar("first\r\nsee @src/x.rs now", None, 80);
    assert_eq!(lines.len(), 2);
    let path = lines[1]
        .spans
        .iter()
        .find(|span| span.content == "@src/x.rs")
        .unwrap_or_else(|| panic!("{:?}", lines[1]));
    assert_eq!(path.style.fg, Some(t.tag_path));
}

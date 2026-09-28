use super::*;

/// The tool row's meta, the thought header and the turn footer all read a
/// time through the one duration formatter.
#[test]
fn tool_elapsed_formats_ms_seconds_and_minutes() {
    let args = serde_json::json!({ "path": "lib.rs" });
    let meta = |ms| {
        render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(ms), 80)[0]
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
    let thought = |ms| line_text(&thinking_header_line(Some(ms), false));
    assert_eq!(thought(3_200), "  ◇ Thought for 3.2s  ▸");
    assert_eq!(thought(65_000), "  ◇ Thought for 1m 05s  ▸");
    assert_eq!(
        line_text(&thinking_header_line(None, true)),
        "  ◇ Thought  ▾"
    );
}

#[test]
fn the_turn_footer_reads_time_then_tokens_in_and_out() {
    let footer = |in_tok, out_tok, ms| line_text(&render_stats_block(in_tok, out_tok, ms)[0]);
    assert_eq!(footer(1_800, 312, 5_400), "  5.4s · 1.8k in · 312 out");
    assert_eq!(
        footer(38_000, 1_250, 125_000),
        "  2m 05s · 38k in · 1.2k out"
    );
    assert_eq!(footer(0, 0, 900), "  900ms");
}

#[test]
fn a_path_argument_is_shortened_from_the_left_to_fit_the_row() {
    let args = serde_json::json!({ "path": "clients/cli/src/slash/status.rs" });
    let header =
        line_text(&render_tool_call_block("read", &args, &ToolStatus::Done, None, None, 32)[0]);
    assert_eq!(header, "  ✓ read (…/slash/status.rs)");
    let workspace = std::env::current_dir().unwrap();
    let absolute = workspace.join("src/lib.rs");
    let args = serde_json::json!({ "path": absolute.to_string_lossy() });
    let header =
        line_text(&render_tool_call_block("read", &args, &ToolStatus::Done, None, None, 80)[0]);
    assert_eq!(header, "  ✓ read (src/lib.rs)", "relative to the workspace");
}

#[test]
fn status_glyphs_are_distinct_per_tool_state() {
    let args = serde_json::json!({ "path": "lib.rs" });
    // The status glyph is the second header span (after the 2-col gutter).
    let glyph = |status, elapsed| {
        render_tool_call_block("read", &args, &status, None, elapsed, 80)[0].spans[1]
            .content
            .to_string()
    };
    assert_eq!(glyph(ToolStatus::Done, Some(40)), "✓ ");
    assert_eq!(glyph(ToolStatus::Running, None), "⠋ ");
    assert_eq!(glyph(ToolStatus::Info, None), "i ");
    assert_eq!(glyph(ToolStatus::Warning, None), "! ");
    assert_eq!(glyph(ToolStatus::Error, Some(12)), "✗ ");
}

#[test]
fn informational_and_warning_rows_do_not_use_the_success_color() {
    use crate::theme::theme;

    let args = serde_json::Value::Null;
    let icon_color = |status| {
        render_tool_call_block("command", &args, &status, None, None, 80)[0].spans[1]
            .style
            .fg
    };

    assert_eq!(icon_color(ToolStatus::Info), Some(theme().info));
    assert_eq!(icon_color(ToolStatus::Warning), Some(theme().warn));
    assert_ne!(icon_color(ToolStatus::Info), Some(theme().ok));
    assert_ne!(icon_color(ToolStatus::Warning), Some(theme().ok));
}

#[test]
fn done_row_ends_with_right_aligned_elapsed() {
    let args = serde_json::json!({ "path": "lib.rs" });
    let width = 80;
    let line =
        render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), width).remove(0);
    let last = line.spans.last().expect("header has spans");
    assert_eq!(last.content, "40ms");
    // The elapsed's last cell lands at `width - RIGHT_MARGIN`.
    let visual = crate::ui_text::line_width(&line);
    assert_eq!(visual, width - RIGHT_MARGIN as usize);
}

#[test]
fn long_header_drops_elapsed_instead_of_overflowing() {
    // A path long enough that the header alone reaches the right margin —
    // there is no room to right-align a duration within the target column.
    // (The header itself may exceed `width`; scrollback wraps it. The fix
    // is that we don't *add* a forced-padding duration on top of that.)
    let path = "a/very/deeply/nested/path/that/eats/the/whole/row/module.rs";
    let args = serde_json::json!({ "path": path });
    let line =
        render_tool_call_block("read", &args, &ToolStatus::Done, None, Some(40), 40).remove(0);
    // The duration is dropped: the header still ends at its own closing
    // paren, with no padding + `ms` span pushed past the margin.
    assert_eq!(
        line.spans.last().unwrap().content,
        ")",
        "with no room, the header is left intact and the duration is omitted"
    );
}

#[test]
fn running_row_omits_elapsed() {
    let args = serde_json::json!({ "command": "cargo test" });
    let line =
        render_tool_call_block("bash", &args, &ToolStatus::Running, None, None, 80).remove(0);
    assert!(
        !line.spans.last().unwrap().content.ends_with("ms"),
        "a still-running row shows no duration"
    );
}

#[test]
fn local_value_arg_renders_as_plain_summary() {
    let args = serde_json::json!({ "value": "pwd" });
    let lines = render_tool_call_block(
        "run",
        &args,
        &ToolStatus::Done,
        Some(r#"{"code":"ok","summary":"/tmp/project"}"#),
        Some(12),
        80,
    );
    let rendered = lines.iter().map(line_text).collect::<Vec<_>>().join("\n");

    assert!(rendered.contains("run (pwd)"), "{rendered}");
    assert!(!rendered.contains("value="), "{rendered}");
    assert!(rendered.contains("/tmp/project"), "{rendered}");
}

#[test]
fn tool_result_body_preserves_newlines() {
    let args = serde_json::json!({ "value": "ls" });
    let lines = render_tool_call_block(
        "run",
        &args,
        &ToolStatus::Done,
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
    let lines = render_system_block("Profile: claude\n\nInstruction files: CLAUDE.md", 80);

    assert_eq!(lines.len(), 3);
    for line in &lines {
        assert_eq!(line.spans[0].content, "  ");
    }
    assert_eq!(lines[0].spans[1].content, "→ ");
    assert_eq!(lines[0].spans[2].content, "Profile: claude");
    assert_eq!(lines[0].spans[1].style.fg, Some(theme().muted));
    assert_eq!(lines[0].spans[2].style.fg, Some(Color::Reset));
    assert_eq!(lines[1].spans[1].content, "  ");
    assert_eq!(lines[2].spans[2].content, "Instruction files: CLAUDE.md");
}

#[test]
fn system_errors_are_red_without_coloring_ordinary_prose() {
    let ordinary = block_to_lines(
        &TurnBlock::System {
            text: "Configuration refreshed.".into(),
        },
        80,
    );
    let error = block_to_lines(
        &TurnBlock::Error {
            text: "Provider authentication failed".into(),
        },
        80,
    );

    assert_eq!(ordinary[0].spans[1].style.fg, Some(theme().muted));
    assert_eq!(ordinary[0].spans[2].style.fg, Some(Color::Reset));
    assert_eq!(error[0].spans[1].style.fg, Some(theme().err));
    assert_eq!(
        error[0].spans[1].content,
        "✗ Provider authentication failed"
    );
}

/// Your message is marked `▌` in accent, not the input prompt's `❯`.
#[test]
fn user_bar_is_marked_as_your_message() {
    let line = render_user_bar("hi", 10).remove(0);
    assert_eq!(line.spans[0].content, "▌ ");
    assert_eq!(line.spans[0].style.fg, Some(theme().accent));
    assert_eq!(line.spans[1].content, "hi      ");
    assert_eq!(line.spans[1].style.fg, Some(theme().text));
    assert!(line
        .spans
        .iter()
        .all(|span| span.style.bg == Some(theme().raised)));
}

#[test]
fn a_cancelled_turn_is_halted_not_failed() {
    let line = block_to_lines(&TurnBlock::Cancelled, 80).remove(0);
    assert_eq!(line_text(&line), "  ⊘ cancelled");
    assert_eq!(line.spans[1].style.fg, Some(theme().hint));
}

#[test]
fn user_bar_uses_terminal_cells_for_wide_text() {
    let line = render_user_bar("你好abcdef", 8).remove(0);
    assert_eq!(crate::ui_text::line_width(&line), 8);
    let text = line_text(&line);
    assert!(text.ends_with('…'));
}

#[test]
fn markdown_system_blocks_render_commonmark() {
    let lines = render_system_block(
        "## Workspace\n\n| Field | Value |\n| --- | --- |\n| cwd | lulu-coding-agent |",
        80,
    );
    let rendered = lines.iter().map(line_text).collect::<Vec<_>>().join("\n");

    assert!(rendered.contains("Workspace"), "{rendered}");
    assert!(
        rendered.contains('┌') && rendered.contains('│'),
        "{rendered}"
    );
    assert!(!rendered.contains("| Field | Value |"), "{rendered}");
    assert!(!rendered.contains("→"), "{rendered}");
}

#[test]
fn finalized_turn_blocks_share_left_gutter() {
    let blocks = [
        TurnBlock::Thinking {
            text: "reasoning".into(),
            elapsed_ms: Some(1_000),
            expanded: false,
        },
        TurnBlock::Text {
            text: "assistant reply".into(),
        },
        rejected_draft(true),
        TurnBlock::ToolCall {
            call_id: "call-1".into(),
            name: "read".into(),
            args: serde_json::json!({ "path": "Cargo.toml" }),
            status: ToolStatus::Done,
            result: None,
            elapsed_ms: Some(12),
        },
        TurnBlock::Stats {
            in_tok: 12,
            out_tok: 34,
            elapsed_ms: 1_200,
        },
        TurnBlock::Cancelled,
        TurnBlock::Incomplete {
            text: "Stopped before finishing.".into(),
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
    let blocks = vec![
        TurnBlock::UserBar {
            text: hostile.to_string(),
        },
        TurnBlock::Thinking {
            text: hostile.to_string(),
            elapsed_ms: Some(10),
            expanded: true,
        },
        TurnBlock::Text {
            text: hostile.to_string(),
        },
        TurnBlock::RejectedDraft {
            text: hostile.to_string(),
            capability: hostile.to_string(),
            reason: hostile.to_string(),
            expanded: true,
        },
        TurnBlock::ToolCall {
            call_id: "c".to_string(),
            name: "bash".to_string(),
            args: serde_json::json!({ "command": hostile }),
            status: ToolStatus::Error,
            result: Some(tool_result),
            elapsed_ms: Some(5),
        },
        TurnBlock::System {
            text: hostile.to_string(),
        },
        TurnBlock::Incomplete {
            text: hostile.to_string(),
        },
        TurnBlock::Error {
            text: hostile.to_string(),
        },
    ];
    for block in &blocks {
        for line in block_to_lines(block, 80)
            .iter()
            .chain(active_block_to_lines(block, 80).iter())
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

#[test]
fn an_incomplete_turn_is_one_warning_row() {
    let lines = block_to_lines(
        &TurnBlock::Incomplete {
            text: "Stopped before finishing: it said \"Let me read:\" but made no tool call."
                .to_string(),
        },
        120,
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        line_text(&lines[0]),
        "  ▲ Stopped before finishing: it said \"Let me read:\" but made no tool call."
    );
    assert_eq!(lines[0].spans[1].style.fg, Some(theme().warn));
}

fn rejected_draft(expanded: bool) -> TurnBlock {
    TurnBlock::RejectedDraft {
        text: "There are 12.\n\nAll in src.".to_string(),
        capability: "grounding".to_string(),
        reason: "\nthe count 12 is not supported\nquote the search".to_string(),
        expanded,
    }
}

#[test]
fn a_collapsed_rejected_draft_is_one_dim_row_naming_the_capability() {
    let lines = block_to_lines(&rejected_draft(false), 80);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let row = &lines[0];
    assert_eq!(
        line_text(row),
        "  ↻ grounding rejected this draft: the count 12 is not supported  ▸"
    );
    assert_eq!(
        row.spans[1].style.fg,
        Some(theme().hint),
        "the retried glyph is hint, like its row"
    );
    assert_eq!(row.spans[2].style.fg, Some(theme().hint));
    assert!(row.spans[2].style.add_modifier.contains(Modifier::ITALIC));

    let narrow = block_to_lines(&rejected_draft(false), 30);
    assert!(
        crate::ui_text::line_width(&narrow[0]) <= 30 - RIGHT_MARGIN as usize,
        "a long reason is cut to the row: {:?}",
        line_text(&narrow[0])
    );
    assert!(line_text(&narrow[0]).contains('…'));
}

#[test]
fn an_expanded_rejected_draft_shows_the_draft_dimmed() {
    let lines = block_to_lines(&rejected_draft(true), 80);
    let texts: Vec<String> = lines.iter().map(line_text).collect();
    assert!(texts[0].ends_with('▾'), "{texts:?}");
    assert_eq!(texts[1..], ["  There are 12.", "", "  All in src."]);
    assert_eq!(lines[1].spans[0].style.fg, Some(theme().hint));
}

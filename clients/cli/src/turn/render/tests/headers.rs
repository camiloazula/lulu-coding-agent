//! Turn render tests of a step's header row: its glyph, its time, its target, and the footer.

use super::*;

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
    assert_eq!(
        line.spans[0].style.fg,
        Some(theme().hint),
        "the footer is in hint"
    );
}

/// A turn that ran steps says them and the lines its edits changed first,
/// then its time once, then its tokens, all in `hint`.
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

/// Each state's glyph takes its own token: only a finished step is `ok`.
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

/// A running step shows how long it has run (the working mockup's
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

/// The verbs: a step reads as what it did, in the words its tool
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

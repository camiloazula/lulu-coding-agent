//! What the detail view shows of each kind of step (§9.15).

use super::*;
use crate::turn::render::block_to_lines;

fn text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn texts(lines: &[Line<'_>]) -> Vec<String> {
    lines.iter().map(text).collect()
}

fn tool(name: &str, args: Value, status: ToolStatus, result: Value) -> TurnBlock {
    TurnBlock::ToolCall {
        label: crate::registration::label_of(name, &args),
        call_id: "c".to_string(),
        name: name.to_string(),
        args,
        status,
        result: Some(result.to_string()),
        elapsed_ms: Some(6_200),
    }
}

fn failed_run() -> TurnBlock {
    let output = (1..=8)
        .map(|at| format!("line {at}"))
        .collect::<Vec<_>>()
        .join("\n");
    tool(
        "bash",
        serde_json::json!({ "command": "cargo test\n  --workspace" }),
        ToolStatus::Error,
        serde_json::json!({
            "code": "error",
            "summary": "exit 101",
            "error": "the command failed",
            "data": { "exit": 101, "output": output },
        }),
    )
}

/// A failed run's row keeps 3 lines of its output (§9.6); the detail view
/// has the whole command, then the error and every line it printed.
#[test]
fn a_run_shows_its_whole_command_and_output() {
    let run = failed_run();
    assert_eq!(
        block_to_lines(&run, 80).len(),
        4,
        "scrollback: the row and 3 lines"
    );
    let body = body(&run, 80);
    let rows = texts(&body);
    assert_eq!(rows[0], "  $ cargo test");
    assert_eq!(rows[1], "    --workspace");
    assert_eq!(rows[2], "");
    assert_eq!(rows[3], "  the command failed");
    assert_eq!(rows[4], "");
    assert_eq!(
        rows[5..],
        (1..=8).map(|at| format!("  line {at}")).collect::<Vec<_>>()[..]
    );
    assert!(body[0].spans[1].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(body[3].spans[1].style.fg, Some(theme().err));
    assert_eq!(body[5].spans[1].style.fg, Some(theme().text));
    assert!(text(&row(&run, 80)).starts_with("  ✗ Run     cargo test"));
}

/// A read shows the excerpt it returned, a search its data; a step with no
/// result yet says so.
#[test]
fn a_read_shows_its_excerpt_and_other_tools_their_data() {
    let read = tool(
        "read",
        serde_json::json!({ "path": "src/lib.rs" }),
        ToolStatus::Done,
        serde_json::json!({
            "code": "ok",
            "summary": "Read 2 lines",
            "data": { "path": "src/lib.rs", "lines": 2, "excerpt": "   1: a\n   2: b" },
        }),
    );
    assert_eq!(
        texts(&body(&read, 80)),
        ["  Read 2 lines", "", "     1: a", "     2: b"]
    );
    let search = tool(
        "text_search",
        serde_json::json!({ "pattern": "fn" }),
        ToolStatus::Done,
        serde_json::json!({ "code": "ok", "data": { "count": 1 } }),
    );
    assert_eq!(
        texts(&body(&search, 80)),
        ["  {", "    \"count\": 1", "  }"]
    );
    let running = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": "sleep 9" })),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "sleep 9" }),
        status: ToolStatus::Running,
        result: None,
        elapsed_ms: None,
    };
    assert_eq!(
        texts(&body(&running, 80)),
        ["  $ sleep 9", "", "  No output yet"]
    );
    let plain = tool("mcp_x", Value::Null, ToolStatus::Done, Value::Null);
    assert_eq!(texts(&body(&plain, 80)), ["  No output"]);
}

/// The user's own `!cmd` keeps what it printed as its summary: it is the
/// output, in `text`.
#[test]
fn the_users_own_command_shows_what_it_printed() {
    let local = crate::turn::local_tool_block(
        LOCAL_RUN,
        serde_json::json!({ "command": "ls" }),
        ToolStatus::Done,
        "a.rs\nb.rs",
        Some(3),
    );
    let body = body(&local, 80);
    assert_eq!(texts(&body), ["  $ ls", "", "  a.rs", "  b.rs"]);
    assert_eq!(body[2].spans[1].style.fg, Some(theme().text));
}

/// An edit's content is its whole diff; its scrollback diff folds.
#[test]
fn an_edit_shows_its_whole_diff() {
    let before = (1..=30)
        .map(|at| format!("line {at}\n"))
        .collect::<Vec<_>>()
        .concat();
    let after = (1..=20).fold(before.clone(), |text, at| {
        text.replacen(&format!("line {at}\n"), &format!("new {at}\n"), 1)
    });
    let edit = tool(
        "edit",
        serde_json::json!({ "path": "long.txt" }),
        ToolStatus::Done,
        serde_json::json!({
            "code": "ok",
            "data": { "path": "long.txt", "before": before, "after": after },
        }),
    );
    let folded = texts(&block_to_lines(&edit, 80));
    assert!(
        folded
            .last()
            .unwrap()
            .ends_with("more lines  ctrl+o expand"),
        "{folded:#?}"
    );
    let whole = texts(&body(&edit, 80));
    assert_eq!(whole.len(), 43, "{whole:#?}");
    assert!(text(&row(&edit, 80)).contains("+20 −20"));
}

/// A thought's content is its reasoning, as markdown, under `◇ Thought for
/// 3s  ▾`.
#[test]
fn a_thought_shows_its_reasoning() {
    let thought = TurnBlock::Thinking {
        text: "First **this**.\n\nThen that.".to_string(),
        elapsed_ms: Some(3_000),
    };
    assert_eq!(text(&row(&thought, 80)), "  ◇ Thought for 3s  ▾");
    assert_eq!(
        texts(&body(&thought, 80)),
        ["  First this.", "", "  Then that."]
    );
}

/// Every step, oldest first: a folded run is each of its steps; messages,
/// answers, notices and an empty thought are not steps.
#[test]
fn the_steps_are_every_tool_call_thought_and_draft() {
    let read = |path: &str| {
        tool(
            "read",
            serde_json::json!({ "path": path }),
            ToolStatus::Done,
            Value::Null,
        )
    };
    let blocks = [
        TurnBlock::UserBar {
            text: "go".to_string(),
            verb_len: None,
        },
        TurnBlock::Thinking {
            text: " ".to_string(),
            elapsed_ms: None,
        },
        TurnBlock::Thinking {
            text: "why".to_string(),
            elapsed_ms: None,
        },
        TurnBlock::Steps {
            steps: vec![read("a"), read("b"), read("c")],
        },
        TurnBlock::Text {
            text: "done".to_string(),
        },
        TurnBlock::RejectedDraft {
            text: "draft".to_string(),
            capability: "grounding".to_string(),
            reason: "no".to_string(),
            continues: false,
        },
        TurnBlock::System {
            text: "→".to_string(),
        },
    ];
    let found = steps(&blocks);
    assert_eq!(found.len(), 5);
    assert!(matches!(found[0], TurnBlock::Thinking { text, .. } if text == "why"));
    for (at, path) in ["a", "b", "c"].into_iter().enumerate() {
        assert!(matches!(found[1 + at], TurnBlock::ToolCall { args, .. } if args["path"] == path));
    }
    assert!(matches!(found[4], TurnBlock::RejectedDraft { .. }));
}

/// The search ignores case, finds every occurrence in reading order, and
/// never overlaps one with the next.
#[test]
fn occurrences_ignore_case_and_come_in_reading_order() {
    let body = vec![
        Line::from(vec![Span::raw("  Time"), Span::raw("out timeout")]),
        Line::from("  nothing"),
        Line::from("  TIMEOUT"),
    ];
    assert_eq!(occurrences(&body, "timeout"), [(0, 2), (0, 10), (2, 2)]);
    assert_eq!(occurrences(&body, "aa"), []);
    assert_eq!(occurrences(&[Line::from("aaaa")], "aa"), [(0, 0), (0, 2)]);
    assert!(occurrences(&body, "").is_empty());
}

/// A match is painted on `accent_soft` across the spans it spans; the
/// current one is also bold; the rest of the row keeps its style.
#[test]
fn a_match_is_highlighted_across_spans() {
    let red = Style::default().fg(theme().err);
    let line = Line::from(vec![Span::styled("ab", red), Span::raw("cd")]);
    let marked = highlight(line, &[(1, 2, true)]);
    assert_eq!(texts(std::slice::from_ref(&marked)), ["abcd"]);
    let spans = &marked.spans;
    assert_eq!(spans.len(), 4, "{spans:?}");
    assert_eq!(spans[0].style, red);
    assert_eq!(spans[1].content, "b");
    assert_eq!(spans[1].style.bg, Some(theme().accent_soft));
    assert!(spans[1].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(spans[1].style.fg, Some(theme().err));
    assert_eq!(spans[2].content, "c");
    assert_eq!(spans[2].style.bg, Some(theme().accent_soft));
    assert_eq!(spans[3].style, Style::default());
    let other = highlight(Line::from("abc"), &[(0, 1, false)]);
    assert!(!other.spans[0].style.add_modifier.contains(Modifier::BOLD));
}

/// `y` copies the content without the gutter or trailing spaces.
#[test]
fn the_copy_is_the_content_as_plain_text() {
    let run = failed_run();
    let copied = plain(&body(&run, 80));
    assert!(copied.starts_with("$ cargo test\n  --workspace\n\nthe command failed\n"));
    assert!(copied.ends_with("line 7\nline 8"));
}

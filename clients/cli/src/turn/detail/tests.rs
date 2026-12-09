//! What the detail view shows of each kind of step (§9.15).

use super::*;
use crate::turn::render::block_to_lines;
use crate::turn::step::LOCAL_RUN;
use crate::turn::ToolStatus;
use serde_json::Value;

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
        progress: agent::turn::Progress::default(),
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
    let body = body(&run, 80, None);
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
            "data": { "path": "src/lib.rs", "lines": 2, "excerpt": "1: a\n2: b" },
        }),
    );
    assert_eq!(
        texts(&body(&read, 80, None)),
        ["  Read 2 lines", "", "  1: a", "  2: b"]
    );
    let search = tool(
        "text_search",
        serde_json::json!({ "pattern": "fn" }),
        ToolStatus::Done,
        serde_json::json!({ "code": "ok", "data": { "count": 1 } }),
    );
    assert_eq!(
        texts(&body(&search, 80, None)),
        ["  {", "    \"count\": 1", "  }"]
    );
    let hits = tool(
        "text_search",
        serde_json::json!({ "pattern": "fn" }),
        ToolStatus::Done,
        serde_json::json!({
            "code": "ok",
            "summary": "2 hit(s)",
            "data": { "hits": "a.rs:1: fn a\nb.rs:2: fn b", "count": 2 },
        }),
    );
    assert_eq!(
        texts(&body(&hits, 80, None)),
        ["  2 hit(s)", "", "  a.rs:1: fn a", "  b.rs:2: fn b"]
    );
    let running = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": "sleep 9" })),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "sleep 9" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    };
    assert_eq!(
        texts(&body(&running, 80, None)),
        ["  $ sleep 9", "", "  No output yet"]
    );
    let plain = tool("mcp_x", Value::Null, ToolStatus::Done, Value::Null);
    assert_eq!(texts(&body(&plain, 80, None)), ["  No output"]);
}

/// A running `wait` opens on the command of the job it waits for, then the
/// lines the job has printed since; the terminal shows no link to the step that
/// started it.
#[test]
fn a_running_wait_shows_its_jobs_command_and_the_lines_it_streams() {
    let job = JobLink::About {
        command: Some("just verify".to_string()),
        started_by: None,
    };
    let waiting = |text: &str| TurnBlock::ToolCall {
        label: crate::registration::label_of("wait", &serde_json::json!({})),
        call_id: "w".to_string(),
        name: "wait".to_string(),
        args: serde_json::json!({}),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress {
            text: text.to_string(),
            spent: false,
        },
        elapsed_ms: None,
    };
    assert_eq!(
        texts(&body(&waiting(""), 80, Some(&job))),
        ["  $ just verify", "", "  No output yet"]
    );
    assert_eq!(
        texts(&body(&waiting("compiling\nlinking\n"), 80, Some(&job))),
        ["  $ just verify", "", "  compiling", "  linking"]
    );
}

/// A running command shows the lines it has printed so far, under its command
/// line, in the text tone; the first line is there before the command ends.
#[test]
fn a_running_run_shows_the_lines_it_has_printed() {
    let args = serde_json::json!({ "command": "make" });
    let running = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &args),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args,
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress {
            text: "compiling a\ncompiling b\n".to_string(),
            spent: false,
        },
        elapsed_ms: None,
    };
    let body = body(&running, 80, None);
    assert_eq!(
        texts(&body),
        ["  $ make", "", "  compiling a", "  compiling b"]
    );
    assert_eq!(body[2].spans[1].style.fg, Some(theme().text));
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
    let body = body(&local, 80, None);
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
    let whole = texts(&body(&edit, 80, None));
    assert_eq!(whole.len(), 43, "{whole:#?}");
    assert!(text(&row(&edit, 80)).contains("+20 −20"));
}

/// A thought's content is its reasoning, as markdown, under `✻ Thought for
/// 3s  ▾`.
#[test]
fn a_thought_shows_its_reasoning() {
    let thought = TurnBlock::Thinking {
        text: "First **this**.\n\nThen that.".to_string(),
        elapsed_ms: Some(3_000),
    };
    assert_eq!(text(&row(&thought, 80)), "  ✻ Thought for 3s  ▾");
    assert_eq!(
        texts(&body(&thought, 80, None)),
        ["  First this.", "", "  Then that."]
    );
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

/// `y` copies the content as its source text: the command whole, not the
/// rows as drawn.
#[test]
fn the_copy_is_the_content_as_plain_text() {
    let run = failed_run();
    let copied = shared::content(&run).plain();
    assert!(copied.starts_with("$ cargo test\n  --workspace\n\nthe command failed\n"));
    assert!(copied.ends_with("line 7\nline 8"));
}

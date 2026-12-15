//! What the detail view shows of each kind of step, and how it is searched.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use serde_json::{json, Value};

use super::*;
use crate::input::field::FieldEdit;
use crate::turn::job::JobLink;
use crate::turn::steps::LOCAL_RUN;

fn tool(name: &str, args: Value, status: ToolStatus, result: Value) -> Block {
    Block::ToolCall {
        label: capabilities_core::tool_label(name, &args),
        call_id: "c".to_string(),
        name: name.to_string(),
        args,
        status,
        result: Some(result.to_string()),
        progress: Progress::default(),
        elapsed_ms: Some(6_200),
    }
}

fn texts(content: &Content) -> Vec<String> {
    content.lines().into_iter().map(|row| row.text).collect()
}

fn pieces(content: Content) -> Vec<(String, PieceTone)> {
    match content {
        Content::Pieces(pieces) => pieces.into_iter().map(|p| (p.text, p.tone)).collect(),
        other => panic!("not pieces: {other:?}"),
    }
}

fn failed_run() -> Block {
    let output = (1..=8)
        .map(|at| format!("line {at}"))
        .collect::<Vec<_>>()
        .join("\n");
    tool(
        "bash",
        json!({ "command": "cargo test\n  --workspace" }),
        ToolStatus::Error,
        json!({
            "code": "error",
            "summary": "exit 101",
            "error": "the command failed",
            "data": { "exit": 101, "output": output },
        }),
    )
}

/// `line 1\n` to `line N\n`.
fn numbered(lines: usize) -> String {
    (1..=lines)
        .map(|at| format!("line {at}\n"))
        .collect::<Vec<_>>()
        .concat()
}

fn edit(before: &str, after: &str) -> Block {
    tool(
        "edit",
        json!({ "path": "long.txt" }),
        ToolStatus::Done,
        json!({ "code": "ok", "data": { "path": "long.txt", "before": before, "after": after } }),
    )
}

/// Every step, oldest first: a folded run is each of its steps; messages,
/// answers, notices and an empty thought are not steps.
#[test]
fn the_steps_are_every_tool_call_thought_and_draft() {
    let read = |path: &str| {
        tool(
            "read",
            json!({ "path": path }),
            ToolStatus::Done,
            Value::Null,
        )
    };
    let blocks = [
        Block::UserBar {
            text: "go".to_string(),
            verb_len: None,
        },
        Block::Thinking {
            text: " ".to_string(),
            elapsed_ms: None,
        },
        Block::Thinking {
            text: "why".to_string(),
            elapsed_ms: None,
        },
        Block::Steps {
            steps: vec![read("a"), read("b"), read("c")],
        },
        Block::Text {
            text: "done".to_string(),
        },
        Block::RejectedDraft {
            text: "draft".to_string(),
            capability: "grounding".to_string(),
            reason: "no".to_string(),
            continues: false,
        },
        Block::System {
            text: "→".to_string(),
        },
    ];
    let found = steps(&blocks);
    assert_eq!(found.len(), 5);
    assert!(matches!(found[0], Block::Thinking { text, .. } if text == "why"));
    for (at, path) in ["a", "b", "c"].into_iter().enumerate() {
        assert!(matches!(found[1 + at], Block::ToolCall { args, .. } if args["path"] == path));
    }
    assert!(matches!(found[4], Block::RejectedDraft { .. }));

    assert!(!has_step(&blocks[0]));
    assert!(!is_step(&blocks[1]), "an empty thought is not a step");
    assert!(is_step(&blocks[2]));
    assert!(has_step(&blocks[3]) && !is_step(&blocks[3]));
    assert!(!has_step(&Block::Steps { steps: Vec::new() }));
}

#[test]
fn the_counter_counts_from_one_and_stepping_stops_at_the_ends() {
    assert_eq!(counter(2, 7), "step 3 of 7");
    assert_eq!(counter(0, 1), "step 1 of 1");
    assert_eq!(neighbour(2, 3, true), 2, "the last stays last");
    assert_eq!(neighbour(1, 3, true), 2);
    assert_eq!(neighbour(1, 3, false), 0);
    assert_eq!(neighbour(0, 3, false), 0, "the first stays first");
    assert_eq!(neighbour(0, 0, true), 0, "no steps at all");
}

/// A run shows its whole command, then the error and every line it printed.
#[test]
fn a_run_shows_its_whole_command_and_output() {
    let found = pieces(content(&failed_run()));
    let output = (1..=8)
        .map(|at| format!("line {at}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        found,
        [
            ("$ cargo test\n  --workspace".to_string(), PieceTone::Strong),
            (String::new(), PieceTone::Text),
            ("the command failed".to_string(), PieceTone::Err),
            (String::new(), PieceTone::Text),
            (output, PieceTone::Text),
        ]
    );
}

/// A read shows the excerpt it returned, a search its hit lines and a map its
/// rows, as text; other data shows as JSON; a step with no result says so.
#[test]
fn a_read_shows_its_excerpt_and_other_tools_their_data() {
    let read = tool(
        "read",
        json!({ "path": "src/lib.rs" }),
        ToolStatus::Done,
        json!({
            "code": "ok",
            "summary": "Read 2 lines",
            "data": { "path": "src/lib.rs", "lines": 2, "excerpt": "1: a\n2: b" },
        }),
    );
    assert_eq!(
        pieces(content(&read)),
        [
            ("Read 2 lines".to_string(), PieceTone::Muted),
            (String::new(), PieceTone::Text),
            ("1: a\n2: b".to_string(), PieceTone::Text),
        ]
    );
    let search = tool(
        "text_search",
        json!({ "pattern": "fn" }),
        ToolStatus::Done,
        json!({ "code": "ok", "data": { "count": 1 } }),
    );
    assert_eq!(
        texts(&content(&search)),
        ["{", "  \"count\": 1", "}"],
        "the data, pretty"
    );
    let hits = tool(
        "text_search",
        json!({ "pattern": "fn" }),
        ToolStatus::Done,
        json!({
            "code": "ok",
            "summary": "2 hit(s) across 2 file(s)",
            "data": { "hits": "a.rs:1: fn a\nb.rs:2: fn b", "count": 2, "truncated": false },
        }),
    );
    assert_eq!(
        texts(&content(&hits)),
        [
            "2 hit(s) across 2 file(s)",
            "",
            "a.rs:1: fn a",
            "b.rs:2: fn b"
        ],
        "the hit lines, as text"
    );
    let folded = tool(
        "repo_map",
        json!({}),
        ToolStatus::Done,
        json!({
            "code": "ok",
            "data": { "map": "", "directories": "a: 1 files, 2 symbols\nb: 3 files, 4 symbols" },
        }),
    );
    assert_eq!(
        texts(&content(&folded)),
        ["a: 1 files, 2 symbols", "b: 3 files, 4 symbols"],
        "an empty map gives way to its directory rows"
    );
    let plain = tool("mcp_x", Value::Null, ToolStatus::Done, Value::Null);
    assert_eq!(
        pieces(content(&plain)),
        [("No output".to_string(), PieceTone::Hint)]
    );
}

#[test]
fn a_running_run_shows_its_command_and_no_output_yet() {
    let args = json!({ "command": "sleep 9" });
    let running = Block::ToolCall {
        label: capabilities_core::tool_label("bash", &args),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args,
        status: ToolStatus::Running,
        result: None,
        progress: Progress::default(),
        elapsed_ms: None,
    };
    assert_eq!(
        pieces(content(&running)),
        [
            ("$ sleep 9".to_string(), PieceTone::Strong),
            (String::new(), PieceTone::Text),
            ("No output yet".to_string(), PieceTone::Hint),
        ]
    );
}

/// A `wait` has no arguments: its page opens on the command of the job it is
/// about, as a `bash` step's does, then the lines the job prints while it
/// waits, and says nothing is there only before the first.
#[test]
fn a_running_wait_shows_its_jobs_command_and_the_lines_it_streams() {
    let job = JobLink::About {
        command: Some("just verify".to_string()),
        started_by: None,
    };
    let waiting = |text: &str| Block::ToolCall {
        label: capabilities_core::tool_label("wait", &json!({})),
        call_id: "w".to_string(),
        name: "wait".to_string(),
        args: json!({}),
        status: ToolStatus::Running,
        result: None,
        progress: Progress {
            text: text.to_string(),
            spent: false,
        },
        elapsed_ms: None,
    };
    let head = [
        ("$ just verify".to_string(), PieceTone::Strong),
        (String::new(), PieceTone::Text),
    ];
    assert_eq!(
        pieces(content_in(&waiting(""), Some(&job))),
        [
            head.as_slice(),
            &[("No output yet".to_string(), PieceTone::Hint)]
        ]
        .concat()
    );
    assert_eq!(
        pieces(content_in(&waiting("compiling\nlinking\n"), Some(&job))),
        [
            head.as_slice(),
            &[("compiling\nlinking".to_string(), PieceTone::Text)]
        ]
        .concat()
    );
    // No link: the page is what it was.
    assert_eq!(
        pieces(content(&waiting(""))),
        [("No output yet".to_string(), PieceTone::Hint)]
    );
}

/// A `wait` that returned shows its job's command, then its result as any
/// step's: a stop too.
#[test]
fn a_settled_wait_and_stop_open_on_the_command_then_what_they_returned() {
    let job = JobLink::About {
        command: Some("npm start\n  --port 80".to_string()),
        started_by: None,
    };
    let result = json!({
        "code": "ok",
        "summary": "stopped job 1 after 9s",
        "data": { "of_job": 1, "command": "npm start", "output": "listening" },
    });
    for name in ["wait", "stop"] {
        let step = tool(name, json!({}), ToolStatus::Done, result.clone());
        assert_eq!(
            pieces(content_in(&step, Some(&job))),
            [
                ("$ npm start\n  --port 80".to_string(), PieceTone::Strong),
                (String::new(), PieceTone::Text),
                ("stopped job 1 after 9s".to_string(), PieceTone::Muted),
                (String::new(), PieceTone::Text),
                ("listening".to_string(), PieceTone::Text),
            ],
            "{name}"
        );
    }
    // A link that knows no command adds no row.
    let unknown = JobLink::About {
        command: None,
        started_by: None,
    };
    let step = tool("wait", json!({}), ToolStatus::Done, result);
    assert_eq!(pieces(content_in(&step, Some(&unknown))).len(), 3);
}

/// The user's own `!cmd` keeps what it printed as its summary: it is the
/// output, in `Text`.
#[test]
fn the_users_own_command_shows_what_it_printed() {
    let args = json!({ "command": "ls" });
    let local = Block::ToolCall {
        label: capabilities_core::tool_label(LOCAL_RUN, &args),
        call_id: "local-command".to_string(),
        name: LOCAL_RUN.to_string(),
        args,
        status: ToolStatus::Done,
        result: Some(json!({ "code": "ok", "summary": "a.rs\nb.rs" }).to_string()),
        progress: Progress::default(),
        elapsed_ms: Some(3),
    };
    assert_eq!(
        pieces(content(&local)),
        [
            ("$ ls".to_string(), PieceTone::Strong),
            (String::new(), PieceTone::Text),
            ("a.rs\nb.rs".to_string(), PieceTone::Text),
        ]
    );
}

/// An edit's content is its whole diff, with three rows of context; a new
/// file's is every line; a failed edit is an ordinary step.
#[test]
fn an_edit_and_a_new_file_show_their_whole_diff() {
    let before = numbered(30);
    let after = (1..=20).fold(before.clone(), |text, at| {
        text.replacen(&format!("line {at}\n"), &format!("new {at}\n"), 1)
    });
    let Content::Diff(change) = content(&edit(&before, &after)) else {
        panic!("an edit is a diff");
    };
    assert_eq!(change.path, "long.txt");
    assert_eq!(change.before.as_deref(), Some(before.as_str()));
    let whole = Content::Diff(change);
    let rows = whole.lines();
    // 20 removed, 20 added, 3 context rows after them; no fold row.
    assert_eq!(rows.len(), 43, "{rows:#?}");
    assert_eq!(rows[0].text, "− line 1");
    assert_eq!(rows[20].text, "+ new 1");
    assert_eq!(rows[42].text, "  line 23");
    assert!(rows.iter().all(|row| row.tone == PieceTone::Text));

    let created = tool(
        "write",
        json!({ "path": "new.rs" }),
        ToolStatus::Done,
        json!({
            "code": "ok",
            "data": { "path": "new.rs", "created": true, "after": "fn a() {}\nfn b() {}\n" },
        }),
    );
    let Content::Diff(change) = content(&created) else {
        panic!("a write is a diff");
    };
    assert_eq!(change.before, None);
    assert_eq!(Content::Diff(change).plain(), "+ fn a() {}\n+ fn b() {}");

    let failed = tool(
        "edit",
        json!({ "path": "x" }),
        ToolStatus::Error,
        json!({ "code": "error", "error": "no match" }),
    );
    assert_eq!(
        pieces(content(&failed)),
        [("no match".to_string(), PieceTone::Err)]
    );
}

/// A hunk that does not start the file has a header row, a hint.
#[test]
fn a_diff_hunk_header_is_a_hint_row() {
    let before = numbered(40);
    let after = before.replace("line 30\n", "line THIRTY\n");
    let rows = content(&edit(&before, &after)).lines();
    assert_eq!(rows[0].tone, PieceTone::Hint);
    assert!(rows[0].text.starts_with("⋯ "), "{rows:#?}");
    assert_eq!(rows[1].text, "  line 27");
}

/// A thought is its reasoning; a draft is why it was sent back, then the
/// draft.
#[test]
fn a_thought_and_a_draft_show_their_words() {
    let thought = Block::Thinking {
        text: "First **this**.\n\nThen that.".to_string(),
        elapsed_ms: Some(3_000),
    };
    let found = content(&thought);
    assert!(matches!(&found, Content::Markdown(text) if text == "First **this**.\n\nThen that."));
    assert_eq!(found.plain(), "First **this**.\n\nThen that.");
    assert_eq!(texts(&found), ["First **this**.", "", "Then that."]);
    assert!(found.lines().iter().all(|row| row.tone == PieceTone::Muted));

    let draft = Block::RejectedDraft {
        text: "All in src.".to_string(),
        capability: "grounding".to_string(),
        reason: " no evidence\nread first \n".to_string(),
        continues: false,
    };
    let found = content(&draft);
    assert!(matches!(
        &found,
        Content::Draft { reason, text } if reason == "no evidence\nread first" && text == "All in src."
    ));
    assert_eq!(found.plain(), "no evidence\nread first\n\nAll in src.");
    let rows = found.lines();
    assert_eq!(
        rows.iter().map(|row| row.tone).collect::<Vec<_>>(),
        [
            PieceTone::Muted,
            PieceTone::Muted,
            PieceTone::Text,
            PieceTone::Text
        ]
    );
}

/// A block that is not a step has no content.
#[test]
fn a_message_has_no_content() {
    let found = content(&Block::Text {
        text: "hi".to_string(),
    });
    assert!(matches!(&found, Content::Pieces(pieces) if pieces.is_empty()));
    assert_eq!(found.plain(), "");
}

/// `y` copies the content as source text; the lines are the same text.
#[test]
fn the_copy_is_the_content_as_plain_text() {
    let found = content(&failed_run());
    let copied = found.plain();
    assert!(copied.starts_with("$ cargo test\n  --workspace\n\nthe command failed\n\nline 1\n"));
    assert!(copied.ends_with("line 7\nline 8"));
    for found in [
        found,
        content(&edit("a\nb\n", "a\nc\n")),
        Content::Markdown("one\n\ntwo".to_string()),
        Content::Draft {
            reason: "why".to_string(),
            text: "text\nmore".to_string(),
        },
        Content::Pieces(vec![Piece {
            text: "a\n".to_string(),
            tone: PieceTone::Text,
        }]),
    ] {
        let joined = found
            .lines()
            .into_iter()
            .map(|row| row.text)
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(found.plain(), joined);
    }
    assert_eq!(content(&edit("a\nb\n", "a\nc\n")).plain(), "  a\n− b\n+ c");
}

/// The search ignores case, finds every occurrence in reading order, and
/// never overlaps one with the next.
#[test]
fn occurrences_ignore_case_and_come_in_reading_order() {
    let rows = ["  Timeout timeout", "  nothing", "  TIMEOUT"];
    assert_eq!(occurrences(rows, "timeout"), [(0, 2), (0, 10), (2, 2)]);
    assert_eq!(occurrences(rows, "aa"), []);
    assert_eq!(occurrences(["aaaa"], "aa"), [(0, 0), (0, 2)]);
    assert!(occurrences(rows, "").is_empty());
    assert_eq!(
        occurrences(vec![String::from("Ünï")], "ÜN"),
        [(0, 0)],
        "owned rows, folded"
    );
}

#[test]
fn the_search_field_edits_and_steps() {
    let mut search = Search::default();
    for ch in "ab".chars() {
        search.query.apply(FieldEdit::Insert(ch));
    }
    assert_eq!(search.query, "ab");
    search.query.apply(FieldEdit::Backspace);
    assert_eq!(search.query, "a");
    assert_eq!(search.place(3), "1 of 3");

    search.advance(3);
    assert_eq!(search.current, 1);
    assert_eq!(search.place(3), "2 of 3");
    search.advance(3);
    search.advance(3);
    assert_eq!(search.current, 0, "the last goes round to the first");
    search.advance(0);
    assert_eq!(search.current, 0, "nothing to move among");

    search.current = 2;
    search.clear();
    assert_eq!(search, Search::default());
    assert_eq!(search.place(5), "", "an empty query says nothing");

    search.query.apply(FieldEdit::Insert('z'));
    assert_eq!(search.place(0), "no matches");
}

/// Typing goes to the first occurrence at or below the top row.
#[test]
fn seek_goes_to_the_first_occurrence_at_or_below_the_top() {
    let found = [(1, 0), (4, 2), (9, 1)];
    let mut search = Search::default();
    assert_eq!(search.seek(&found, 0), Some(1));
    assert_eq!(search.current, 0);
    assert_eq!(search.seek(&found, 4), Some(4));
    assert_eq!(search.current, 1);
    assert_eq!(search.seek(&found, 5), Some(9));
    assert_eq!(search.current, 2);
    assert_eq!(search.seek(&found, 10), Some(1), "none below: the first");
    assert_eq!(search.current, 0);

    search.current = 2;
    assert_eq!(search.seek(&[], 0), None);
    assert_eq!(search.current, 0, "no occurrences");
}

/// A running command's content is what it has printed so far; before the
/// first line it says so, and the result takes over when it ends.
#[test]
fn a_running_run_shows_the_lines_it_has_printed() {
    let args = json!({ "command": "make" });
    let mut running = Block::ToolCall {
        label: capabilities_core::tool_label("bash", &args),
        call_id: "c".to_string(),
        name: "bash".to_string(),
        args,
        status: ToolStatus::Running,
        result: None,
        progress: Progress {
            text: "compiling a\ncompiling b\n".to_string(),
            spent: false,
        },
        elapsed_ms: None,
    };
    assert_eq!(
        pieces(content(&running)),
        [
            ("$ make".to_string(), PieceTone::Strong),
            (String::new(), PieceTone::Text),
            ("compiling a\ncompiling b".to_string(), PieceTone::Text),
        ]
    );
    // A run that has printed nothing keeps its hint.
    if let Block::ToolCall { progress, .. } = &mut running {
        progress.text.clear();
    }
    assert_eq!(pieces(content(&running))[2].1, PieceTone::Hint);
}

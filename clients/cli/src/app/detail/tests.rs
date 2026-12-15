//! The detail view's state: opening on the last step, moving between steps,
//! scrolling, searching.

use super::*;
use crate::turn::ToolStatus;

fn test_app() -> App {
    App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(agent::Config::default()),
        Arc::new(agent::Config::default()),
        None,
        vec![],
    )
}

/// A run that printed `lines` lines, `line 1` to `line N`.
pub(crate) fn run(command: &str, lines: usize) -> TurnBlock {
    let output = (1..=lines)
        .map(|at| format!("line {at}"))
        .collect::<Vec<_>>()
        .join("\n");
    TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": command })),
        call_id: command.to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": command }),
        status: ToolStatus::Done,
        result: Some(
            serde_json::json!({ "code": "ok", "data": { "exit": 0, "output": output } })
                .to_string(),
        ),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(10),
    }
}

/// An app whose conversation holds three steps: two printed, one waiting
/// to print.
fn three_steps() -> App {
    let mut app = test_app();
    app.push_transcript_cell(TurnBlock::UserBar {
        text: "go".to_string(),
        verb_len: None,
    });
    app.push_transcript_cell(run("first", 3));
    app.push_transcript_cell(TurnBlock::Text {
        text: "between".to_string(),
    });
    app.push_transcript_cell(run("second", 60));
    app.conversation
        .transcript
        .pending_blocks
        .push(run("third", 2));
    app
}

fn shown_command(app: &mut App) -> String {
    app.detail_text()
        .unwrap()
        .lines()
        .next()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn it_opens_on_the_last_step_and_only_when_there_is_one() {
    let mut app = test_app();
    assert!(!app.open_detail(), "no step yet");
    assert!(app.detail.is_none());

    let mut app = three_steps();
    assert!(app.open_detail());
    let (_, count) = app.detail_content().unwrap();
    assert_eq!(count, 3);
    assert_eq!(app.detail.as_ref().unwrap().step, 2);
    assert_eq!(
        shown_command(&mut app),
        "$ third",
        "not yet printed, still a step"
    );
}

/// `←` `→` move between the steps, stopping at the ends, each from its top.
#[test]
fn left_and_right_move_between_steps() {
    let mut app = three_steps();
    app.open_detail();
    app.step_detail(true);
    assert_eq!(app.detail.as_ref().unwrap().step, 2, "the last stays last");
    app.step_detail(false);
    assert_eq!(shown_command(&mut app), "$ second");
    app.scroll_detail(true);
    assert_eq!(app.detail.as_ref().unwrap().scroll, 1);
    app.step_detail(false);
    assert_eq!(shown_command(&mut app), "$ first");
    assert_eq!(app.detail.as_ref().unwrap().scroll, 0, "from the top");
    app.step_detail(false);
    assert_eq!(
        app.detail.as_ref().unwrap().step,
        0,
        "the first stays first"
    );
}

/// `↑` `↓` scroll a row at a time within the content, never past its end.
#[test]
fn up_and_down_scroll_within_the_content() {
    let mut app = three_steps();
    app.open_detail();
    app.step_detail(false);
    app.fit_detail(80, 24);
    // `$ second`, a blank row, 60 lines: 62 rows, 19 on screen.
    let last = 62 - 19;
    for _ in 0..100 {
        app.scroll_detail(true);
    }
    assert_eq!(app.detail.as_ref().unwrap().scroll, last);
    app.scroll_detail(false);
    assert_eq!(app.detail.as_ref().unwrap().scroll, last - 1);
    // A taller screen shows more: the scroll follows.
    app.fit_detail(80, 60);
    assert_eq!(app.detail.as_ref().unwrap().scroll, 62 - 55);
    for _ in 0..100 {
        app.scroll_detail(false);
    }
    assert_eq!(app.detail.as_ref().unwrap().scroll, 0);
}

/// `/` opens the search; typing goes to the first occurrence at or below
/// the top row, `enter` to the next (round to the first), `ctrl+u` clears.
#[test]
fn the_search_finds_and_steps_through_occurrences() {
    let mut app = three_steps();
    app.open_detail();
    app.step_detail(false);
    app.fit_detail(80, 24);
    app.open_detail_search();
    for ch in "LINE 5".chars() {
        app.type_detail_search(FieldEdit::Insert(ch));
    }
    // `line 5`, `line 50` … `line 59`: 11 occurrences; the first on row 6.
    let view = app.detail.as_ref().unwrap();
    assert_eq!(view.search.as_ref().unwrap().current, 0);
    assert_eq!(view.scroll, 6);
    app.next_detail_match();
    let view = app.detail.as_ref().unwrap();
    assert_eq!(view.search.as_ref().unwrap().current, 1);
    assert_eq!(
        view.scroll, 43,
        "`line 50` is on row 51: on screen, as far down as the content goes"
    );
    for _ in 0..10 {
        app.next_detail_match();
    }
    let view = app.detail.as_ref().unwrap();
    assert_eq!(
        view.search.as_ref().unwrap().current,
        0,
        "round to the first"
    );
    assert_eq!(view.scroll, 6);

    // Typing from further down finds the next occurrence below the top.
    app.detail.as_mut().unwrap().scroll = 20;
    app.type_detail_search(FieldEdit::Backspace);
    app.type_detail_search(FieldEdit::Insert('5'));
    assert_eq!(
        app.detail
            .as_ref()
            .unwrap()
            .search
            .as_ref()
            .unwrap()
            .current,
        1
    );

    app.clear_detail_search();
    let search = app.detail.as_ref().unwrap().search.clone().unwrap();
    assert_eq!(search, Search::default());
    for ch in "zzz".chars() {
        app.type_detail_search(FieldEdit::Insert(ch));
    }
    let (content, _) = app.detail_content().unwrap();
    assert!(app
        .detail
        .as_ref()
        .unwrap()
        .occurrences(&content.body)
        .is_empty());
}

/// The copy is the shown step's content.
#[test]
fn the_copy_is_the_shown_step() {
    let mut app = three_steps();
    app.open_detail();
    assert_eq!(app.detail_text().unwrap(), "$ third\n\nline 1\nline 2");
}

/// A `wait` has no arguments: the view opens it on the command of the job
/// it is about, which the `bash` step before it started.
#[test]
fn a_wait_opens_on_the_command_of_its_job() {
    let mut app = test_app();
    let started = TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &serde_json::json!({ "command": "make" })),
        call_id: "b".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "make", "background": true }),
        status: ToolStatus::Done,
        result: Some(
            serde_json::json!({ "code": "ok", "data": { "job": 1, "output": "" } }).to_string(),
        ),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(10),
    };
    let waiting = TurnBlock::ToolCall {
        label: crate::registration::label_of("wait", &serde_json::json!({})),
        call_id: "w".to_string(),
        name: "wait".to_string(),
        args: serde_json::json!({}),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress {
            text: "compiling\n".to_string(),
            spent: false,
        },
        elapsed_ms: None,
    };
    app.push_transcript_cell(started);
    app.conversation.transcript.running_steps.push(waiting);
    assert!(app.open_detail());
    assert_eq!(app.detail_text().unwrap(), "$ make\n\ncompiling");
}

/// A view whose steps went (the conversation was cleared) closes.
#[test]
fn a_cleared_conversation_closes_the_view() {
    let mut app = three_steps();
    app.open_detail();
    app.clear_conversation_view();
    assert!(app.detail.is_none());

    let mut app = three_steps();
    app.open_detail();
    app.conversation.transcript.transcript_cells.clear();
    app.conversation.transcript.pending_blocks.clear();
    assert!(app.detail_content().is_none());
    assert!(app.detail.is_none());
}

/// A step that settles while the view is open joins the count; the view
/// stays on its step.
#[test]
fn a_step_that_settles_meanwhile_joins_the_count() {
    let mut app = three_steps();
    app.open_detail();
    app.conversation
        .transcript
        .pending_blocks
        .push(run("fourth", 1));
    let (_, count) = app.detail_content().unwrap();
    assert_eq!(count, 4);
    assert_eq!(shown_command(&mut app), "$ third");
    app.step_detail(true);
    assert_eq!(shown_command(&mut app), "$ fourth");
}

/// A line a command prints before it ends is in the detail view: the view
/// opens on the running step, reads the new lines as they arrive, and the
/// result replaces them when the command ends.
#[tokio::test]
async fn a_running_command_shows_its_lines_before_it_ends() {
    use crate::events::agent_events::handle_agent_event;
    use agent::AgentEvent;

    let mut app = test_app();
    app.start_stream();
    let args = serde_json::json!({ "command": "make" });
    handle_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: crate::registration::label_of("bash", &args),
            args,
            call_id: "c1".to_string(),
        },
    )
    .await;
    assert!(app.open_detail(), "a running step can be opened");
    assert!(
        app.detail_text().unwrap().ends_with("No output yet"),
        "nothing printed yet"
    );

    let progress = |chunk: &str| AgentEvent::ToolProgress {
        call_id: "c1".to_string(),
        chunk: chunk.to_string(),
        spent: false,
    };
    handle_agent_event(&mut app, progress("compiling a\n")).await;
    assert!(app.detail_text().unwrap().ends_with("compiling a"));
    handle_agent_event(&mut app, progress("compiling b\n")).await;
    let lines = app.detail_text().unwrap();
    assert!(lines.ends_with("compiling a\ncompiling b"), "{lines}");
    let (shown, count) = app.detail_content().unwrap();
    assert_eq!(count, 1);
    assert_eq!(shown.body.len(), 4, "the command, a blank, two lines");

    handle_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"ok","summary":"exit=0: done","data":{"exit":0,"output":"done"}}"#
                .to_string(),
            held: None,
        },
    )
    .await;
    let ended = app.detail_text().unwrap();
    assert!(
        ended.contains("done") && !ended.contains("compiling"),
        "{ended}"
    );
}

/// The view follows the call it is on, not its place among the steps: a call
/// that settles while another still runs joins the steps ahead of it, and the
/// view stays on the one it was showing.
#[tokio::test]
async fn the_view_stays_on_its_call_when_a_parallel_call_settles_ahead_of_it() {
    use crate::events::agent_events::handle_agent_event;
    use agent::AgentEvent;

    let mut app = test_app();
    app.start_stream();
    for (id, command) in [("c1", "first"), ("c2", "second")] {
        let args = serde_json::json!({ "command": command });
        handle_agent_event(
            &mut app,
            AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: crate::registration::label_of("bash", &args),
                args,
                call_id: id.to_string(),
            },
        )
        .await;
    }
    assert!(app.open_detail());
    app.step_detail(false);
    assert_eq!(shown_command(&mut app), "$ first", "the first call is on");
    handle_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "c2".to_string(),
            result: r#"{"code":"ok","summary":"done"}"#.to_string(),
            held: None,
        },
    )
    .await;
    assert_eq!(
        shown_command(&mut app),
        "$ first",
        "still the first call, though the second now comes before it"
    );
    app.step_detail(true);
    assert_eq!(
        shown_command(&mut app),
        "$ first",
        "it is the last step now"
    );
    app.step_detail(false);
    assert_eq!(shown_command(&mut app), "$ second");
}

/// A command stopped keeps the lines it printed, under what it printed
/// before it ended, and a spent budget says the rest comes at the end.
#[tokio::test]
async fn a_stopped_command_keeps_its_lines_and_a_spent_budget_is_said() {
    use crate::events::agent_events::handle_agent_event;
    use agent::AgentEvent;

    let mut app = test_app();
    app.start_stream();
    let args = serde_json::json!({ "command": "make" });
    handle_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: crate::registration::label_of("bash", &args),
            args,
            call_id: "c1".to_string(),
        },
    )
    .await;
    handle_agent_event(
        &mut app,
        AgentEvent::ToolProgress {
            call_id: "c1".to_string(),
            chunk: "compiling a\n".to_string(),
            spent: true,
        },
    )
    .await;
    assert!(app.open_detail());
    let running = app.detail_text().unwrap();
    assert!(
        running.ends_with("compiling a\nMore output when the command ends"),
        "{running}"
    );
    handle_agent_event(
        &mut app,
        AgentEvent::Error {
            message: "Cancelled".to_string(),
            source: agent::AgentErrorSource::Cancel,
        },
    )
    .await;
    let stopped = app.detail_text().unwrap();
    assert!(stopped.contains("Stopped before it finished"), "{stopped}");
    assert!(
        stopped.ends_with("What it printed before it ended:\ncompiling a"),
        "{stopped}"
    );
}
